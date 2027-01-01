//! A target that is a folder of an online service configured for rclone,
//! through the `rclone rcd` of RustNVR: `operations/uploadfile` (the
//! encrypted stream, no temporary file), `operations/list`, a plain `GET`
//! for reading (`--rc-serve`), `operations/deletefile`, `operations/about`.

use super::{Client, Rclone, down};
use crate::target::{
    BODY_QUEUE, Body, RemoteEntry, Target, TargetError, TargetErrorKind, check_path,
};
use bytes::Bytes;
use futures::StreamExt as _;
use futures::future::BoxFuture;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;

/// Longest wait for a list, a deletion, the free space (not for a file).
const CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// A folder of an rclone service.
#[derive(Clone)]
pub struct RcloneTarget {
    rclone: Arc<Rclone>,
    remote: String,
    path: String,
    kind: String,
}

impl std::fmt::Debug for RcloneTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RcloneTarget")
            .field("remote", &self.remote)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl RcloneTarget {
    /// Folder `path` (empty: the root) of service `remote`, which must
    /// exist.
    pub async fn new(rclone: Arc<Rclone>, remote: &str, path: &str) -> Result<Self, TargetError> {
        if !rustnvr_core::config::valid_rclone_path(path) {
            return Err(TargetError::other(format!("dossier refusé : {path:?}")));
        }
        let kind = rclone.remote_kind(remote).await?.ok_or_else(|| {
            TargetError::unavailable(format!("aucun service en ligne « {remote} »"))
        })?;
        Ok(Self {
            rclone,
            remote: remote.to_owned(),
            path: path.to_owned(),
            kind,
        })
    }

    /// `remote:path`, for rclone.
    fn fs(&self) -> String {
        format!("{}:{}", self.remote, self.path)
    }

    async fn client(&self) -> Result<Client, TargetError> {
        self.rclone.client().await
    }
}

/// Copies a [`Body`] as a stream for the HTTP client, counting its bytes.
fn counted(mut body: Body, count: Arc<AtomicU64>) -> reqwest::Body {
    let (tx, rx) = mpsc::channel(BODY_QUEUE);
    tokio::spawn(async move {
        while let Some(piece) = body.recv().await {
            if let Ok(p) = &piece {
                count.fetch_add(p.len() as u64, Ordering::Relaxed);
            }
            let failed = piece.is_err();
            if tx.send(piece).await.is_err() || failed {
                return;
            }
        }
    });
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|piece| (piece, rx))
    });
    reqwest::Body::wrap_stream(stream)
}

impl Target for RcloneTarget {
    fn list(&self, prefix: &str) -> BoxFuture<'_, Result<Vec<RemoteEntry>, TargetError>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            let dir = prefix.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
            if !dir.is_empty() {
                check_path(&dir)?;
            }
            let answer = self
                .client()
                .await?
                .call(
                    "operations/list",
                    &json!({
                        "fs": self.fs(),
                        "remote": dir,
                        "opt": { "recurse": true, "noModTime": true, "noMimeType": true, "filesOnly": true },
                    }),
                    Some(CALL_TIMEOUT),
                )
                .await;
            let answer = match answer {
                Ok(a) => a,
                Err(e) => {
                    return match e.target(&prefix) {
                        e if e.kind == TargetErrorKind::NotFound => Ok(Vec::new()),
                        e => Err(e),
                    };
                }
            };
            let mut out: Vec<RemoteEntry> = answer["list"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| !e["IsDir"].as_bool().unwrap_or(false))
                .filter_map(|e| {
                    Some(RemoteEntry {
                        path: e["Path"].as_str()?.to_owned(),
                        bytes: e["Size"].as_u64().unwrap_or(0),
                    })
                })
                .filter(|e| e.path.starts_with(&prefix))
                .collect();
            out.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(out)
        })
    }

    fn put(&self, path: &str, body: Body) -> BoxFuture<'_, Result<u64, TargetError>> {
        let path = path.to_owned();
        Box::pin(async move {
            check_path(&path)?;
            let (dir, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
            let client = self.client().await?;
            let mut url = client
                .base
                .join("operations/uploadfile")
                .map_err(|_| TargetError::other("rclone : adresse"))?;
            url.query_pairs_mut()
                .append_pair("fs", &self.fs())
                .append_pair("remote", dir);
            let count = Arc::new(AtomicU64::new(0));
            let part = reqwest::multipart::Part::stream(counted(body, count.clone()))
                .file_name(name.to_owned())
                .mime_str("application/octet-stream")
                .map_err(|_| TargetError::other("rclone : envoi"))?;
            let form = reqwest::multipart::Form::new().part("file0", part);
            let resp = client
                .request(reqwest::Method::POST, url)
                .multipart(form)
                .send()
                .await
                .map_err(|e| down(&e).target(&path))?;
            Client::answer(resp).await.map_err(|e| e.target(&path))?;
            Ok(count.load(Ordering::Relaxed))
        })
    }

    fn get(&self, path: &str) -> BoxFuture<'_, Result<Body, TargetError>> {
        let path = path.to_owned();
        Box::pin(async move {
            check_path(&path)?;
            let client = self.client().await?;
            let mut url = client.base.clone();
            url.path_segments_mut()
                .map_err(|_| TargetError::other("rclone : adresse"))?
                .clear()
                .push(&format!("[{}]", self.fs()))
                .extend(path.split('/'));
            let resp = client
                .request(reqwest::Method::GET, url)
                .send()
                .await
                .map_err(|e| down(&e).target(&path))?;
            if !resp.status().is_success() {
                return Err(Client::answer(resp).await.err().map_or_else(
                    || TargetError::other("rclone : lecture refusée"),
                    |e| e.target(&path),
                ));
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
            check_path(&path)?;
            let done = self
                .client()
                .await?
                .call(
                    "operations/deletefile",
                    &json!({ "fs": self.fs(), "remote": path }),
                    Some(CALL_TIMEOUT),
                )
                .await;
            match done.map_err(|e| e.target(&path)) {
                Ok(_) => Ok(()),
                Err(e) if e.kind == TargetErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        })
    }

    fn free_bytes(&self) -> BoxFuture<'_, Option<u64>> {
        Box::pin(async move {
            let about = self
                .client()
                .await
                .ok()?
                .call(
                    "operations/about",
                    &json!({ "fs": format!("{}:", self.remote) }),
                    Some(CALL_TIMEOUT),
                )
                .await
                .ok()?;
            about["free"].as_u64()
        })
    }

    fn describe(&self) -> String {
        if self.path.is_empty() {
            format!("service en ligne « {} » ({})", self.remote, self.kind)
        } else {
            format!(
                "service en ligne « {} » ({}), dossier « {} »",
                self.remote, self.kind, self.path
            )
        }
    }

    fn offsite(&self) -> bool {
        !matches!(self.kind.as_str(), "local" | "alias")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::{body_from_bytes, read_body};

    #[tokio::test]
    async fn put_list_get_delete_through_rclone() {
        let dir = tempfile::tempdir().expect("tmp");
        let Some(rclone) = crate::rclone::tests::daemon(dir.path()).await else {
            return;
        };
        // An `alias` service on a temporary folder.
        let root = dir.path().join("envoi");
        std::fs::create_dir_all(&root).expect("dir");
        let mut step = rclone.create("ici", "alias").await.expect("create");
        while let Some(q) = step.question.clone() {
            let answer = if q.name == "remote" {
                root.display().to_string()
            } else {
                q.default.clone()
            };
            step = rclone
                .answer("ici", &step.state, &answer)
                .await
                .expect("answer");
        }
        let t = RcloneTarget::new(rclone.clone(), "ici", "sauvegardes")
            .await
            .expect("target");
        assert!(!t.offsite());
        assert!(t.describe().contains("« ici » (alias)"));
        assert!(
            RcloneTarget::new(rclone.clone(), "absent", "")
                .await
                .is_err()
        );
        assert_eq!(t.list("").await.expect("empty"), Vec::new());
        let data = Bytes::from(vec![5u8; 700_000]);
        let n = t
            .put("maison/videos/x.mp4.rnvr", body_from_bytes(data.clone()))
            .await
            .expect("put");
        assert_eq!(n, 700_000);
        t.put(
            "maison/config/c.rnvr",
            body_from_bytes(Bytes::from_static(b"cfg")),
        )
        .await
        .expect("put");
        assert!(root.join("sauvegardes/maison/videos/x.mp4.rnvr").is_file());
        let all = t.list("").await.expect("list");
        assert_eq!(all.len(), 2);
        let videos = t.list("maison/videos/").await.expect("list");
        assert_eq!(
            videos,
            vec![RemoteEntry {
                path: "maison/videos/x.mp4.rnvr".to_owned(),
                bytes: 700_000
            }]
        );
        assert_eq!(t.list("maison/vid").await.expect("list").len(), 1);
        assert_eq!(t.list("autre/").await.expect("list"), Vec::new());
        let back = read_body(t.get("maison/videos/x.mp4.rnvr").await.expect("get"))
            .await
            .expect("read");
        assert_eq!(back, data.to_vec());
        let missing = t.get("maison/absent").await.expect_err("absent");
        assert_eq!(missing.kind, TargetErrorKind::NotFound);
        t.delete("maison/videos/x.mp4.rnvr").await.expect("delete");
        t.delete("maison/videos/x.mp4.rnvr").await.expect("again");
        assert_eq!(t.list("").await.expect("list").len(), 1);
        assert!(t.free_bytes().await.is_some());
        assert!(t.put("../x", body_from_bytes(Bytes::new())).await.is_err());
        rclone.stop().await;
    }
}
