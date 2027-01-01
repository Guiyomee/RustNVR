//! OAuth without a browser on the server, nor SSH.
//!
//! RustNVR runs `rclone authorize <type> [<options>] --auth-no-open-browser`
//! itself, reads in its output the address `http://127.0.0.1:53682/auth?state=…`,
//! asks it without following the redirection and gives the address of the
//! provider (`Location`) to the interface. Once the person agreed, their
//! browser is sent back to `http://127.0.0.1:53682/?state=…&code=…`, which
//! fails on their computer: they paste that address, RustNVR asks it on the
//! server (same `state`, checked; only its path and query are kept), and
//! `rclone authorize` prints the token, given to rclone as the answer.
//!
//! Nothing of the output of `rclone authorize` is logged.

use rustnvr_core::Secret;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::sync::oneshot;

/// Longest wait for the address in the output of `rclone authorize`.
const LINK_TIMEOUT: Duration = Duration::from_secs(20);
/// Longest wait for the token once the address is replayed.
const TOKEN_TIMEOUT: Duration = Duration::from_secs(60);
/// Line before the token in the output of `rclone authorize`.
const TOKEN_START: &str = "--->";
/// Line after it.
const TOKEN_END: &str = "<---End paste";

/// The arguments of the `rclone authorize` command named in the help of a
/// `config_token` question (`rclone authorize "drive" "eyJ…"`), checked:
/// a type, then at most one encoded set of options.
pub fn authorize_args(help: &str) -> Option<Vec<String>> {
    let line = help.lines().find_map(|l| {
        l.trim()
            .strip_prefix("rclone authorize ")
            .map(str::to_owned)
    })?;
    let args = quoted(&line)?;
    let kind_ok = args
        .first()
        .is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric()));
    let rest_ok = args.len() <= 2
        && args.iter().skip(1).all(|a| {
            a.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/=_-".contains(&b))
        });
    (kind_ok && rest_ok).then_some(args)
}

/// The strings of `line`, each in double quotes (Go's `%q`).
fn quoted(line: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut chars = line.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {}
            '"' => {
                let mut s = String::new();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => s.push(chars.next()?),
                        c => s.push(c),
                    }
                }
                out.push(s);
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The local address in a line of `rclone authorize`
/// (`http://127.0.0.1:<port>/auth?state=…`), with its `state`.
fn link_of(line: &str) -> Option<(url::Url, String)> {
    let start = line.find("http://")?;
    let word = line[start..].split_whitespace().next()?;
    let url = url::Url::parse(word).ok()?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    let state = url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())?;
    (local && url.path() == "/auth" && !state.is_empty()).then_some((url, state))
}

/// An `rclone authorize` running, waiting for the address pasted.
pub struct Authorization {
    child: tokio::process::Child,
    /// `http://127.0.0.1:<port>/auth?state=…`.
    link: url::Url,
    state: String,
    provider: String,
    token: Option<oneshot::Receiver<String>>,
}

impl std::fmt::Debug for Authorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authorization").finish_non_exhaustive()
    }
}

/// An HTTP client that does not follow redirections.
fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "client HTTP".to_owned())
}

impl Authorization {
    /// Runs `program authorize <args> --auth-no-open-browser` and gets the
    /// address of the provider.
    pub async fn start(program: &Path, args: &[String]) -> Result<Self, String> {
        let mut child = tokio::process::Command::from(rustnvr_core::child::command(program))
            .arg("authorize")
            .args(args)
            .arg("--auth-no-open-browser")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("rclone authorize ne démarre pas : {e}"))?;
        let (link_tx, link_rx) = oneshot::channel();
        let (token_tx, token_rx) = oneshot::channel();
        // The address can be on either output, the token is on the standard
        // one: both are read to the end, and dropped.
        let link_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(link_tx)));
        if let Some(err) = child.stderr.take() {
            let link_tx = link_tx.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    found_link(&link_tx, &line);
                }
            });
        }
        if let Some(out) = child.stdout.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).lines();
                let mut token: Option<String> = None;
                let mut token_tx = Some(token_tx);
                while let Ok(Some(line)) = lines.next_line().await {
                    found_link(&link_tx, &line);
                    match &mut token {
                        None if line.trim_end().ends_with(TOKEN_START) => {
                            token = Some(String::new());
                        }
                        Some(t) if line.trim() == TOKEN_END => {
                            if let Some(tx) = token_tx.take() {
                                let _ = tx.send(std::mem::take(t));
                            }
                        }
                        Some(t) => t.push_str(line.trim()),
                        None => {}
                    }
                }
            });
        }
        let (link, state) = tokio::time::timeout(LINK_TIMEOUT, link_rx)
            .await
            .map_err(|_| "rclone authorize ne donne pas d'adresse".to_owned())?
            .map_err(|_| "rclone authorize s'est arrêté sans donner d'adresse".to_owned())?;
        let resp = client()?
            .get(link.clone())
            .send()
            .await
            .map_err(|_| "rclone authorize ne répond pas".to_owned())?;
        let provider = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .filter(|l| l.starts_with("https://"))
            .ok_or_else(|| "rclone authorize ne donne pas l'adresse du fournisseur".to_owned())?
            .to_owned();
        Ok(Self {
            child,
            link,
            state,
            provider,
            token: Some(token_rx),
        })
    }

    /// The address to open in the browser (the provider's).
    pub fn provider_url(&self) -> &str {
        &self.provider
    }

    /// Still running, waiting for the address.
    pub fn waiting(&mut self) -> bool {
        self.token.is_some() && matches!(self.child.try_wait(), Ok(None))
    }

    /// Replays `pasted`, the address the browser was sent back to, on the
    /// server, and waits for the token. A wrong address leaves the
    /// authorization waiting.
    pub async fn finish(&mut self, pasted: &str) -> Result<Secret, String> {
        let pasted = url::Url::parse(pasted.trim()).map_err(|_| {
            "collez l'adresse complète de la page (http://127.0.0.1:53682/?…)".to_owned()
        })?;
        let pairs: Vec<(String, String)> = pasted
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let get = |name: &str| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        if get("state") != Some(self.state.as_str()) {
            return Err(
                "cette adresse ne vient pas de l'autorisation en cours : recommencez".to_owned(),
            );
        }
        if get("code").is_none() {
            return Err(match get("error") {
                Some("access_denied") => "accès refusé chez le fournisseur".to_owned(),
                _ => "l'adresse n'a pas de code d'autorisation".to_owned(),
            });
        }
        let Some(token) = self.token.take() else {
            return Err("autorisation déjà terminée : recommencez".to_owned());
        };
        // Only the path and the query come from the address pasted.
        let mut replay = self.link.clone();
        replay.set_path(pasted.path());
        replay.set_query(pasted.query());
        client()?
            .get(replay)
            .send()
            .await
            .map_err(|_| "rclone authorize ne répond plus : recommencez".to_owned())?;
        let token = tokio::time::timeout(TOKEN_TIMEOUT, token)
            .await
            .map_err(|_| "pas de jeton (code expiré ?) : recommencez".to_owned())?
            .map_err(|_| {
                "rclone n'a pas obtenu de jeton (code expiré ?) : recommencez".to_owned()
            })?;
        let _ = self.child.start_kill();
        if readable_token(&token) {
            Ok(Secret::new(token))
        } else {
            Err("rclone a donné un jeton illisible : recommencez".to_owned())
        }
    }
}

/// Whether `token`, printed by `rclone authorize`, is one rclone takes back:
/// the token itself (JSON), or, when the service has options of its own
/// (`client_id`…, given to `rclone authorize` encoded), the settings to keep
/// encoded the same way (base64 of a JSON object holding `token`).
fn readable_token(token: &str) -> bool {
    use base64::Engine as _;
    let object = |bytes: &[u8]| {
        serde_json::from_slice::<serde_json::Value>(bytes)
            .ok()
            .filter(serde_json::Value::is_object)
    };
    if object(token.as_bytes()).is_some() {
        return true;
    }
    let compact: String = token.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(compact.trim_end_matches('='))
        .ok()
        .and_then(|b| object(&b))
        .is_some_and(|v| v.get("token").is_some_and(serde_json::Value::is_string))
}

type LinkSender = std::sync::Arc<std::sync::Mutex<Option<oneshot::Sender<(url::Url, String)>>>>;

/// Sends the address of `line`, the first time.
fn found_link(tx: &LinkSender, line: &str) {
    if let Some(found) = link_of(line)
        && let Some(tx) = tx.lock().unwrap_or_else(|e| e.into_inner()).take()
    {
        let _ = tx.send(found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Query, State};
    use axum::response::IntoResponse as _;
    use std::collections::HashMap;

    #[test]
    fn authorize_command_of_the_help() {
        let help = "Execute the following on the machine with the web browser:\n\n\trclone authorize \"drive\"\n\nThen paste the result.\n";
        assert_eq!(authorize_args(help), Some(vec!["drive".to_owned()]));
        let help = "\trclone authorize \"onedrive\" \"eyJjbGllbnRfaWQiOiJ4In0\"\n";
        assert_eq!(
            authorize_args(help),
            Some(vec![
                "onedrive".to_owned(),
                "eyJjbGllbnRfaWQiOiJ4In0".to_owned()
            ])
        );
        assert_eq!(authorize_args("rclone authorize \"drive\"; rm -rf /"), None);
        assert_eq!(authorize_args("rclone authorize \"dr ive\""), None);
        assert_eq!(authorize_args("rien"), None);
    }

    #[test]
    fn local_address_of_a_line() {
        let (url, state) = link_of(
            "2026/12/31 15:29:38 NOTICE: Please go to the following link: http://127.0.0.1:53682/auth?state=nVDig",
        )
        .expect("link");
        assert_eq!((url.port(), state.as_str()), (Some(53682), "nVDig"));
        assert!(link_of("go to http://evil.example/auth?state=x").is_none());
        assert!(link_of("http://127.0.0.1:53682/?state=x").is_none());
    }

    /// Imitates the web server of `rclone authorize`: `/auth` sends to the
    /// provider, `/` takes the code back and leaves `mark`.
    async fn fake_server(mark: std::path::PathBuf) -> u16 {
        let app = axum::Router::new()
            .route(
                "/auth",
                axum::routing::get(|| async {
                    (
                        axum::http::StatusCode::TEMPORARY_REDIRECT,
                        [(
                            axum::http::header::LOCATION,
                            "https://provider.example/auth?state=ETAT-1",
                        )],
                    )
                        .into_response()
                }),
            )
            .route(
                "/",
                axum::routing::get(
                    |State(mark): State<std::path::PathBuf>,
                     Query(q): Query<HashMap<String, String>>| async move {
                        if q.get("state").map(String::as_str) == Some("ETAT-1")
                            && q.contains_key("code")
                        {
                            let _ = std::fs::write(&mark, b"ok");
                        }
                        "Success"
                    },
                ),
            )
            .with_state(mark);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        tokio::spawn(async move { axum::serve(listener, app).await });
        port
    }

    #[test]
    fn takes_the_token_plain_or_encoded() {
        use base64::Engine as _;
        assert!(readable_token(
            r#"{"access_token":"a","token_type":"Bearer"}"#
        ));
        // A service with its own client_id: rclone answers its settings,
        // encoded (`configmap.Simple.Encode`: base64 without padding).
        let blob = base64::engine::general_purpose::STANDARD_NO_PAD
            .encode(r#"{"token":"{\"access_token\":\"a\"}","client_id":"x"}"#);
        assert!(readable_token(&blob));
        assert!(readable_token(&format!("{}\n{}", &blob[..10], &blob[10..])));
        assert!(!readable_token("pas un jeton"));
        assert!(!readable_token(
            &base64::engine::general_purpose::STANDARD_NO_PAD.encode(r#"{"autre":"x"}"#)
        ));
    }

    #[tokio::test]
    async fn the_address_pasted_is_replayed_on_the_server() {
        let dir = tempfile::tempdir().expect("tmp");
        let mark = dir.path().join("code-received");
        let port = fake_server(mark.clone()).await;
        let script = dir.path().join("rclone");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n[ \"$1 $2 $3\" = \"authorize drive --auth-no-open-browser\" ] || exit 2\necho \"NOTICE: Please go to the following link: http://127.0.0.1:{port}/auth?state=ETAT-1\" >&2\nwhile [ ! -f '{}' ]; do sleep 0.05; done\necho 'Paste the following into your remote machine --->'\necho '{{\"access_token\":\"JETON-DE-TEST\",\"token_type\":\"Bearer\"}}'\necho '<---End paste'\n",
                mark.display()
            ),
        )
        .expect("script");
        std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .expect("chmod");
        let mut a = Authorization::start(&script, &["drive".to_owned()])
            .await
            .expect("start");
        assert_eq!(
            a.provider_url(),
            "https://provider.example/auth?state=ETAT-1"
        );
        assert!(!format!("{a:?}").contains("ETAT"));
        // Another state, no code: refused, still waiting.
        assert!(
            a.finish("http://127.0.0.1:53682/?state=AUTRE&code=c")
                .await
                .is_err()
        );
        assert!(
            a.finish("http://127.0.0.1:53682/?state=ETAT-1&error=access_denied")
                .await
                .is_err()
        );
        assert!(a.waiting());
        // The host pasted is not used: the port is the one of the link.
        let token = a
            .finish("http://127.0.0.1:53682/?state=ETAT-1&code=CODE-1&scope=x")
            .await
            .expect("token");
        assert!(token.expose().contains("JETON-DE-TEST"));
        assert!(!format!("{token:?}").contains("JETON"));
    }
}
