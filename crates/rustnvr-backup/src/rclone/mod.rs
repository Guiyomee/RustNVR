//! rclone, optional: online services (Google Drive, OneDrive, Dropbox…)
//! configured from the interface, and a [`Target`](crate::Target) writing
//! to them ([`RcloneTarget`]).
//!
//! RustNVR runs a single `rclone rcd` ([`Rclone`]), started at the first use
//! on `127.0.0.1:<free port>` with a random user and password given by
//! environment variables (`RCLONE_RC_USER`, `RCLONE_RC_PASS`, never in
//! arguments), and its configuration file `rclone.ui.conf`
//! (`RCLONE_CONFIG`). It is started again when it dies (at most once a
//! minute) and stopped with RustNVR. Its output is never copied to the log.
//!
//! The services are configured by following rclone's own non-interactive
//! conversation (`config/create`, then `config/update` with `continue`):
//! each question ([`Question`]) is shown by a generic form, so every service
//! works without code of its own. OAuth (Google Drive…) goes through
//! [`oauth::Authorization`]: rclone on the server is told it has no browser
//! (`config_is_local` = false) and asks for a token, which RustNVR gets by
//! running `rclone authorize` itself.

mod log;
pub mod oauth;
mod target;

pub use target::RcloneTarget;

pub use log::{Log, LogLine};

use crate::target::TargetError;
use ring::rand::{SecureRandom as _, SystemRandom};
use rustnvr_core::Secret;
use serde::Deserialize;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Longest wait for a configuration call of rclone.
const CONFIG_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest wait for `rclone rcd` to answer once started.
const START_TIMEOUT: Duration = Duration::from_secs(15);
/// Shortest time between two starts of `rclone rcd`.
const RESTART_EVERY: Duration = Duration::from_secs(60);
/// Failed starts in a row beyond which we wait [`FAILED_COOLDOWN`] before
/// the next try: a dead rclone must not loop every minute.
const MAX_RESTART_FAILURES: u64 = 5;
/// Wait after [`MAX_RESTART_FAILURES`] failed starts in a row before trying
/// again (rclone may have been repaired meanwhile).
const FAILED_COOLDOWN: Duration = Duration::from_secs(600);
/// Longest wait for an OAuth authorization, from its start.
pub const OAUTH_TIMEOUT: Duration = Duration::from_secs(600);
/// Name of the question rclone asks before an OAuth authorization.
const IS_LOCAL: &str = "config_is_local";
/// Name of the question asking for an OAuth token.
const TOKEN: &str = "config_token";

/// The oldest rclone RustNVR works with: the configuration by steps
/// (`config/create` with `nonInteractive`) came with 1.56.
pub const MIN_VERSION: (u32, u32) = (1, 56);

/// Whether `program` is a working rclone (`rclone version`), recent enough
/// ([`MIN_VERSION`]).
pub async fn works(program: &OsStr) -> bool {
    let run = tokio::process::Command::from(rustnvr_core::child::command(program))
        .arg("version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(10), run).await {
        Ok(Ok(out)) if out.status.success() => recent_enough(&String::from_utf8_lossy(&out.stdout)),
        _ => false,
    }
}

/// Whether the output of `rclone version` (`rclone v1.60.1-DEV` first)
/// is of [`MIN_VERSION`] or later. A version that cannot be read is
/// accepted: a build of one's own may write it differently.
fn recent_enough(out: &str) -> bool {
    let Some(v) = out.split_whitespace().find_map(|w| {
        w.strip_prefix('v')
            .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
    }) else {
        return true;
    };
    let mut parts = v.split(|c: char| !c.is_ascii_digit());
    match (
        parts.next().and_then(|p| p.parse::<u32>().ok()),
        parts.next().and_then(|p| p.parse::<u32>().ok()),
    ) {
        (Some(major), Some(minor)) => (major, minor) >= MIN_VERSION,
        _ => true,
    }
}

/// The rclone program: `RUSTNVR_RCLONE`, or `rclone` from the `PATH`.
pub fn program() -> PathBuf {
    std::env::var_os("RUSTNVR_RCLONE")
        .filter(|p| !p.is_empty())
        .map_or_else(|| PathBuf::from("rclone"), PathBuf::from)
}

/// A type of service rclone knows (`config/providers`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    /// Its name (`drive`, `onedrive`, `sftp`…).
    pub name: String,
    /// What it is, in English (rclone's words).
    pub description: String,
}

/// A service configured (never its secrets).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    /// Its name.
    pub name: String,
    /// Its type (`drive`…).
    pub kind: String,
}

/// How a question is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionKind {
    /// Free text.
    Text,
    /// A password (rclone obscures it in its file).
    Password,
    /// Yes or no (`true` / `false`).
    Bool,
    /// One of the examples (or free text when not exclusive).
    Choice,
    /// An OAuth token: see [`Rclone::authorize`].
    OAuth,
}

/// A possible answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Example {
    /// The value given to rclone.
    pub value: String,
    /// What it means.
    pub help: String,
}

/// A question of rclone's configuration conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// Name of the option (`host`, `client_id`…).
    pub name: String,
    /// Help, in English (empty for an OAuth token).
    pub help: String,
    /// How it is answered.
    pub kind: QuestionKind,
    /// Value proposed (never a password).
    pub default: String,
    /// Possible answers.
    pub examples: Vec<Example>,
    /// An answer is needed.
    pub required: bool,
    /// Only the examples are accepted.
    pub exclusive: bool,
    /// An advanced option (folded in the interface).
    pub advanced: bool,
    /// A secret is set already (a service modified): not shown, an empty
    /// answer keeps it.
    pub kept: bool,
}

/// Where a configuration conversation is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// To give back with the answer (opaque, rclone's).
    pub state: String,
    /// The next question; `None` with an empty `state`: finished.
    pub question: Option<Question>,
    /// Why the last answer was refused (the question is asked again).
    pub error: Option<String>,
}

impl Step {
    /// The conversation is over.
    pub fn done(&self) -> bool {
        self.question.is_none() && self.state.is_empty() && self.error.is_none()
    }
}

/// `Option` of rclone's `ConfigOut`.
#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RcOption {
    name: String,
    help: String,
    #[serde(rename = "Type")]
    kind: String,
    default_str: String,
    examples: Option<Vec<RcExample>>,
    required: bool,
    is_password: bool,
    exclusive: bool,
    advanced: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct RcExample {
    value: String,
    help: String,
}

/// rclone's `ConfigOut`.
#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct ConfigOut {
    state: String,
    option: Option<RcOption>,
    error: String,
}

/// Whether option `name` holds a secret (`client_secret`, `token`,
/// `pass`, `secret_access_key`, `service_account_credentials`, azureblob
/// `sas_url`, storj `access_grant`, http `headers`…): its current value is
/// never shown.
fn secret_name(name: &str) -> bool {
    [
        "secret",
        "token",
        "pass",
        "key",
        "credentials",
        "sas",
        "grant",
        "header",
        "authorization",
    ]
    .iter()
    .any(|w| name.contains(w))
}

/// Options of rclone that run a program on this server (`ssh` of sftp,
/// `bearer_token_command` of webdav): never offered, never accepted.
const COMMANDS: [&str; 2] = ["ssh", "bearer_token_command"];

/// The option of the service `config` (`config/get`) that would run a
/// program: set itself, or inside a value naming another service
/// (`:sftp,ssh=…:`).
fn runs_a_command(config: &Value) -> Option<&'static str> {
    let options = config.as_object()?;
    COMMANDS.into_iter().find(|c| {
        let inside = format!("{c}=");
        options.iter().any(|(name, value)| {
            let value = value.as_str().unwrap_or_default();
            (name == c && !value.is_empty()) || value.contains(&inside)
        })
    })
}

/// Whether address `value` carries a user and password
/// (`https://user:pass@host/`).
fn has_credentials(value: &str) -> bool {
    value.split_once("://").is_some_and(|(_, rest)| {
        rest.split(['/', '?', '#'])
            .next()
            .is_some_and(|authority| authority.contains('@'))
    })
}

/// A failed call of rclone's remote control.
#[derive(Debug)]
pub(crate) enum RcError {
    /// No answer (not started, connection lost, too slow).
    Down(String),
    /// An answer with an error status.
    Refused {
        /// HTTP status.
        status: u16,
        /// rclone's message, made safe ([`safe_message`]).
        message: String,
    },
}

impl RcError {
    /// For the interface.
    pub(crate) fn target(self, path: &str) -> TargetError {
        match self {
            Self::Down(m) => TargetError::unavailable(m),
            Self::Refused { status: 404, .. } => TargetError::not_found(path),
            Self::Refused { message, .. } => TargetError::other(format!("rclone : {message}")),
        }
    }
}

/// `message` without addresses holding a password (`://user:pass@`), cut.
pub(crate) fn safe_message(message: &str) -> String {
    let mut out = String::new();
    let mut rest = message.trim();
    while let Some(i) = rest.find("://") {
        out.push_str(&rest[..i + 3]);
        rest = &rest[i + 3..];
        let end = rest
            .find(|c: char| c == '/' || c.is_whitespace())
            .unwrap_or(rest.len());
        if let Some(at) = rest[..end].rfind('@') {
            out.push_str("•••");
            rest = &rest[at..];
        }
    }
    out.push_str(rest);
    if out.chars().count() > 300 {
        out = out.chars().take(300).collect::<String>() + "…";
    }
    out
}

/// A name of service RustNVR accepts.
fn check_name(name: &str) -> Result<(), TargetError> {
    if rustnvr_core::config::valid_rclone_remote(name) {
        Ok(())
    } else {
        Err(TargetError::other(
            "nom du service refusé : lettres, chiffres, _ et - seulement",
        ))
    }
}

/// The `rclone rcd` running.
struct Running {
    child: tokio::process::Child,
    client: Client,
}

/// How to call the `rclone rcd` running.
#[derive(Clone)]
pub(crate) struct Client {
    http: reqwest::Client,
    /// `http://127.0.0.1:<port>/`.
    pub(crate) base: url::Url,
    user: String,
    pass: Secret,
}

impl Client {
    /// A request to `url`, authenticated.
    pub(crate) fn request(
        &self,
        method: reqwest::Method,
        url: url::Url,
    ) -> reqwest::RequestBuilder {
        self.http
            .request(method, url)
            .basic_auth(&self.user, Some(self.pass.expose()))
    }

    /// Calls `method` with `input`; `timeout` `None`: no limit.
    pub(crate) async fn call(
        &self,
        method: &str,
        input: &Value,
        timeout: Option<Duration>,
    ) -> Result<Value, RcError> {
        let url = self
            .base
            .join(method)
            .map_err(|_| RcError::Down("rclone : appel refusé".to_owned()))?;
        let mut req = self.request(reqwest::Method::POST, url).json(input);
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        let resp = req.send().await.map_err(|e| down(&e))?;
        Self::answer(resp).await
    }

    /// The JSON of an answer, or its error.
    pub(crate) async fn answer(resp: reqwest::Response) -> Result<Value, RcError> {
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(body);
        }
        let message = body["error"].as_str().unwrap_or("refusé");
        Err(RcError::Refused {
            status: status.as_u16(),
            message: safe_message(message),
        })
    }
}

/// The error of a request that got no answer.
pub(crate) fn down(e: &reqwest::Error) -> RcError {
    RcError::Down(
        if e.is_timeout() {
            "rclone ne répond pas"
        } else {
            "rclone injoignable"
        }
        .to_owned(),
    )
}

/// State of the daemon.
#[derive(Default)]
struct Daemon {
    running: Option<Running>,
    last_start: Option<Instant>,
    stopped: bool,
    /// Failed starts in a row; beyond [`MAX_RESTART_FAILURES`], the next
    /// try waits [`FAILED_COOLDOWN`].
    start_failures: u64,
}

/// An OAuth authorization waiting for the address pasted.
struct Pending {
    remote: String,
    generation: u64,
    authorization: oauth::Authorization,
}

/// The `rclone rcd` of RustNVR, and the configuration of its services.
pub struct Rclone {
    program: PathBuf,
    config_file: PathBuf,
    http: reqwest::Client,
    daemon: Mutex<Daemon>,
    /// `rclone authorize` commands asked by a `config_token` question, by
    /// service (their arguments may hold an OAuth client secret: never
    /// sent to the interface).
    authorize_args: std::sync::Mutex<std::collections::HashMap<String, Vec<String>>>,
    /// The state of the password question asked last, by service: its
    /// answer is obscured.
    passwords: std::sync::Mutex<std::collections::HashMap<String, String>>,
    /// The secret set already of the question asked last, by service
    /// (state, value as rclone keeps it): given back for an empty answer,
    /// never to the interface.
    kept: std::sync::Mutex<std::collections::HashMap<(String, String), Secret>>,
    oauth: Mutex<Option<Pending>>,
    generation: std::sync::atomic::AtomicU64,
    /// What the daemon writes.
    log: std::sync::Arc<Log>,
}

impl std::fmt::Debug for Rclone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rclone")
            .field("program", &self.program)
            .field("config_file", &self.config_file)
            .finish_non_exhaustive()
    }
}

/// `n` random bytes in hexadecimal.
fn random_hex(n: usize) -> Result<String, TargetError> {
    let mut b = vec![0u8; n];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| TargetError::other("pas d'aléa"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Creates `path` empty, owner only, when absent.
fn create_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

impl Rclone {
    /// rclone `program`, its services in `config_file` (created owner only
    /// when needed). Nothing is started yet.
    pub fn new(program: PathBuf, config_file: PathBuf) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            program,
            config_file,
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_default(),
            daemon: Mutex::new(Daemon::default()),
            authorize_args: std::sync::Mutex::default(),
            passwords: std::sync::Mutex::default(),
            kept: std::sync::Mutex::default(),
            oauth: Mutex::new(None),
            generation: std::sync::atomic::AtomicU64::new(0),
            log: std::sync::Arc::default(),
        })
    }

    /// The last lines of the daemon after `since`, and the number of the
    /// last one.
    pub fn log_since(&self, since: u64) -> (Vec<LogLine>, u64) {
        self.log.since(since)
    }

    /// The rclone program.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// How to call the daemon, started when needed.
    pub(crate) async fn client(&self) -> Result<Client, TargetError> {
        let mut d = self.daemon.lock().await;
        if d.stopped {
            return Err(TargetError::unavailable("rclone est arrêté"));
        }
        if let Some(r) = &mut d.running {
            match r.child.try_wait() {
                Ok(None) => return Ok(r.client.clone()),
                Ok(Some(status)) => {
                    tracing::warn!(status = ?status.code(), "rclone exited with status {status}");
                }
                Err(e) => tracing::warn!(error = %e, "rclone status unknown"),
            }
            d.running = None;
        }
        if d.start_failures >= MAX_RESTART_FAILURES
            && d.last_start.is_some_and(|t| t.elapsed() < FAILED_COOLDOWN)
        {
            return Err(TargetError::unavailable(
                "rclone a échoué plusieurs fois au démarrage : vérifiez son installation ; \
                 nouvel essai dans dix minutes",
            ));
        }
        if d.last_start.is_some_and(|t| t.elapsed() < RESTART_EVERY) {
            return Err(TargetError::unavailable(
                "rclone s'est arrêté ; nouvel essai dans une minute",
            ));
        }
        d.last_start = Some(Instant::now());
        match self.start().await {
            Ok(running) => {
                d.start_failures = 0;
                let client = running.client.clone();
                d.running = Some(running);
                Ok(client)
            }
            Err(e) => {
                d.start_failures += 1;
                Err(e)
            }
        }
    }

    /// Starts `rclone rcd` and waits for it to answer.
    async fn start(&self) -> Result<Running, TargetError> {
        let config = self.config_file.clone();
        tokio::task::spawn_blocking(move || create_private(&config))
            .await
            .map_err(|_| TargetError::other("rclone : fichier de configuration"))?
            .map_err(|e| {
                TargetError::unavailable(format!(
                    "{} : {e}",
                    rustnvr_core::config::MANAGED_RCLONE_FILE
                ))
            })?;
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map_err(|e| TargetError::unavailable(format!("rclone : pas de port libre ({e})")))?
            .port();
        let user = random_hex(8)?;
        let pass = Secret::new(random_hex(24)?);
        // The daemon listens on 127.0.0.1 only. Its user and password go
        // through its environment (`RCLONE_RC_USER`, `RCLONE_RC_PASS`):
        // `/proc/<pid>/environ` is readable by the same user only, whereas
        // arguments are visible to every local user. rclone has no
        // password file option.
        // Below the recording: `nice` when the system has it.
        let nice = Path::new("/usr/bin/nice");
        let mut cmd = if nice.exists() {
            let mut c = tokio::process::Command::from(rustnvr_core::child::command(nice));
            c.args(["-n", "10"]).arg(&self.program);
            c
        } else {
            tokio::process::Command::from(rustnvr_core::child::command(&self.program))
        };
        cmd.arg("rcd")
            .arg(format!("--rc-addr=127.0.0.1:{port}"))
            .arg("--rc-serve")
            // Retries, limits of the service and a line of statistics,
            // shown in the « Activité » tab.
            .arg("--log-level=INFO")
            .arg("--stats=30s")
            .arg("--stats-one-line")
            .env("RCLONE_RC_USER", &user)
            .env("RCLONE_RC_PASS", pass.expose())
            .env("RCLONE_CONFIG", &self.config_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| TargetError::unavailable(format!("rclone ne démarre pas : {e}")))?;
        if let Some(stderr) = child.stderr.take() {
            let log = self.log.clone();
            tokio::spawn(async move {
                use tokio::io::AsyncBufReadExt as _;
                // Read to the end (a full pipe would stop rclone), bytes
                // that are not UTF-8 included.
                let mut reader = tokio::io::BufReader::new(stderr);
                let mut line = Vec::new();
                while matches!(reader.read_until(b'\n', &mut line).await, Ok(n) if n > 0) {
                    log.push(&String::from_utf8_lossy(&line));
                    line.clear();
                }
            });
        }
        let base = url::Url::parse(&format!("http://127.0.0.1:{port}/"))
            .map_err(|_| TargetError::other("rclone : adresse"))?;
        let client = Client {
            http: self.http.clone(),
            base,
            user,
            pass,
        };
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            match client
                .call("rc/noop", &json!({}), Some(Duration::from_secs(2)))
                .await
            {
                Ok(_) => break,
                Err(RcError::Refused { .. }) => {
                    let _ = child.start_kill();
                    return Err(TargetError::unavailable("rclone refuse la connexion"));
                }
                Err(RcError::Down(_)) => {}
            }
            if let Ok(Some(status)) = child.try_wait() {
                tracing::warn!(status = ?status.code(), "rclone exited with status {status}");
                return Err(TargetError::unavailable(format!(
                    "rclone s'est arrêté au démarrage ({status})"
                )));
            }
            if Instant::now() > deadline {
                let _ = child.start_kill();
                return Err(TargetError::unavailable(
                    "rclone ne répond pas au démarrage",
                ));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tracing::info!("rclone started");
        Ok(Running { child, client })
    }

    /// Stops the daemon (and an authorization running) for good.
    pub async fn stop(&self) {
        *self.oauth.lock().await = None;
        let mut d = self.daemon.lock().await;
        d.stopped = true;
        if let Some(mut r) = d.running.take() {
            let _ = r.child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), r.child.wait()).await;
        }
    }

    /// A configuration call.
    async fn config_call(&self, method: &str, input: &Value) -> Result<Value, TargetError> {
        self.client()
            .await?
            .call(method, input, Some(CONFIG_TIMEOUT))
            .await
            .map_err(|e| e.target(method))
    }

    /// The types of services rclone knows.
    pub async fn providers(&self) -> Result<Vec<Provider>, TargetError> {
        let v = self.config_call("config/providers", &json!({})).await?;
        let mut out: Vec<Provider> = v["providers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                Some(Provider {
                    name: p["Name"].as_str()?.to_owned(),
                    description: p["Description"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// The services configured, with their type only.
    pub async fn remotes(&self) -> Result<Vec<Remote>, TargetError> {
        let v = self.config_call("config/dump", &json!({})).await?;
        let mut out: Vec<Remote> = v
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, options)| Remote {
                name: name.clone(),
                kind: options["type"].as_str().unwrap_or_default().to_owned(),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// The type of service `name`, `None` when there is none.
    pub async fn remote_kind(&self, name: &str) -> Result<Option<String>, TargetError> {
        check_name(name)?;
        let v = self
            .config_call("config/get", &json!({ "name": name }))
            .await?;
        Ok(v["type"].as_str().map(str::to_owned))
    }

    /// Starts configuring a new service `name` of type `kind`.
    pub async fn create(&self, name: &str, kind: &str) -> Result<Step, TargetError> {
        check_name(name)?;
        if kind.is_empty() || !kind.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(TargetError::other("type de service inconnu"));
        }
        if self.remote_kind(name).await?.is_some() {
            return Err(TargetError::other(format!(
                "un service « {name} » existe déjà"
            )));
        }
        let out = self
            .config_call(
                "config/create",
                &json!({
                    "name": name,
                    "type": kind,
                    "parameters": {},
                    "opt": { "nonInteractive": true, "noObscure": true, "all": true },
                }),
            )
            .await?;
        self.step(name, out).await
    }

    /// Starts the conversation again for service `name`, configured
    /// already: every question, its current value proposed (secrets kept
    /// unless answered), the OAuth connection offered again at the end.
    pub async fn edit(&self, name: &str) -> Result<Step, TargetError> {
        check_name(name)?;
        if self.remote_kind(name).await?.is_none() {
            return Err(TargetError::not_found(name));
        }
        self.forget(name);
        let out = self
            .config_call(
                "config/update",
                &json!({
                    "name": name,
                    "parameters": {},
                    "opt": { "nonInteractive": true, "noObscure": true, "all": true },
                }),
            )
            .await?;
        self.step(name, out).await
    }

    /// Answers `result` to the question of `state` for service `name`.
    pub async fn answer(&self, name: &str, state: &str, result: &str) -> Result<Step, TargetError> {
        self.answer_keeping(name, state, result, false).await
    }

    /// [`Self::answer`]; with `keep`, an empty `result` keeps the secret
    /// set already for that question, and fails rather than clear it when
    /// it is not known here any more (RustNVR restarted, another page
    /// went on).
    pub async fn answer_keeping(
        &self,
        name: &str,
        state: &str,
        result: &str,
        keep: bool,
    ) -> Result<Step, TargetError> {
        check_name(name)?;
        if self.remote_kind(name).await?.is_none() {
            return Err(TargetError::not_found(name));
        }
        // A password is obscured here: rclone 1.60 keeps the answers of its
        // conversation as they are (`noObscure` asks the same of later
        // versions, which obscure them themselves).
        // A secret set already, not answered: kept as it is (obscured
        // already for a password).
        let kept = if result.is_empty() {
            self.kept
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&(name.to_owned(), state.to_owned()))
                .map(|v| v.expose().to_owned())
        } else {
            None
        };
        if kept.is_none() && keep && result.is_empty() {
            return Err(TargetError::other(
                "rclone : valeur actuelle oubliée, recommencez la modification",
            ));
        }
        if let Some(value) = kept {
            let out = self.update(name, state, &value).await?;
            return self.step(name, out).await;
        }
        let password = self
            .passwords
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .is_some_and(|s| s == state);
        let obscured;
        let result = if password && !result.is_empty() {
            let v = self
                .config_call("core/obscure", &json!({ "clear": result }))
                .await?;
            obscured = v["obscured"]
                .as_str()
                .ok_or_else(|| TargetError::other("rclone : mot de passe non masqué"))?
                .to_owned();
            obscured.as_str()
        } else {
            result
        };
        let out = self.update(name, state, result).await?;
        self.step(name, out).await
    }

    /// `config/update` continuing the conversation.
    async fn update(&self, name: &str, state: &str, result: &str) -> Result<Value, TargetError> {
        self.config_call(
            "config/update",
            &json!({
                "name": name,
                "parameters": {},
                "opt": {
                    "nonInteractive": true,
                    "noObscure": true,
                    "all": true,
                    "continue": true,
                    "state": state,
                    "result": result,
                },
            }),
        )
        .await
    }

    /// The step of rclone's answer `out`; `config_is_local` is answered
    /// « no » here (no browser on the server), and the options running a
    /// program ([`COMMANDS`]) are left empty. A service with one of them set
    /// anyway is removed.
    async fn step(&self, name: &str, mut out: Value) -> Result<Step, TargetError> {
        let config = self
            .config_call("config/get", &json!({ "name": name }))
            .await?;
        if let Some(option) = runs_a_command(&config) {
            self.delete(name).await?;
            return Err(TargetError::other(format!(
                "option « {option} » refusée (elle lance un programme sur le serveur) : \
                 service supprimé, recommencez sans elle"
            )));
        }
        for _ in 0..6 {
            let c: ConfigOut = serde_json::from_value(out.clone()).unwrap_or_default();
            if c.error.is_empty()
                && c.option
                    .as_ref()
                    .is_some_and(|o| COMMANDS.contains(&o.name.as_str()))
            {
                out = self.update(name, &c.state, "").await?;
                continue;
            }
            if c.option.as_ref().is_some_and(|o| o.name == IS_LOCAL) && c.error.is_empty() {
                out = self.update(name, &c.state, "false").await?;
                continue;
            }
            return Ok(self.convert(name, c));
        }
        Err(TargetError::other("rclone : conversation sans fin"))
    }

    /// For the interface; remembers the `rclone authorize` command of an
    /// OAuth token question.
    fn convert(&self, name: &str, c: ConfigOut) -> Step {
        let question = c.option.map(|o| {
            let examples: Vec<Example> = o
                .examples
                .unwrap_or_default()
                .into_iter()
                .map(|e| Example {
                    value: e.value,
                    help: e.help,
                })
                .collect();
            let mut kind = if o.is_password {
                QuestionKind::Password
            } else if o.kind == "bool" {
                QuestionKind::Bool
            } else if !examples.is_empty() {
                QuestionKind::Choice
            } else {
                QuestionKind::Text
            };
            let mut help = o.help;
            if o.name == TOKEN {
                if let Some(args) = oauth::authorize_args(&help) {
                    self.authorize_args
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(name.to_owned(), args);
                }
                kind = QuestionKind::OAuth;
                help = String::new();
            }
            // Modified, rclone proposes the current values: a secret's is
            // kept here, never shown.
            let secret = o.is_password
                || (matches!(kind, QuestionKind::Text | QuestionKind::Choice)
                    && secret_name(&o.name));
            let secret = secret || (o.name.contains("url") && has_credentials(&o.default_str));
            let kept = secret && !o.default_str.is_empty();
            if kept {
                self.kept.lock().unwrap_or_else(|e| e.into_inner()).insert(
                    (name.to_owned(), c.state.clone()),
                    Secret::new(o.default_str.clone()),
                );
            }
            Question {
                name: o.name,
                help,
                kind,
                default: if secret { String::new() } else { o.default_str },
                examples,
                required: o.required,
                exclusive: o.exclusive,
                advanced: o.advanced,
                kept,
            }
        });
        match &question {
            Some(q) => {
                let mut passwords = self.passwords.lock().unwrap_or_else(|e| e.into_inner());
                if q.kind == QuestionKind::Password {
                    passwords.insert(name.to_owned(), c.state.clone());
                } else {
                    passwords.remove(name);
                }
            }
            // Done (or stopped): nothing of it kept here.
            None if c.error.is_empty() => self.forget(name),
            None => {}
        }
        Step {
            state: c.state,
            question,
            error: (!c.error.is_empty()).then(|| safe_message(&c.error)),
        }
    }

    /// Forgets what the conversation of service `name` left here.
    fn forget(&self, name: &str) {
        self.kept
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(n, _), _| n != name);
        self.passwords
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name);
    }

    /// Removes service `name` (what it holds stays there).
    pub async fn delete(&self, name: &str) -> Result<(), TargetError> {
        check_name(name)?;
        self.forget(name);
        self.authorize_args
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name);
        self.config_call("config/delete", &json!({ "name": name }))
            .await
            .map(|_| ())
    }

    /// Tries service `name`: its free space when it tells it, else lists
    /// its root. What it is, for people.
    pub async fn test(&self, name: &str) -> Result<(String, Option<u64>), TargetError> {
        let Some(kind) = self.remote_kind(name).await? else {
            return Err(TargetError::not_found(name));
        };
        let client = self.client().await?;
        let fs = format!("{name}:");
        if let Ok(about) = client
            .call(
                "operations/about",
                &json!({ "fs": fs }),
                Some(CONFIG_TIMEOUT),
            )
            .await
        {
            return Ok((kind, about["free"].as_u64()));
        }
        client
            .call(
                "operations/list",
                &json!({ "fs": fs, "remote": "", "opt": { "noModTime": true, "noMimeType": true } }),
                Some(CONFIG_TIMEOUT),
            )
            .await
            .map_err(|e| e.target(name))?;
        Ok((kind, None))
    }

    /// Starts the OAuth authorization asked by service `name` (its question
    /// `config_token`): the address of the provider to open. One at a time:
    /// another one running is stopped.
    pub async fn authorize(self: &std::sync::Arc<Self>, name: &str) -> Result<String, TargetError> {
        check_name(name)?;
        let args = self
            .authorize_args
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
            .ok_or_else(|| TargetError::other("aucune autorisation demandée par ce service"))?;
        let mut slot = self.oauth.lock().await;
        *slot = None;
        let authorization = oauth::Authorization::start(&self.program, &args)
            .await
            .map_err(TargetError::other)?;
        let url = authorization.provider_url().to_owned();
        let generation = self
            .generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *slot = Some(Pending {
            remote: name.to_owned(),
            generation,
            authorization,
        });
        drop(slot);
        // Abandoned: stopped after a while.
        let me = std::sync::Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(OAUTH_TIMEOUT).await;
            if let Some(me) = me.upgrade() {
                let mut slot = me.oauth.lock().await;
                if slot.as_ref().is_some_and(|p| p.generation == generation) {
                    *slot = None;
                }
            }
        });
        Ok(url)
    }

    /// Ends the authorization of service `name` with the address the
    /// browser was sent back to, and gives the token to rclone for the
    /// question of `state`.
    pub async fn authorize_finish(
        &self,
        name: &str,
        state: &str,
        address: &str,
    ) -> Result<Step, TargetError> {
        check_name(name)?;
        let token = {
            let mut slot = self.oauth.lock().await;
            let Some(p) = slot.as_mut().filter(|p| p.remote == name) else {
                return Err(TargetError::other(
                    "aucune autorisation en cours pour ce service (expirée ?) : recommencez",
                ));
            };
            let token = p.authorization.finish(address).await;
            if token.is_ok() || !p.authorization.waiting() {
                *slot = None;
            }
            token.map_err(TargetError::other)?
        };
        self.answer(name, state, token.expose()).await
    }

    /// Stops the authorization of service `name`, if one is running.
    pub async fn authorize_cancel(&self, name: &str) {
        let mut slot = self.oauth.lock().await;
        if slot.as_ref().is_some_and(|p| p.remote == name) {
            *slot = None;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {

    #[test]
    fn reads_the_version_of_rclone() {
        assert!(recent_enough(
            "rclone v1.60.1-DEV\n- os/version: debian 12\n"
        ));
        assert!(recent_enough("rclone v1.56.0\n"));
        assert!(recent_enough("rclone v2.0.0\n"));
        assert!(!recent_enough(
            "rclone v1.53.3-DEV\n- os/arch: linux/arm64\n"
        ));
        assert!(recent_enough("something else\n"));
    }

    use super::*;

    /// A daemon on a temporary configuration, or `None` (with a message)
    /// when rclone is absent.
    pub(crate) async fn daemon(dir: &Path) -> Option<std::sync::Arc<Rclone>> {
        let program = program();
        if !works(program.as_os_str()).await {
            eprintln!("rclone absent: test skipped");
            return None;
        }
        Some(Rclone::new(program, dir.join("rclone.ui.conf")))
    }

    #[test]
    fn secrets_are_recognised() {
        for name in [
            "pass",
            "client_secret",
            "token",
            "sas_url",
            "access_grant",
            "headers",
        ] {
            assert!(secret_name(name), "{name}");
        }
        for name in ["host", "user", "client_id", "url", "region"] {
            assert!(!secret_name(name), "{name}");
        }
        assert!(has_credentials("https://bob:x@dav.example.net/a"));
        assert!(!has_credentials("https://dav.example.net/a@b"));
        assert!(!has_credentials("dav.example.net"));
    }

    #[test]
    fn options_running_a_program_are_found() {
        for bad in [
            json!({ "type": "sftp", "ssh": "sh -c id" }),
            json!({ "type": "webdav", "bearer_token_command": "id" }),
            json!({ "type": "alias", "remote": ":sftp,ssh='sh -c id':" }),
        ] {
            assert!(runs_a_command(&bad).is_some(), "{bad}");
        }
        for good in [
            json!({ "type": "sftp", "host": "ssh.example.net", "ssh": "" }),
            json!({ "type": "alias", "remote": "nas:videos" }),
            json!({}),
        ] {
            assert!(runs_a_command(&good).is_none(), "{good}");
        }
    }

    #[tokio::test]
    async fn a_service_running_a_program_is_removed() {
        let dir = tempfile::tempdir().expect("tmp");
        let Some(rclone) = daemon(dir.path()).await else {
            return;
        };
        let mut step = rclone.create("ici", "alias").await.expect("create");
        let mut refused = false;
        while let Some(q) = step.question.clone() {
            let answer = if q.name == "remote" {
                ":sftp,ssh='touch x':".to_owned()
            } else {
                q.default.clone()
            };
            match rclone.answer("ici", &step.state, &answer).await {
                Ok(s) => step = s,
                Err(_) => {
                    refused = true;
                    break;
                }
            }
        }
        assert!(refused);
        assert!(rclone.remotes().await.expect("remotes").is_empty());
        rclone.stop().await;
    }

    #[test]
    fn messages_lose_passwords() {
        assert_eq!(
            safe_message("GET https://bob:s3cret@dav.example.net/x failed"),
            "GET https://•••@dav.example.net/x failed"
        );
        assert_eq!(safe_message("http://host/a@b"), "http://host/a@b");
        assert!(safe_message(&"x".repeat(1000)).chars().count() < 310);
    }

    #[tokio::test]
    async fn local_then_alias_conversation() {
        let dir = tempfile::tempdir().expect("tmp");
        let Some(rclone) = daemon(dir.path()).await else {
            return;
        };
        let providers = rclone.providers().await.expect("providers");
        assert!(providers.iter().any(|p| p.name == "drive"));
        // `local` asks its questions, all answered by their default.
        let mut step = rclone.create("disque", "local").await.expect("create");
        let mut asked = 0;
        while let Some(q) = step.question.clone() {
            asked += 1;
            assert!(asked < 60, "too many questions");
            step = rclone
                .answer("disque", &step.state, &q.default)
                .await
                .expect("answer");
        }
        assert!(step.done(), "{step:?}");
        assert!(rclone.create("disque", "local").await.is_err());
        // `alias` asks where.
        let step = rclone.create("ici", "alias").await.expect("alias");
        let q = step.question.clone().expect("question");
        assert_eq!(q.name, "remote");
        let target = format!("disque:{}", dir.path().join("x").display());
        let step = rclone
            .answer("ici", &step.state, &target)
            .await
            .expect("answer");
        assert!(step.question.is_some() || step.done());
        let remotes = rclone.remotes().await.expect("remotes");
        let kinds: Vec<(&str, &str)> = remotes
            .iter()
            .map(|r| (r.name.as_str(), r.kind.as_str()))
            .collect();
        assert_eq!(kinds, [("disque", "local"), ("ici", "alias")]);
        let (kind, free) = rclone.test("disque").await.expect("test");
        assert_eq!((kind.as_str(), free.is_some()), ("local", true));
        rclone.delete("ici").await.expect("delete");
        assert_eq!(rclone.remotes().await.expect("remotes").len(), 1);
        assert!(rclone.create("a b", "local").await.is_err());
        rclone.stop().await;
        assert!(rclone.remotes().await.is_err());
    }

    #[tokio::test]
    async fn sftp_questions_and_passwords() {
        let dir = tempfile::tempdir().expect("tmp");
        let Some(rclone) = daemon(dir.path()).await else {
            return;
        };
        let mut step = rclone.create("nas", "sftp").await.expect("create");
        let mut names = Vec::new();
        while let Some(q) = step.question.clone() {
            assert!(names.len() < 60, "too many questions");
            names.push((q.name.clone(), q.kind));
            let answer = match q.name.as_str() {
                "host" => "nas.example.net".to_owned(),
                "user" => "bob".to_owned(),
                "pass" => "MOT-DE-PASSE-SFTP".to_owned(),
                _ => q.default.clone(),
            };
            step = rclone
                .answer("nas", &step.state, &answer)
                .await
                .expect("answer");
        }
        assert!(step.done(), "{step:?}");
        assert!(names.contains(&("host".to_owned(), QuestionKind::Text)));
        assert!(names.contains(&("pass".to_owned(), QuestionKind::Password)));
        // Obscured by rclone in its file; never in what RustNVR gives.
        let file = std::fs::read_to_string(dir.path().join("rclone.ui.conf")).expect("conf");
        assert!(file.contains("host = nas.example.net"));
        assert!(!file.contains("MOT-DE-PASSE-SFTP"));
        let stored = file
            .lines()
            .find_map(|l| l.strip_prefix("pass = "))
            .expect("pass");
        let revealed = rclone
            .config_call("core/reveal", &json!({ "obscured": stored }))
            .await;
        // `core/reveal` is not in every version: when it is, the password
        // comes back.
        if let Ok(v) = revealed {
            assert_eq!(v["clear"].as_str(), Some("MOT-DE-PASSE-SFTP"));
        }
        let remotes = format!("{:?}", rclone.remotes().await.expect("remotes"));
        assert!(!remotes.contains("pass"), "{remotes}");
        // Modified: the current values proposed, the password kept (never
        // shown) when not answered, another host taken.
        let mut step = rclone.edit("nas").await.expect("edit");
        let mut seen = Vec::new();
        while let Some(q) = step.question.clone() {
            assert!(seen.len() < 60, "too many questions");
            assert!(!format!("{q:?}").contains(stored), "{q:?}");
            let answer = match q.name.as_str() {
                "host" => {
                    assert_eq!(q.default, "nas.example.net");
                    "nas2.example.net".to_owned()
                }
                "user" => {
                    assert_eq!(q.default, "bob");
                    q.default.clone()
                }
                "pass" => {
                    assert!(q.kept && q.default.is_empty(), "{q:?}");
                    // Not known for another state: refused, not cleared.
                    assert!(
                        rclone
                            .answer_keeping("nas", "ailleurs", "", true)
                            .await
                            .is_err()
                    );
                    String::new()
                }
                _ => q.default.clone(),
            };
            seen.push(q.name.clone());
            step = rclone
                .answer("nas", &step.state, &answer)
                .await
                .expect("answer");
        }
        assert!(step.done(), "{step:?}");
        assert!(seen.contains(&"pass".to_owned()), "{seen:?}");
        let file = std::fs::read_to_string(dir.path().join("rclone.ui.conf")).expect("conf");
        assert!(file.contains("host = nas2.example.net"), "{file}");
        assert!(file.contains(&format!("pass = {stored}")), "{file}");
        assert_eq!(rclone.remotes().await.expect("remotes").len(), 1);
        assert!(rclone.edit("absent").await.is_err());
        rclone.stop().await;
    }

    #[tokio::test]
    async fn drive_modified_keeps_its_secrets_and_offers_to_reconnect() {
        let dir = tempfile::tempdir().expect("tmp");
        let Some(rclone) = daemon(dir.path()).await else {
            return;
        };
        rclone
            .config_call(
                "config/create",
                &json!({
                    "name": "gd",
                    "type": "drive",
                    "parameters": {
                        "client_id": "ID-PUBLIC",
                        "client_secret": "SECRET-CS",
                        "scope": "drive.file",
                        "token": "{\"access_token\":\"SECRET-TOK\"}",
                    },
                    "opt": { "nonInteractive": true, "noObscure": true },
                }),
            )
            .await
            .expect("create");
        let mut step = rclone.edit("gd").await.expect("edit");
        let mut seen = Vec::new();
        while let Some(q) = step.question.clone() {
            assert!(
                seen.len() < 120,
                "too many questions: {seen:?} {:?}",
                step.error
            );
            let shown = format!("{q:?}");
            assert!(!shown.contains("SECRET"), "{shown}");
            let answer = match q.name.as_str() {
                "client_id" => {
                    assert_eq!(q.default, "ID-PUBLIC");
                    q.default.clone()
                }
                "client_secret" | "token" => {
                    assert!(q.kept, "{q:?}");
                    String::new()
                }
                // The advanced ones too, once (rclone asks again after
                // them): the token is one.
                "config_fs_advanced" => {
                    (!seen.iter().any(|n| n == "config_fs_advanced")).to_string()
                }
                // Keep the connection.
                "config_refresh_token" => "false".to_owned(),
                _ => q.default.clone(),
            };
            seen.push(q.name.clone());
            step = rclone
                .answer("gd", &step.state, &answer)
                .await
                .expect("answer");
        }
        assert!(step.done(), "{step:?}");
        for name in ["client_secret", "token", "config_refresh_token"] {
            assert!(seen.iter().any(|n| n == name), "{name} not asked: {seen:?}");
        }
        let file = std::fs::read_to_string(dir.path().join("rclone.ui.conf")).expect("conf");
        assert!(file.contains("client_secret = SECRET-CS"), "{file}");
        assert!(file.contains("SECRET-TOK"), "{file}");
        rclone.stop().await;
    }

    #[tokio::test]
    async fn drive_asks_for_a_token_without_browser() {
        let dir = tempfile::tempdir().expect("tmp");
        let Some(rclone) = daemon(dir.path()).await else {
            return;
        };
        let mut step = rclone.create("gdrive", "drive").await.expect("create");
        loop {
            let q = step.question.clone().expect("question");
            assert_ne!(q.name, IS_LOCAL);
            if q.kind == QuestionKind::OAuth {
                assert!(q.help.is_empty());
                break;
            }
            step = rclone
                .answer("gdrive", &step.state, &q.default)
                .await
                .expect("answer");
        }
        let args = rclone
            .authorize_args
            .lock()
            .expect("lock")
            .get("gdrive")
            .cloned();
        assert_eq!(
            args.as_deref().and_then(|a| a.first()).map(String::as_str),
            Some("drive")
        );
        // A wrong token is refused, the question asked again.
        let again = rclone
            .answer("gdrive", &step.state, "pas un jeton")
            .await
            .expect("answer");
        assert!(again.error.is_some(), "{again:?}");
        assert_eq!(again.state, step.state);
        rclone.stop().await;
    }
}
