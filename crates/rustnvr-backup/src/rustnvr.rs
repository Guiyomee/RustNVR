//! A target that is another RustNVR (the receiver): files go by HTTPS to
//! `/api/v1/vault/<origin>/file/<path>`, are listed with `…/list?prefix=`,
//! read, deleted, and its free space asked with `…/free`. The pairing code
//! of the origin, given by the receiver, is the token (`Authorization:
//! Bearer`); it is never logged nor shown.
//!
//! The engine writes under the origin of this installation
//! (`<local origin>/videos/…`); the receiver keeps each origin in a folder of
//! its own: the local origin is taken off the paths sent, and put back on
//! the paths listed.
//!
//! Recordings, pictures and events are sent as they are
//! ([`Target::media_in_clear`]): the receiver must read them. The
//! configuration and the database stay encrypted by the master key.

use crate::target::{BODY_QUEUE, Body, RemoteEntry, Target, TargetError, TargetErrorKind};
use bytes::Bytes;
use futures::StreamExt as _;
use futures::future::BoxFuture;
use std::time::Duration;
use tokio::sync::mpsc;

/// Longest wait for an answer (a file of a few tens of MB on a slow link
/// takes longer: the timeout is per read, see [`RustnvrTarget::new`]).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const READ_TIMEOUT: Duration = Duration::from_secs(120);

/// Another RustNVR receiving the backups of an origin.
#[derive(Clone)]
pub struct RustnvrTarget {
    client: reqwest::Client,
    /// `<receiver>/api/v1/vault/<origin>/`.
    base: String,
    /// The receiver, for people (`https://host:port`).
    label: String,
    origin: String,
    code: rustnvr_core::Secret,
    /// Origin of this installation: the first folder of every path.
    local: String,
}

impl std::fmt::Debug for RustnvrTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RustnvrTarget")
            .field("receiver", &self.label)
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

/// Copies a [`Body`] as a stream of bytes for the HTTP client.
fn body_stream(body: Body) -> reqwest::Body {
    let stream = futures::stream::unfold(body, |mut rx| async move {
        rx.recv().await.map(|piece| (piece, rx))
    });
    reqwest::Body::wrap_stream(stream)
}

/// The error of a failed request, without the address (it names the
/// receiver only) nor the code.
fn network(e: &reqwest::Error) -> TargetError {
    let what = if e.is_timeout() {
        "pas de réponse"
    } else if e.is_connect() {
        "connexion impossible"
    } else {
        "échange interrompu"
    };
    TargetError::unavailable(format!("RustNVR distant : {what}"))
}

impl RustnvrTarget {
    /// The receiver at `url` (`https://host:port`, or `http://` to a private
    /// address), the origin named by `code` (`rnvr1.<origin>.<secret>`);
    /// `local` is the origin of this installation, the first folder of the
    /// paths the engine writes.
    pub fn new(url: &str, code: &rustnvr_core::Secret, local: &str) -> Result<Self, TargetError> {
        if let Some(p) = rustnvr_core::config::rustnvr_url_problem(url) {
            return Err(TargetError::other(format!("RustNVR distant : {p}")));
        }
        let origin = rustnvr_core::config::rustnvr_code_origin(code.expose())
            .ok_or_else(|| TargetError::other("code de l'origine mal recopié (rnvr1.…)"))?
            .to_owned();
        let root = url.trim().trim_end_matches('/');
        // No redirection: it could send the code of the origin (and the
        // files) to another address than the one given.
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| TargetError::other(format!("client HTTP : {e}")))?;
        Ok(Self {
            client,
            base: format!("{root}/api/v1/vault/{origin}/"),
            label: root.to_owned(),
            origin,
            code: rustnvr_core::Secret::new(code.expose().trim()),
            local: local.to_owned(),
        })
    }

    /// The path on the receiver of `path` (under the local origin).
    fn remote(&self, path: &str) -> Result<String, TargetError> {
        crate::target::check_path(path)?;
        path.strip_prefix(&self.local)
            .and_then(|p| p.strip_prefix('/'))
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| TargetError::other(format!("chemin hors de l'origine : {path:?}")))
    }

    fn request(&self, method: reqwest::Method, rel: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{rel}", self.base))
            .bearer_auth(self.code.expose())
    }

    /// `rel` (a path under the origin) made a URL path, each part encoded.
    fn file_url(rel: &str) -> String {
        let parts: Vec<String> = rel
            .split('/')
            .map(|p| url::form_urlencoded::byte_serialize(p.as_bytes()).collect())
            .collect();
        format!("file/{}", parts.join("/"))
    }

    /// The error of an answer that is not a success.
    async fn refused(resp: reqwest::Response, path: &str) -> TargetError {
        let status = resp.status();
        let message = resp
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_default();
        match status.as_u16() {
            404 => TargetError::not_found(path),
            401 | 403 => TargetError::unavailable("RustNVR distant : code de l'origine refusé"),
            507 => TargetError::unavailable(format!("RustNVR distant : quota atteint ({message})")),
            300..=399 => TargetError::unavailable(
                "RustNVR distant : l'adresse redirige ailleurs ; donnez l'adresse finale (souvent https://)",
            ),
            _ => TargetError::other(format!("RustNVR distant : {status} {message}")),
        }
    }
}

impl Target for RustnvrTarget {
    fn list(&self, prefix: &str) -> BoxFuture<'_, Result<Vec<RemoteEntry>, TargetError>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            // What the prefix asks for, under the origin.
            let own = format!("{}/", self.local);
            let rel = if let Some(rest) = prefix.strip_prefix(&own) {
                rest.to_owned()
            } else if own.starts_with(&prefix) {
                String::new()
            } else {
                return Ok(Vec::new());
            };
            let query: String = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("prefix", &rel)
                .finish();
            let resp = self
                .request(reqwest::Method::GET, &format!("list?{query}"))
                .send()
                .await
                .map_err(|e| network(&e))?;
            if !resp.status().is_success() {
                return Err(Self::refused(resp, &prefix).await);
            }
            let files: Vec<RemoteEntry> = resp
                .json()
                .await
                .map_err(|_| TargetError::other("RustNVR distant : liste illisible"))?;
            Ok(files
                .into_iter()
                .map(|f| RemoteEntry {
                    path: format!("{own}{}", f.path),
                    bytes: f.bytes,
                })
                .collect())
        })
    }

    fn put(&self, path: &str, body: Body) -> BoxFuture<'_, Result<u64, TargetError>> {
        let path = path.to_owned();
        Box::pin(async move {
            let rel = self.remote(&path)?;
            // Counted as it goes: the answer does not say.
            let (tx, rx) = mpsc::channel(BODY_QUEUE);
            let counted = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
            let count = counted.clone();
            let mut body = body;
            tokio::spawn(async move {
                while let Some(piece) = body.recv().await {
                    if let Ok(p) = &piece {
                        count.fetch_add(p.len() as u64, std::sync::atomic::Ordering::Relaxed);
                    }
                    let failed = piece.is_err();
                    if tx.send(piece).await.is_err() || failed {
                        return;
                    }
                }
            });
            let resp = self
                .request(reqwest::Method::PUT, &Self::file_url(&rel))
                .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                .body(body_stream(rx))
                .send()
                .await
                .map_err(|e| network(&e))?;
            // 409: the receiver already has this file and keeps it
            // (`min_keep_days`): it is there, as good as sent.
            if resp.status() == reqwest::StatusCode::CONFLICT {
                return Ok(0);
            }
            if !resp.status().is_success() {
                return Err(Self::refused(resp, &path).await);
            }
            Ok(counted.load(std::sync::atomic::Ordering::Relaxed))
        })
    }

    fn get(&self, path: &str) -> BoxFuture<'_, Result<Body, TargetError>> {
        let path = path.to_owned();
        Box::pin(async move {
            let rel = self.remote(&path)?;
            let resp = self
                .request(reqwest::Method::GET, &Self::file_url(&rel))
                .send()
                .await
                .map_err(|e| network(&e))?;
            if !resp.status().is_success() {
                return Err(Self::refused(resp, &path).await);
            }
            let (tx, rx) = mpsc::channel(BODY_QUEUE);
            let mut stream = resp.bytes_stream();
            tokio::spawn(async move {
                while let Some(piece) = stream.next().await {
                    let piece: std::io::Result<Bytes> = piece.map_err(std::io::Error::other);
                    let failed = piece.is_err();
                    if tx.send(piece).await.is_err() || failed {
                        return;
                    }
                }
            });
            Ok(rx)
        })
    }

    fn delete(&self, path: &str) -> BoxFuture<'_, Result<(), TargetError>> {
        let path = path.to_owned();
        Box::pin(async move {
            let rel = self.remote(&path)?;
            let resp = self
                .request(reqwest::Method::DELETE, &Self::file_url(&rel))
                .send()
                .await
                .map_err(|e| network(&e))?;
            // 202: kept by the receiver for a while (its own retention).
            if resp.status().is_success() {
                return Ok(());
            }
            match Self::refused(resp, &path).await {
                e if e.kind == TargetErrorKind::NotFound => Ok(()),
                e => Err(e),
            }
        })
    }

    fn free_bytes(&self) -> BoxFuture<'_, Option<u64>> {
        Box::pin(async move {
            let resp = self
                .request(reqwest::Method::GET, "free")
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            resp.json::<serde_json::Value>().await.ok()?["free_bytes"].as_u64()
        })
    }

    fn describe(&self) -> String {
        format!("RustNVR {} (origine « {} »)", self.label, self.origin)
    }

    fn offsite(&self) -> bool {
        true
    }

    fn media_in_clear(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::{body_from_bytes, read_body};
    use axum::extract::{Path, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use std::collections::{BTreeMap, HashMap};
    use std::sync::{Arc, Mutex};

    /// A receiver in memory imitating the routes of `rustnvr-api`.
    #[derive(Clone, Default)]
    struct Fake {
        files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    }

    const CODE: &str = "rnvr1.maison.AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn allowed(h: &HeaderMap) -> bool {
        h.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {CODE}"))
    }

    async fn serve() -> (String, Fake) {
        use axum::routing::get;
        let fake = Fake::default();
        let app = axum::Router::new()
            .route(
                "/api/v1/vault/maison/list",
                get(
                    |State(f): State<Fake>,
                     h: HeaderMap,
                     Query(q): Query<HashMap<String, String>>| async move {
                        if !allowed(&h) {
                            return Err(StatusCode::UNAUTHORIZED);
                        }
                        let prefix = q.get("prefix").cloned().unwrap_or_default();
                        let list: Vec<serde_json::Value> = f
                            .files
                            .lock()
                            .expect("lock")
                            .iter()
                            .filter(|(p, _)| p.starts_with(&prefix))
                            .map(|(p, d)| serde_json::json!({ "path": p, "bytes": d.len() }))
                            .collect();
                        Ok(axum::Json(list))
                    },
                ),
            )
            .route(
                "/api/v1/vault/maison/free",
                get(|| async { axum::Json(serde_json::json!({ "free_bytes": 1234 })) }),
            )
            .route(
                "/api/v1/vault/maison/file/{*path}",
                get(
                    |State(f): State<Fake>, h: HeaderMap, Path(p): Path<String>| async move {
                        if !allowed(&h) {
                            return Err(StatusCode::UNAUTHORIZED);
                        }
                        f.files
                            .lock()
                            .expect("lock")
                            .get(&p)
                            .cloned()
                            .ok_or(StatusCode::NOT_FOUND)
                    },
                )
                .put(
                    |State(f): State<Fake>,
                     h: HeaderMap,
                     Path(p): Path<String>,
                     body: axum::body::Bytes| async move {
                        if !allowed(&h) {
                            return StatusCode::UNAUTHORIZED;
                        }
                        // A file the receiver keeps (`min_keep_days`).
                        if p.contains("kept") {
                            return StatusCode::CONFLICT;
                        }
                        f.files.lock().expect("lock").insert(p, body.to_vec());
                        StatusCode::CREATED
                    },
                )
                .delete(
                    |State(f): State<Fake>, h: HeaderMap, Path(p): Path<String>| async move {
                        if !allowed(&h) {
                            return StatusCode::UNAUTHORIZED;
                        }
                        f.files.lock().expect("lock").remove(&p);
                        StatusCode::NO_CONTENT
                    },
                ),
            )
            .with_state(fake.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move { axum::serve(listener, app).await });
        (format!("http://{addr}"), fake)
    }

    fn target(url: &str, code: &str) -> RustnvrTarget {
        RustnvrTarget::new(url, &rustnvr_core::Secret::new(code), "chez-moi").expect("target")
    }

    #[tokio::test]
    async fn put_list_get_delete_under_the_origin() {
        let (url, fake) = serve().await;
        let t = target(&url, CODE);
        let path = "chez-moi/videos/jardin/2026-12-31/20261231T101500.000Z.mp4";
        let n = t
            .put(path, body_from_bytes(Bytes::from_static(b"segment")))
            .await
            .expect("put");
        assert_eq!(n, 7);
        // The receiver sees the path without the local origin.
        assert!(
            fake.files
                .lock()
                .expect("lock")
                .contains_key("videos/jardin/2026-12-31/20261231T101500.000Z.mp4")
        );
        let listed = t.list("chez-moi/videos/").await.expect("list");
        assert_eq!(
            listed,
            vec![RemoteEntry {
                path: path.to_owned(),
                bytes: 7
            }]
        );
        assert_eq!(t.list("").await.expect("all").len(), 1);
        assert!(t.list("autre/").await.expect("other").is_empty());
        let got = read_body(t.get(path).await.expect("get"))
            .await
            .expect("read");
        assert_eq!(got, b"segment");
        assert_eq!(t.free_bytes().await, Some(1234));
        t.delete(path).await.expect("delete");
        assert!(t.list("").await.expect("list").is_empty());
        t.delete(path).await.expect("absent: fine");
        assert_eq!(
            t.get(path).await.map(|_| ()).expect_err("gone").kind,
            TargetErrorKind::NotFound
        );
        assert!(t.offsite() && t.media_in_clear());
        // Outside the local origin: refused before anything is sent.
        assert!(
            t.put("autre/x", body_from_bytes(Bytes::new()))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_file_kept_by_the_receiver_counts_as_sent() {
        let (url, _) = serve().await;
        let t = target(&url, CODE);
        let path = "chez-moi/videos/kept/2026-12-31/20261231T101500.000Z.mp4";
        t.put(path, body_from_bytes(Bytes::from_static(b"segment")))
            .await
            .expect("409 is already there");
    }

    #[tokio::test]
    async fn a_wrong_code_is_refused() {
        let (url, _) = serve().await;
        let t = target(
            &url,
            "rnvr1.maison.BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
        );
        let err = t
            .put("chez-moi/x", body_from_bytes(Bytes::from_static(b"x")))
            .await
            .expect_err("refused");
        assert_eq!(err.kind, TargetErrorKind::Unavailable);
        assert!(!err.message.contains("BBBB"), "{}", err.message);
        assert!(!format!("{t:?}").contains("BBBB"));
    }

    #[test]
    fn https_or_a_private_address() {
        let code = rustnvr_core::Secret::new(CODE);
        for ok in [
            "https://nvr.example.org",
            "http://192.168.1.20:8080",
            "http://10.0.0.2",
            "http://127.0.0.1:8080/",
            "http://[::1]:8080",
        ] {
            assert!(RustnvrTarget::new(ok, &code, "m").is_ok(), "{ok}");
        }
        for bad in [
            "http://nvr.example.org",
            "http://8.8.8.8",
            "ftp://10.0.0.1",
            "nvr",
        ] {
            assert!(RustnvrTarget::new(bad, &code, "m").is_err(), "{bad}");
        }
        assert!(
            RustnvrTarget::new("https://a", &rustnvr_core::Secret::new("pas un code"), "m")
                .is_err()
        );
    }
}
