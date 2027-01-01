//! Where backups are written: the [`Target`] trait.
//!
//! Paths are relative, `/`-separated, without `.`, `..` or empty parts
//! ([`check_path`]); a target never writes outside its root or prefix.

use bytes::Bytes;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::io;
use tokio::sync::mpsc;

/// Content of a file, in pieces; an `Err` aborts the write.
pub type Body = mpsc::Receiver<io::Result<Bytes>>;

/// Pieces of a [`Body`] in flight at most.
pub const BODY_QUEUE: usize = 4;
/// Size of the pieces read from files.
pub const PIECE: usize = 256 * 1024;

/// A file on a target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteEntry {
    /// Relative path.
    pub path: String,
    /// Size in bytes (as stored: compressed and encrypted).
    pub bytes: u64,
}

/// What kind of failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetErrorKind {
    /// The target cannot be used now (share not mounted, read-only…).
    Unavailable,
    /// No such file.
    NotFound,
    /// Anything else (network, refused…).
    Other,
}

/// A failure of a target; the message (French, for the interface) never
/// holds a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetError {
    /// What kind of failure.
    pub kind: TargetErrorKind,
    /// What happened.
    pub message: String,
}

impl TargetError {
    /// A failure of kind [`TargetErrorKind::Other`].
    pub fn other(message: impl Into<String>) -> Self {
        Self {
            kind: TargetErrorKind::Other,
            message: message.into(),
        }
    }

    /// A failure of kind [`TargetErrorKind::Unavailable`].
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            kind: TargetErrorKind::Unavailable,
            message: message.into(),
        }
    }

    /// A failure of kind [`TargetErrorKind::NotFound`].
    pub fn not_found(path: &str) -> Self {
        Self {
            kind: TargetErrorKind::NotFound,
            message: format!("{path} : absent"),
        }
    }
}

impl std::fmt::Display for TargetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TargetError {}

/// A place backups are written to.
pub trait Target: Send + Sync {
    /// Files whose path starts with `prefix` (`""`: all).
    fn list(&self, prefix: &str) -> BoxFuture<'_, Result<Vec<RemoteEntry>, TargetError>>;
    /// Writes `path` from `body`, replacing it; the file appears only once
    /// complete. Returns the bytes written.
    fn put(&self, path: &str, body: Body) -> BoxFuture<'_, Result<u64, TargetError>>;
    /// Reads `path`.
    fn get(&self, path: &str) -> BoxFuture<'_, Result<Body, TargetError>>;
    /// Deletes `path`; a file already absent is fine.
    fn delete(&self, path: &str) -> BoxFuture<'_, Result<(), TargetError>>;
    /// Free space, when the target knows it.
    fn free_bytes(&self) -> BoxFuture<'_, Option<u64>>;
    /// What it is, for people (never a secret).
    fn describe(&self) -> String;
    /// Away from the server (another building, a provider): the « 1 » of
    /// the 3-2-1 rule.
    fn offsite(&self) -> bool;
    /// The files are not encrypted nor compressed for this target: the
    /// receiver reads them as they are (HTTPS protects them in transit).
    fn media_in_clear(&self) -> bool {
        false
    }
}

/// Refuses a path that is not relative and plain.
pub fn check_path(path: &str) -> Result<(), TargetError> {
    let bad = path.is_empty()
        || path.contains('\\')
        || path.contains('\0')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if bad {
        return Err(TargetError::other(format!("chemin refusé : {path:?}")));
    }
    Ok(())
}

/// A body of `data`, in pieces of [`PIECE`].
pub fn body_from_bytes(data: Bytes) -> Body {
    let (tx, rx) = mpsc::channel(BODY_QUEUE);
    tokio::spawn(async move {
        let mut rest = data;
        while !rest.is_empty() {
            let piece = rest.split_to(rest.len().min(PIECE));
            if tx.send(Ok(piece)).await.is_err() {
                return;
            }
        }
    });
    rx
}

/// The whole of a body (small files only: configurations, manifests).
pub async fn read_body(mut body: Body) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(piece) = body.recv().await {
        out.extend_from_slice(&piece?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escaping_paths() {
        for bad in [
            "", "/x", "../x", "a/../b", "a//b", "a/./b", "a\\b", "a/", "a\0b",
        ] {
            assert!(check_path(bad).is_err(), "{bad:?}");
        }
        for good in [
            "x",
            "a/b/c.mp4",
            "maison/videos/jardin/2026-12-31/x.mp4.rnvr",
            ".rustnvr-backups/x",
        ] {
            assert!(check_path(good).is_ok(), "{good:?}");
        }
    }

    #[tokio::test]
    async fn body_roundtrip() {
        let data = bytes::Bytes::from(vec![7u8; 600_000]);
        let body = body_from_bytes(data.clone());
        assert_eq!(read_body(body).await.expect("read"), data.to_vec());
    }
}
