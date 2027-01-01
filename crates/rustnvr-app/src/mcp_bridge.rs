//! `rustnvr mcp`: a stdio bridge to the MCP server of a running RustNVR, for
//! clients that only start local MCP servers (Claude Desktop).
//!
//! Each line read on stdin is one JSON-RPC message, posted to
//! `<url>/api/v1/mcp` with the API token; the JSON answer is written on
//! stdout as one line. Notifications get no answer. stdout carries the
//! protocol only: every log goes to stderr.

use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _, AsyncWrite, AsyncWriteExt as _};

/// Longest message read on stdin.
const MAX_LINE: usize = 1024 * 1024;
/// Longest wait for an answer (an export may take a while).
const TIMEOUT: Duration = Duration::from_secs(35 * 60);
const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
/// JSON-RPC code of an error made by the bridge (server unreachable…).
const BRIDGE_ERROR: i64 = -32603;

/// Whether `url` is plain `http://` to a host other than this machine: the
/// token would then cross the network unencrypted.
fn sends_token_in_clear(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    if url.scheme() != "http" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => !ip.is_loopback(),
        Err(_) => !host.eq_ignore_ascii_case("localhost"),
    }
}

/// Where and how to reach the server.
pub struct Bridge {
    client: reqwest::Client,
    endpoint: String,
    token: String,
    /// Version negotiated by `initialize` (earlier protocols).
    version: Option<String>,
}

impl Bridge {
    /// A bridge to `url` (`https://host:port`, the endpoint path is added),
    /// signing in with `token`; `ca_file`: a certificate to trust;
    /// `insecure`: accept any certificate.
    pub fn new(
        url: &str,
        token: String,
        ca_file: Option<&std::path::Path>,
        insecure: bool,
    ) -> anyhow::Result<Self> {
        let base = url.trim_end_matches('/');
        if sends_token_in_clear(base) {
            tracing::warn!(
                url = base,
                "http:// to another machine: the API token travels in clear on the network; use https:// (with --ca-file or --insecure for a self-signed certificate) or run the bridge on the server through ssh"
            );
        }
        let endpoint = if base.ends_with("/api/v1/mcp") {
            base.to_owned()
        } else {
            format!("{base}/api/v1/mcp")
        };
        let mut builder = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .connect_timeout(Duration::from_secs(10))
            // The token and the messages go to this RustNVR only.
            .redirect(reqwest::redirect::Policy::none())
            .referer(false);
        if let Some(path) = ca_file {
            let pem = std::fs::read(path)
                .map_err(|e| anyhow::anyhow!("{} illisible : {e}", path.display()))?;
            builder = builder.add_root_certificate(reqwest::Certificate::from_pem(&pem)?);
        }
        if insecure {
            builder = builder.danger_accept_invalid_certs(true);
        }
        Ok(Self {
            client: builder.build()?,
            endpoint,
            token,
            version: None,
        })
    }

    /// Relays every line of `input` until it ends.
    pub async fn relay<R, W>(&mut self, input: R, mut output: W) -> anyhow::Result<()>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut lines = input.lines();
        while let Some(line) = lines.next_line().await? {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if line.len() > MAX_LINE {
                tracing::warn!(bytes = line.len(), "message too long, skipped");
                continue;
            }
            if let Some(answer) = self.forward(line).await {
                output.write_all(answer.as_bytes()).await?;
                output.write_all(b"\n").await?;
                output.flush().await?;
            }
        }
        Ok(())
    }

    /// Posts one message; the line to write back, if any.
    async fn forward(&mut self, line: &str) -> Option<String> {
        let message: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                return Some(error_line(&Value::Null, -32700, "JSON illisible"));
            }
        };
        let id = message.get("id").cloned().filter(|v| !v.is_null());
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let params = message.get("params");
        let meta_version = params
            .and_then(|p| p.get("_meta"))
            .and_then(|m| m.get(META_VERSION))
            .and_then(Value::as_str);
        let mut request = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.token)
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/event-stream",
            )
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(line.to_owned());
        // The current protocol repeats the body in headers; the earlier
        // ones name the version negotiated by `initialize`.
        if let Some(version) = meta_version {
            request = request
                .header("MCP-Protocol-Version", version)
                .header("Mcp-Method", method);
            if let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str)
                && method == "tools/call"
            {
                request = request.header("Mcp-Name", name);
            }
        } else if let Some(version) = &self.version
            && method != "initialize"
        {
            request = request.header("MCP-Protocol-Version", version.as_str());
        }
        let reply = request.send().await;
        let response = match reply {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, "RustNVR unreachable");
                return id.map(|id| {
                    error_line(&id, BRIDGE_ERROR, &format!("RustNVR injoignable : {e}"))
                });
            }
        };
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        let parsed: Option<Value> = serde_json::from_str(&body).ok();
        // A JSON-RPC answer is passed on as is, whatever its status.
        if let Some(answer) = parsed.filter(|v| v.get("jsonrpc").is_some()) {
            if method == "initialize"
                && let Some(v) = answer
                    .get("result")
                    .and_then(|r| r.get("protocolVersion"))
                    .and_then(Value::as_str)
            {
                self.version = Some(v.to_owned());
            }
            return id.map(|_| answer.to_string());
        }
        let id = id?;
        if status.is_success() {
            return Some(error_line(&id, BRIDGE_ERROR, "réponse vide de RustNVR"));
        }
        let detail = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let why = match status.as_u16() {
            401 => "jeton refusé (vérifiez RUSTNVR_TOKEN)".to_owned(),
            403 => format!("accès refusé : {detail}"),
            404 => {
                "serveur MCP désactivé (Paramètres → Intelligence artificielle → MCP)".to_owned()
            }
            code @ 300..=399 => format!(
                "RustNVR redirige vers une autre adresse (réponse {code}) : donnez l'adresse finale à --url (souvent https:// au lieu de http://)"
            ),
            _ => format!("erreur HTTP {status} : {detail}"),
        };
        tracing::warn!(%status, "request refused by RustNVR");
        Some(error_line(&id, BRIDGE_ERROR, &why))
    }
}

fn error_line(id: &Value, code: i64, message: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt as _, BufReader};

    #[test]
    fn warns_only_for_http_to_another_machine() {
        assert!(sends_token_in_clear("http://192.168.1.10:8080"));
        assert!(sends_token_in_clear("http://nvr.lan:8080/"));
        assert!(!sends_token_in_clear("https://192.168.1.10:8443"));
        assert!(!sends_token_in_clear("http://127.0.0.1:8080"));
        assert!(!sends_token_in_clear("http://localhost:8080"));
        assert!(!sends_token_in_clear("http://[::1]:8080"));
    }

    /// A fake RustNVR: answers like the MCP endpoint and keeps the headers.
    async fn fake_server(seen: Arc<Mutex<Vec<String>>>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    // Headers, then the body by its length.
                    let (head, body) = loop {
                        let n = socket.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..end]).to_string();
                            let len: usize = head
                                .lines()
                                .find_map(|l| {
                                    l.to_ascii_lowercase()
                                        .strip_prefix("content-length:")
                                        .map(|v| v.trim().parse().unwrap_or(0))
                                })
                                .unwrap_or(0);
                            while buf.len() < end + 4 + len {
                                let n = socket.read(&mut chunk).await.unwrap_or(0);
                                if n == 0 {
                                    break;
                                }
                                buf.extend_from_slice(&chunk[..n]);
                            }
                            break (head, String::from_utf8_lossy(&buf[end + 4..]).to_string());
                        }
                    };
                    seen.lock().expect("lock").push(head.to_ascii_lowercase());
                    let msg: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let (status, reply) = match msg["method"].as_str() {
                        Some("initialize") => (
                            "200 OK",
                            json!({"jsonrpc":"2.0","id":msg["id"],"result":{"protocolVersion":"2025-06-18"}}).to_string(),
                        ),
                        Some("notifications/initialized") => ("202 Accepted", String::new()),
                        Some("tools/list") => (
                            "200 OK",
                            json!({"jsonrpc":"2.0","id":msg["id"],"result":{"tools":[]}}).to_string(),
                        ),
                        _ => ("404 Not Found", r#"{"error":{"code":"not_found","message":"x"}}"#.to_owned()),
                    };
                    let answer = format!(
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                    let _ = socket.write_all(answer.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn relays_lines_and_names_the_version() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let url = fake_server(seen.clone()).await;
        let mut bridge = Bridge::new(&url, "rnvr_test".into(), None, false).expect("bridge");
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"other"}"#,
            "\n",
            "not json\n",
        );
        let mut out = Vec::new();
        bridge
            .relay(BufReader::new(input.as_bytes()), &mut out)
            .await
            .expect("relay");
        let lines: Vec<Value> = String::from_utf8(out)
            .expect("utf8")
            .lines()
            .map(|l| serde_json::from_str(l).expect("json line"))
            .collect();
        // initialize, tools/list, the refused request, the unreadable line:
        // nothing for the notification.
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!(lines[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(lines[1]["id"], 2);
        assert_eq!(lines[2]["id"], 3);
        assert_eq!(lines[2]["error"]["code"], BRIDGE_ERROR);
        assert_eq!(lines[3]["error"]["code"], -32700);
        let seen = seen.lock().expect("lock");
        assert!(
            seen.iter()
                .all(|h| h.contains("authorization: bearer rnvr_test"))
        );
        assert!(!seen[0].contains("mcp-protocol-version"));
        assert!(seen[2].contains("mcp-protocol-version: 2025-06-18"));
    }

    #[tokio::test]
    async fn current_protocol_headers_repeat_the_body() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let url = fake_server(seen.clone()).await;
        let mut bridge = Bridge::new(&url, "rnvr_test".into(), None, false).expect("bridge");
        let input = r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"list_cameras","_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}"#;
        let mut out = Vec::new();
        bridge
            .relay(BufReader::new(input.as_bytes()), &mut out)
            .await
            .expect("relay");
        let seen = seen.lock().expect("lock");
        assert!(seen[0].contains("mcp-protocol-version: 2026-07-28"));
        assert!(seen[0].contains("mcp-method: tools/call"));
        assert!(seen[0].contains("mcp-name: list_cameras"));
    }
}
