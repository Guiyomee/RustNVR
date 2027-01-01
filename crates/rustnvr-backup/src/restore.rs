//! Reading a backup back: opening it (passphrase or recovery code), what it
//! holds, and its files decoded (from their names: `.zst`, `.rnvr`), on a
//! thread of low priority.

use crate::engine::job::{LEGACY_PREFIX, Manifest, stamp_ms};
use crate::engine::paths::{MANIFEST, parse_video_path};
use crate::engine::send::NICE;
use crate::target::{Body, RemoteEntry, Target, TargetError, TargetErrorKind, read_body};
use crate::{BlobError, BlobWriter, Encoding, MasterKey, decode};
use base64::Engine as _;
use bytes::Bytes;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

/// Longest wait for the next piece of a file read back from a target (a
/// big file over a slow link takes as long as it needs while it comes).
pub const RESTORE_IDLE_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 120 });

/// How a backup is opened.
pub enum Access {
    /// The passphrase of the installation that made it.
    Passphrase(String),
    /// Its recovery code (the master key, printed).
    RecoveryCode(String),
    /// The key and passphrase of a job of this installation.
    Key {
        /// The master key.
        key: MasterKey,
        /// The passphrase, when there is one.
        passphrase: Option<String>,
    },
}

/// A backup opened: who made it and what opens its files. Never shown
/// whole (it holds the keys).
pub struct Opened {
    /// Name of the installation on the target.
    pub origin: String,
    /// Version of RustNVR that wrote the manifest.
    pub rustnvr: Option<String>,
    /// When the backup was first made.
    pub created_ms: Option<i64>,
    /// Cameras named in the manifest: id, name.
    pub cameras: Vec<(String, String)>,
    /// Keys to try on an encrypted file: the master key first.
    pub keys: Vec<MasterKey>,
    /// The passphrase (configurations), when known.
    pub passphrase: Option<String>,
}

/// A configuration or a database copy on the target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    /// Path on the target.
    pub path: String,
    /// When it was made, from its name.
    pub at_ms: Option<i64>,
    /// Size on the target.
    pub bytes: u64,
}

/// The recordings of one day of a camera.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredDay {
    /// `YYYY-MM-DD` (UTC).
    pub day: String,
    /// Segments.
    pub files: u64,
    /// Their size on the target.
    pub bytes: u64,
}

/// The recordings of a camera.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredCamera {
    /// Identifier.
    pub id: String,
    /// Name from the manifest (else the identifier).
    pub name: String,
    /// Its days, oldest first.
    pub days: Vec<StoredDay>,
}

/// What a backup holds (one listing of the target).
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// Configurations, newest first.
    pub configs: Vec<StoredFile>,
    /// Database copies, newest first.
    pub databases: Vec<StoredFile>,
    /// Cameras with recordings.
    pub cameras: Vec<StoredCamera>,
    /// Event pictures.
    pub thumbnails: u64,
    /// Finished time-lapses.
    pub timelapses: u64,
    /// Every file listed under the origin.
    pub entries: Vec<RemoteEntry>,
}

fn other(message: impl Into<String>) -> TargetError {
    TargetError::other(message)
}

fn blob_error(e: &BlobError) -> TargetError {
    other(e.to_string())
}

/// The passphrase encrypted with `key`, base64 (for the manifest).
pub(crate) fn seal_passphrase(key: &MasterKey, passphrase: &str) -> Option<String> {
    let enc = Encoding {
        compress: false,
        key: Some(key.clone()),
    };
    let mut w = BlobWriter::new(Vec::new(), &enc).ok()?;
    w.write_all(passphrase.as_bytes()).ok()?;
    let data = w.finish().ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(data))
}

/// The passphrase sealed by [`seal_passphrase`], when `key` opens it.
pub(crate) fn open_passphrase(key: &MasterKey, sealed: &str) -> Option<String> {
    let data = base64::engine::general_purpose::STANDARD
        .decode(sealed)
        .ok()?;
    let enc = Encoding {
        compress: false,
        key: Some(key.clone()),
    };
    let mut out = Vec::new();
    decode(data.as_slice(), &mut out, &enc).ok()?;
    String::from_utf8(out).ok()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

/// The manifest of `origin`, if there is one.
pub(crate) async fn read_manifest(
    target: &dyn Target,
    origin: &str,
) -> Result<Option<Manifest>, TargetError> {
    match target.get(&format!("{origin}/{MANIFEST}")).await {
        Ok(body) => {
            let data = read_body(body)
                .await
                .map_err(|e| other(format!("lecture du manifeste : {e}")))?;
            serde_json::from_slice(&data)
                .map(Some)
                .map_err(|_| other("manifeste illisible"))
        }
        Err(e) if e.kind == TargetErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The previous keys of `manifest` that `passphrase` opens (Argon2: off
/// the runtime).
pub(crate) async fn previous_keys(manifest: &Manifest, passphrase: &str) -> Vec<MasterKey> {
    let wrapped = manifest.previous_keys.clone();
    let p = passphrase.to_owned();
    blocking(move || {
        wrapped
            .iter()
            .filter_map(|w| w.unwrap(&p).ok())
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default()
}

/// The only origin at the root of `target` (none or several: an error
/// naming them).
async fn only_origin(target: &dyn Target) -> Result<String, TargetError> {
    let mut found: Vec<String> = target
        .list("")
        .await?
        .into_iter()
        .filter_map(|e| {
            let (origin, rest) = e.path.split_once('/')?;
            (rest == MANIFEST).then(|| origin.to_owned())
        })
        .collect();
    found.sort();
    found.dedup();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(other("aucune sauvegarde RustNVR à cet endroit")),
        _ => Err(other(format!(
            "plusieurs installations sauvegardées ici ({}) : précisez son nom",
            found.join(", ")
        ))),
    }
}

/// Opens the backup of `origin` (`None`: the only one on the target).
pub async fn open(
    target: &dyn Target,
    origin: Option<&str>,
    access: Access,
) -> Result<Opened, TargetError> {
    let origin = match origin.map(str::trim).filter(|o| !o.is_empty()) {
        Some(o) => o.to_owned(),
        None => only_origin(target).await?,
    };
    let manifest = read_manifest(target, &origin).await?;
    let Some(m) = manifest else {
        // The automatic backup of the configuration had no manifest.
        let legacy = target.list(LEGACY_PREFIX).await?;
        if !legacy.iter().any(|e| e.path.ends_with(".rnvrbak")) {
            return Err(other(format!(
                "aucune sauvegarde « {origin} » à cet endroit"
            )));
        }
        let passphrase = match access {
            Access::Passphrase(p) => Some(p),
            Access::Key { passphrase, .. } => passphrase,
            Access::RecoveryCode(_) => None,
        };
        return Ok(Opened {
            origin,
            rustnvr: None,
            created_ms: None,
            cameras: Vec::new(),
            keys: Vec::new(),
            passphrase,
        });
    };
    let (master, passphrase) = match access {
        Access::Passphrase(p) => {
            let master = match m.key.clone() {
                Some(w) => {
                    let p2 = p.clone();
                    let k = blocking(move || w.unwrap(&p2))
                        .await
                        .ok_or_else(|| other("ouverture interrompue"))?
                        .map_err(|e| blob_error(&e))?;
                    Some(k)
                }
                None => None,
            };
            (master, Some(p))
        }
        Access::RecoveryCode(code) => {
            let k = MasterKey::from_recovery_code(&code).map_err(|e| blob_error(&e))?;
            let passphrase =
                match m.passphrase.as_deref() {
                    Some(sealed) => Some(open_passphrase(&k, sealed).ok_or_else(|| {
                        other("cette clé de secours n'ouvre pas cette sauvegarde")
                    })?),
                    None => None,
                };
            (Some(k), passphrase)
        }
        Access::Key { key, passphrase } => (Some(key), passphrase),
    };
    let mut keys: Vec<MasterKey> = master.into_iter().collect();
    if let Some(p) = &passphrase {
        keys.extend(previous_keys(&m, p).await);
    }
    Ok(Opened {
        origin,
        rustnvr: Some(m.rustnvr.clone()),
        created_ms: Some(m.created_ms),
        cameras: m
            .cameras
            .iter()
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect(),
        keys,
        passphrase,
    })
}

/// What the backup `opened` holds: one listing of its origin (and of the
/// configurations of the automatic backup, at the root).
pub async fn catalog(target: &dyn Target, opened: &Opened) -> Result<Catalog, TargetError> {
    let prefix = format!("{}/", opened.origin);
    let mut entries = target.list(&prefix).await?;
    // Not in a folder of an installation: the automatic backup of the
    // configuration made before the backup jobs.
    entries.extend(
        target
            .list(LEGACY_PREFIX)
            .await?
            .into_iter()
            .filter(|e| !e.path.contains('/') && e.path.ends_with(".rnvrbak")),
    );
    let mut cat = Catalog::default();
    let mut days: BTreeMap<String, BTreeMap<String, (u64, u64)>> = BTreeMap::new();
    for e in &entries {
        let rel = e.path.strip_prefix(&prefix).unwrap_or(&e.path);
        if rel.ends_with(".part") {
            continue;
        }
        let stored = || StoredFile {
            path: e.path.clone(),
            at_ms: stamp_ms(&e.path, "rustnvr-config-")
                .or_else(|| stamp_ms(&e.path, "rustnvr-db-")),
            bytes: e.bytes,
        };
        if (rel.starts_with("config/") || !rel.contains('/')) && rel.ends_with(".rnvrbak") {
            cat.configs.push(stored());
        } else if rel.starts_with("db/rustnvr-db-") {
            cat.databases.push(stored());
        } else if rel.starts_with("videos/") {
            if let Some((camera, day, _, _)) = parse_video_path(rel) {
                let d = days.entry(camera).or_default().entry(day).or_default();
                d.0 += 1;
                d.1 += e.bytes;
            }
        } else if rel.starts_with("images/thumbnails/") {
            cat.thumbnails += 1;
        } else if rel.starts_with("images/timelapses") {
            cat.timelapses += 1;
        }
    }
    let newest_first =
        |a: &StoredFile, b: &StoredFile| b.at_ms.cmp(&a.at_ms).then(b.path.cmp(&a.path));
    cat.configs.sort_by(newest_first);
    cat.databases.sort_by(newest_first);
    cat.cameras = days
        .into_iter()
        .map(|(id, d)| StoredCamera {
            name: opened
                .cameras
                .iter()
                .find(|(c, _)| c == &id)
                .map_or_else(|| id.clone(), |(_, n)| n.clone()),
            id,
            days: d
                .into_iter()
                .map(|(day, (files, bytes))| StoredDay { day, files, bytes })
                .collect(),
        })
        .collect();
    cat.entries = entries;
    Ok(cat)
}

/// A [`Body`] read as a stream (on a thread, never on the runtime).
struct BodyReader {
    body: Body,
    piece: Bytes,
}

impl Read for BodyReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.piece.is_empty() {
            match self.body.blocking_recv() {
                Some(piece) => self.piece = piece?,
                None => return Ok(0),
            }
        }
        let n = buf.len().min(self.piece.len());
        buf[..n].copy_from_slice(&self.piece.split_to(n));
        Ok(n)
    }
}

/// Counts what goes through.
struct Counted<W> {
    inner: W,
    bytes: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(data)?;
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The name of a file on a target says how it was written.
fn encoding_of(path: &str, key: Option<MasterKey>) -> Encoding {
    let base = path.strip_suffix(".rnvr").unwrap_or(path);
    Encoding {
        compress: base.ends_with(".zst"),
        key,
    }
}

/// The name of a file once decoded (`.zst`, `.rnvr` removed).
pub fn decoded_name(name: &str) -> &str {
    let mut n = name;
    for s in [".rnvr", ".zst"] {
        n = n.strip_suffix(s).unwrap_or(n);
    }
    n
}

type Attempt<W> = Result<(Result<u64, BlobError>, u64, W), io::Error>;

/// Reads `path` from `target` and decodes it into what `open` gives, on a
/// thread of low priority. An encrypted file is tried with each of `keys`
/// (a key that does not open it fails on its first chunk).
pub async fn read_into<W, F>(
    target: &dyn Target,
    path: &str,
    keys: &[MasterKey],
    open: F,
) -> Result<(u64, W), TargetError>
where
    W: Write + Send + 'static,
    F: Fn() -> io::Result<W> + Send + Sync + 'static,
{
    let candidates: Vec<Option<MasterKey>> = if path.ends_with(".rnvr") {
        if keys.is_empty() {
            return Err(other("fichier chiffré : la clé manque"));
        }
        keys.iter().cloned().map(Some).collect()
    } else {
        vec![None]
    };
    let open = Arc::new(open);
    let last = candidates.len() - 1;
    for (i, key) in candidates.into_iter().enumerate() {
        let mut from_target = target.get(path).await?;
        // The pieces go to the thread through this queue: when nothing
        // comes for too long, it is closed and the thread stops.
        let (forward, body) = tokio::sync::mpsc::channel(crate::target::BODY_QUEUE);
        let enc = encoding_of(path, key);
        let open = open.clone();
        let (tx, rx) = tokio::sync::oneshot::channel::<Attempt<W>>();
        std::thread::Builder::new()
            .name("bkp-restore".to_owned())
            .spawn(move || {
                if let Err(e) =
                    rustix::process::setpriority_process(Some(rustix::thread::gettid()), NICE)
                {
                    tracing::debug!(error = %e, "restore thread priority unchanged");
                }
                let attempt = open().map(|w| {
                    let mut out = Counted { inner: w, bytes: 0 };
                    let reader = BodyReader {
                        body,
                        piece: Bytes::new(),
                    };
                    let r = decode(reader, &mut out, &enc);
                    (r, out.bytes, out.inner)
                });
                let _ = tx.send(attempt);
            })
            .map_err(|e| other(format!("lecture impossible : {e}")))?;
        let stalled = loop {
            match timeout(RESTORE_IDLE_TIMEOUT, from_target.recv()).await {
                Err(_) => break true,
                Ok(None) => break false,
                Ok(Some(piece)) => {
                    let failed = piece.is_err();
                    // Sent: the thread ended (it read all it wanted).
                    if forward.send(piece).await.is_err() || failed {
                        break false;
                    }
                }
            }
        };
        // Closed: the thread reads the end of the queue, then stops.
        drop(forward);
        drop(from_target);
        let attempt = timeout(RESTORE_IDLE_TIMEOUT, rx).await;
        if stalled {
            return Err(other("lecture interrompue : la destination ne répond plus"));
        }
        let attempt = attempt
            .map_err(|_| other("lecture interrompue"))?
            .map_err(|_| other("lecture interrompue"))?
            .map_err(|e| other(format!("écriture impossible : {e}")))?;
        match attempt {
            (Ok(n), _, w) => return Ok((n, w)),
            (Err(BlobError::Damaged), 0, _) if i < last => {}
            (Err(e), _, _) => return Err(blob_error(&e)),
        }
    }
    Err(other("aucune clé n'ouvre ce fichier"))
}

/// `<to>.part`.
fn part_of(to: &Path) -> PathBuf {
    let mut p = to.as_os_str().to_owned();
    p.push(".part");
    PathBuf::from(p)
}

/// Reads `path` from `target` into the file `to`: decoded into `to.part`,
/// written to the disk, then renamed. Returns the bytes written.
pub async fn fetch(
    target: &dyn Target,
    path: &str,
    keys: &[MasterKey],
    to: &Path,
) -> Result<u64, TargetError> {
    let part = part_of(to);
    let p = part.clone();
    let read = read_into(target, path, keys, move || {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::File::create(&p)
    })
    .await;
    let to = to.to_path_buf();
    let finished = blocking(move || match read {
        Ok((n, file)) => {
            let done = file
                .sync_all()
                .and_then(|()| std::fs::rename(&part, &to))
                .map_err(|e| other(format!("écriture impossible : {e}")));
            if done.is_err() {
                let _ = std::fs::remove_file(&part);
            }
            done.map(|()| n)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    })
    .await;
    finished.unwrap_or_else(|| Err(other("écriture interrompue")))
}

/// The beginning of what is written, the rest counted only (checks).
#[derive(Default)]
pub(crate) struct Probe {
    pub(crate) head: Vec<u8>,
}

impl Write for Probe {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let room = 16usize.saturating_sub(self.head.len());
        self.head.extend_from_slice(&data[..room.min(data.len())]);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FolderTarget;

    #[test]
    fn passphrase_sealed_and_opened() {
        let k = MasterKey::generate().expect("key");
        let sealed = seal_passphrase(&k, "une phrase").expect("seal");
        assert!(!sealed.contains("une phrase"));
        assert_eq!(open_passphrase(&k, &sealed).as_deref(), Some("une phrase"));
        let other = MasterKey::generate().expect("key");
        assert_eq!(open_passphrase(&other, &sealed), None);
    }

    #[test]
    fn names_once_decoded() {
        assert_eq!(decoded_name("a.mp4.zst.rnvr"), "a.mp4");
        assert_eq!(decoded_name("a.mp4.rnvr"), "a.mp4");
        assert_eq!(decoded_name("a.jpg"), "a.jpg");
        assert!(encoding_of("db/x.sqlite.zst.rnvr", None).compress);
        assert!(!encoding_of("v/a.mp4.rnvr", None).compress);
    }

    /// A target whose files start, then never end.
    struct Stalled {
        senders: std::sync::Mutex<Vec<tokio::sync::mpsc::Sender<io::Result<Bytes>>>>,
    }

    impl Target for Stalled {
        fn list(
            &self,
            _: &str,
        ) -> futures::future::BoxFuture<'_, Result<Vec<crate::RemoteEntry>, TargetError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn put(
            &self,
            _: &str,
            _: Body,
        ) -> futures::future::BoxFuture<'_, Result<u64, TargetError>> {
            Box::pin(async { Ok(0) })
        }
        fn get(&self, _: &str) -> futures::future::BoxFuture<'_, Result<Body, TargetError>> {
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            let _ = tx.try_send(Ok(Bytes::from_static(b"debut")));
            self.senders.lock().expect("lock").push(tx);
            Box::pin(async { Ok(rx) })
        }
        fn delete(&self, _: &str) -> futures::future::BoxFuture<'_, Result<(), TargetError>> {
            Box::pin(async { Ok(()) })
        }
        fn free_bytes(&self) -> futures::future::BoxFuture<'_, Option<u64>> {
            Box::pin(async { None })
        }
        fn describe(&self) -> String {
            "stalled".to_owned()
        }
        fn offsite(&self) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn a_read_without_progress_stops() {
        let dir = tempfile::tempdir().expect("dir");
        let target = Stalled {
            senders: std::sync::Mutex::new(Vec::new()),
        };
        let to = dir.path().join("a.mp4");
        let e = tokio::time::timeout(
            Duration::from_secs(10),
            fetch(&target, "o/videos/a.mp4", &[], &to),
        )
        .await
        .expect("stops on its own")
        .expect_err("stalled");
        assert!(e.message.contains("ne répond plus"), "{}", e.message);
        assert!(!to.exists() && !part_of(&to).exists());
    }

    #[tokio::test]
    async fn fetch_tries_every_key_and_writes_atomically() {
        let dir = tempfile::tempdir().expect("dir");
        let target = FolderTarget::new(dir.path().join("t"), Arc::new(|| None));
        let (k1, k2) = (
            MasterKey::generate().expect("key"),
            MasterKey::generate().expect("key"),
        );
        let enc = Encoding {
            compress: true,
            key: Some(k1.clone()),
        };
        let mut w = BlobWriter::new(Vec::new(), &enc).expect("writer");
        w.write_all(b"contenu de test").expect("write");
        let blob = w.finish().expect("finish");
        target
            .put(
                "o/videos/a.mp4.zst.rnvr",
                crate::target::body_from_bytes(blob.into()),
            )
            .await
            .expect("put");
        let to = dir.path().join("out/a.mp4");
        let n = fetch(&target, "o/videos/a.mp4.zst.rnvr", &[k2.clone(), k1], &to)
            .await
            .expect("fetch");
        assert_eq!(n, 15);
        assert_eq!(std::fs::read(&to).expect("read"), b"contenu de test");
        assert!(!part_of(&to).exists());
        // No key opens it: an error, nothing left behind.
        let to2 = dir.path().join("out/b.mp4");
        assert!(
            fetch(&target, "o/videos/a.mp4.zst.rnvr", &[k2], &to2)
                .await
                .is_err()
        );
        assert!(!to2.exists() && !part_of(&to2).exists());
    }
}
