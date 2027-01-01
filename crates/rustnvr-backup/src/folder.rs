//! A folder target: the local disk or a mounted share.
//!
//! Files are written as `<path>.part` (owner only), synced, then renamed:
//! a file under its final name is always complete. Every operation first
//! asks whether the folder may be used (a share not mounted must never be
//! replaced by its empty mount point on the system disk). Disk work runs
//! off the runtime.

use crate::target::{
    BODY_QUEUE, Body, PIECE, RemoteEntry, Target, TargetError, TargetErrorKind, check_path,
};
use bytes::Bytes;
use futures::FutureExt as _;
use futures::future::BoxFuture;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Says why the folder cannot be used now (`None`: it can). Blocking.
pub type FolderCheck = Arc<dyn Fn() -> Option<String> + Send + Sync>;

const PART: &str = ".part";

/// A folder written to.
#[derive(Clone)]
pub struct FolderTarget {
    root: PathBuf,
    check: FolderCheck,
}

impl std::fmt::Debug for FolderTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FolderTarget")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

fn io_error(path: &Path, e: &io::Error) -> TargetError {
    if e.kind() == io::ErrorKind::NotFound {
        TargetError {
            kind: TargetErrorKind::NotFound,
            message: format!("{} : absent", path.display()),
        }
    } else {
        TargetError::other(format!("{} : {e}", path.display()))
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, TargetError> + Send + 'static,
) -> Result<T, TargetError> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err(TargetError::other("tâche interrompue")))
}

impl FolderTarget {
    /// The folder `root`, used only while `check` finds nothing wrong.
    pub fn new(root: PathBuf, check: FolderCheck) -> Self {
        Self { root, check }
    }

    fn usable(&self) -> Result<(), TargetError> {
        match (self.check)() {
            Some(reason) => Err(TargetError::unavailable(reason)),
            None => Ok(()),
        }
    }

    fn put_blocking(&self, path: &str, mut body: Body) -> Result<u64, TargetError> {
        self.usable()?;
        let dest = self.root.join(path);
        let mut part = dest.clone().into_os_string();
        part.push(PART);
        let part = PathBuf::from(part);
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| io_error(dir, &e))?;
        }
        let written = (|| -> Result<u64, TargetError> {
            let mut file = private_file(&part).map_err(|e| io_error(&part, &e))?;
            let mut n = 0u64;
            while let Some(piece) = body.blocking_recv() {
                let piece = piece.map_err(|e| body_error(&e))?;
                file.write_all(&piece).map_err(|e| io_error(&part, &e))?;
                n += piece.len() as u64;
            }
            file.sync_all().map_err(|e| io_error(&part, &e))?;
            std::fs::rename(&part, &dest).map_err(|e| io_error(&dest, &e))?;
            Ok(n)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&part);
            remove_empty_dirs(&self.root, dest.parent());
        }
        written
    }

    fn list_blocking(&self, prefix: &str) -> Result<Vec<RemoteEntry>, TargetError> {
        self.usable()?;
        // Walk from the deepest folder the prefix names.
        let start = prefix.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut out = Vec::new();
        let mut stack = vec![if start.is_empty() {
            self.root.clone()
        } else {
            self.root.join(start)
        }];
        while let Some(dir) = stack.pop() {
            let entries = match std::fs::read_dir(&dir) {
                Ok(e) => e,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(io_error(&dir, &e)),
            };
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() {
                    // Only the folders that may hold the prefix.
                    let wanted = relative(&self.root, &path).is_some_and(|rel| {
                        let rel = format!("{rel}/");
                        rel.starts_with(prefix) || prefix.starts_with(&rel)
                    });
                    if wanted {
                        stack.push(path);
                    }
                    continue;
                }
                let Some(rel) = relative(&self.root, &path) else {
                    continue;
                };
                if !kind.is_file() || rel.ends_with(PART) || !rel.starts_with(prefix) {
                    continue;
                }
                let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                out.push(RemoteEntry { path: rel, bytes });
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    fn delete_blocking(&self, path: &str) -> Result<(), TargetError> {
        self.usable()?;
        let file = self.root.join(path);
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io_error(&file, &e)),
        }
        remove_empty_dirs(&self.root, file.parent());
        Ok(())
    }
}

/// A failure to read what is sent: a local file gone is « not found ».
pub(crate) fn body_error(e: &io::Error) -> TargetError {
    if e.kind() == io::ErrorKind::NotFound {
        TargetError {
            kind: TargetErrorKind::NotFound,
            message: format!("lecture : {e}"),
        }
    } else {
        TargetError::other(format!("lecture : {e}"))
    }
}

/// `path` under `root`, `/`-separated.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.iter().map(|p| p.to_str()).collect();
    Some(parts?.join("/"))
}

/// Removes the folders left empty from `dir` up to `root` (excluded).
fn remove_empty_dirs(root: &Path, mut dir: Option<&Path>) {
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

fn private_file(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

impl Target for FolderTarget {
    fn list(&self, prefix: &str) -> BoxFuture<'_, Result<Vec<RemoteEntry>, TargetError>> {
        let this = self.clone();
        let prefix = prefix.to_owned();
        blocking(move || this.list_blocking(&prefix)).boxed()
    }

    fn put(&self, path: &str, body: Body) -> BoxFuture<'_, Result<u64, TargetError>> {
        let this = self.clone();
        let path = path.to_owned();
        async move {
            check_path(&path)?;
            blocking(move || this.put_blocking(&path, body)).await
        }
        .boxed()
    }

    fn get(&self, path: &str) -> BoxFuture<'_, Result<Body, TargetError>> {
        let this = self.clone();
        let path = path.to_owned();
        async move {
            check_path(&path)?;
            let file = blocking(move || {
                this.usable()?;
                let p = this.root.join(&path);
                std::fs::File::open(&p).map_err(|e| io_error(&p, &e))
            })
            .await?;
            let (tx, rx) = tokio::sync::mpsc::channel(BODY_QUEUE);
            tokio::task::spawn_blocking(move || {
                let mut file = file;
                loop {
                    let mut buf = vec![0u8; PIECE];
                    match file.read(&mut buf) {
                        Ok(0) => return,
                        Ok(n) => {
                            buf.truncate(n);
                            if tx.blocking_send(Ok(Bytes::from(buf))).is_err() {
                                return;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(e) => {
                            let _ = tx.blocking_send(Err(e));
                            return;
                        }
                    }
                }
            });
            Ok(rx)
        }
        .boxed()
    }

    fn delete(&self, path: &str) -> BoxFuture<'_, Result<(), TargetError>> {
        let this = self.clone();
        let path = path.to_owned();
        async move {
            check_path(&path)?;
            blocking(move || this.delete_blocking(&path)).await
        }
        .boxed()
    }

    fn free_bytes(&self) -> BoxFuture<'_, Option<u64>> {
        let root = self.root.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                rustix::fs::statvfs(&root)
                    .ok()
                    .map(|s| s.f_bavail.saturating_mul(s.f_frsize))
            })
            .await
            .ok()
            .flatten()
        }
        .boxed()
    }

    fn describe(&self) -> String {
        format!("dossier {}", self.root.display())
    }

    fn offsite(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::{body_from_bytes, read_body};
    use bytes::Bytes;

    fn target(root: &Path) -> FolderTarget {
        FolderTarget::new(root.to_owned(), Arc::new(|| None))
    }

    #[tokio::test]
    async fn folder_put_list_get_delete() {
        let dir = tempfile::tempdir().expect("dir");
        let t = target(dir.path());
        let n = t
            .put("a/b/c.mp4", body_from_bytes(Bytes::from_static(b"abc")))
            .await
            .expect("put");
        assert_eq!(n, 3);
        let listed = t.list("a/").await.expect("list");
        assert_eq!(
            listed,
            vec![RemoteEntry {
                path: "a/b/c.mp4".to_owned(),
                bytes: 3
            }]
        );
        assert!(t.list("b/").await.expect("list").is_empty());
        let got = read_body(t.get("a/b/c.mp4").await.expect("get"))
            .await
            .expect("read");
        assert_eq!(got, b"abc");
        t.delete("a/b/c.mp4").await.expect("delete");
        assert!(t.list("").await.expect("list").is_empty());
        t.delete("a/b/c.mp4").await.expect("absent: fine");
        assert!(matches!(
            t.get("a/b/c.mp4").await.map(|_| ()),
            Err(TargetError {
                kind: TargetErrorKind::NotFound,
                ..
            })
        ));
        assert!(t.free_bytes().await.is_some());
        assert!(!t.offsite());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn folder_files_are_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("dir");
        let t = target(dir.path());
        t.put("x", body_from_bytes(Bytes::from_static(b"x")))
            .await
            .expect("put");
        let mode = std::fs::metadata(dir.path().join("x"))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[tokio::test]
    async fn folder_part_not_listed() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::create_dir_all(dir.path().join("v")).expect("mkdir");
        std::fs::write(dir.path().join("v/x.mp4.part"), b"x").expect("write");
        std::fs::write(dir.path().join("v/y.mp4"), b"yy").expect("write");
        let listed = target(dir.path()).list("").await.expect("list");
        assert_eq!(
            listed,
            vec![RemoteEntry {
                path: "v/y.mp4".to_owned(),
                bytes: 2
            }]
        );
    }

    #[tokio::test]
    async fn folder_refuses_unavailable_destination() {
        let dir = tempfile::tempdir().expect("dir");
        let t = FolderTarget::new(
            dir.path().to_owned(),
            Arc::new(|| Some("partage non monté".to_owned())),
        );
        let err = t
            .put("a/b.mp4", body_from_bytes(Bytes::from_static(b"abc")))
            .await
            .expect_err("unavailable");
        assert_eq!(err.kind, TargetErrorKind::Unavailable);
        assert!(err.message.contains("partage non monté"));
        assert!(t.delete("a/b.mp4").await.is_err());
        assert!(t.list("").await.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0);
    }

    #[tokio::test]
    async fn folder_body_error_leaves_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let t = target(dir.path());
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.send(Ok(Bytes::from_static(b"first")))
            .await
            .expect("send");
        tx.send(Err(std::io::Error::other("disk gone")))
            .await
            .expect("send");
        drop(tx);
        assert!(t.put("d/x.mp4", rx).await.is_err());
        let left: Vec<_> = walk(dir.path());
        assert!(left.iter().all(|p| p.is_dir()), "{left:?}");
    }

    fn walk(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(root).expect("dir").flatten() {
            out.push(e.path());
            if e.path().is_dir() {
                out.extend(walk(&e.path()));
            }
        }
        out
    }
}
