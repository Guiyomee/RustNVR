//! Sending one file: read, compressed and encrypted on the worker thread of
//! the job, streamed to the target, recorded in the ledger once written.

use super::rate::RateLimit;
use crate::activity::{Activity, Counter, EntryKind, Item};
use crate::ledger::Ledger;
use crate::target::{BODY_QUEUE, Body, PIECE, Target, TargetError};
use crate::{BlobWriter, Encoding};
use bytes::Bytes;
use std::io::{self, Read as _, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Niceness of the worker threads: below recording and the interface.
pub(crate) const NICE: i32 = 10;

struct Request {
    local: PathBuf,
    enc: Encoding,
    out: mpsc::Sender<io::Result<Bytes>>,
    /// Told the bytes of the file read (the « Activité » tab).
    counter: Option<Counter>,
}

/// The thread of a job reading, compressing and encrypting files (disk
/// work and CPU off the runtime, at a low priority).
pub struct Worker {
    requests: std::sync::mpsc::Sender<Request>,
}

/// Sends what is written as pieces of a [`Body`], waiting for the rate.
struct Pieces {
    out: mpsc::Sender<io::Result<Bytes>>,
    rate: Arc<RateLimit>,
    buf: Vec<u8>,
}

impl Pieces {
    fn push(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let piece = Bytes::from(std::mem::replace(&mut self.buf, Vec::with_capacity(PIECE)));
        let wait = self.rate.wait_for(piece.len() as u64);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
        self.out
            .blocking_send(Ok(piece))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "upload stopped"))
    }
}

impl Write for Pieces {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= PIECE {
            self.push()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.push()
    }
}

fn encode(req: &Request, rate: &Arc<RateLimit>) -> io::Result<()> {
    let mut file = std::fs::File::open(&req.local)?;
    let pieces = Pieces {
        out: req.out.clone(),
        rate: rate.clone(),
        buf: Vec::with_capacity(PIECE),
    };
    let mut w = BlobWriter::new(pieces, &req.enc).map_err(io::Error::other)?;
    let mut buf = vec![0u8; PIECE];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                w.write_all(&buf[..n])?;
                if let Some(c) = &req.counter {
                    c(n as u64);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    w.finish()?.flush()
}

impl Worker {
    /// Starts the thread `bkp-<job>`.
    pub fn spawn(job: &str, rate: Arc<RateLimit>) -> io::Result<Self> {
        let (tx, rx) = std::sync::mpsc::channel::<Request>();
        std::thread::Builder::new()
            .name(format!("bkp-{job}"))
            .spawn(move || {
                if let Err(e) =
                    rustix::process::setpriority_process(Some(rustix::thread::gettid()), NICE)
                {
                    tracing::debug!(error = %e, "backup thread priority unchanged");
                }
                while let Ok(req) = rx.recv() {
                    if let Err(e) = encode(&req, &rate) {
                        let _ = req.out.blocking_send(Err(e));
                    }
                }
            })?;
        Ok(Self { requests: tx })
    }

    /// The content of `local` encoded with `enc`, as it is read;
    /// `counter` is told the bytes of `local` read.
    pub fn encode(&self, local: PathBuf, enc: Encoding, counter: Option<Counter>) -> Body {
        let (out, body) = mpsc::channel(BODY_QUEUE);
        if let Err(std::sync::mpsc::SendError(req)) = self.requests.send(Request {
            local,
            enc,
            out,
            counter,
        }) {
            let _ = req
                .out
                .try_send(Err(io::Error::other("backup thread stopped")));
        }
        body
    }
}

/// What [`send_file`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    /// Written; the size of the local file.
    Sent(u64),
    /// The ledger already has it, with the same size.
    AlreadyThere,
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Sends `local` to `remote` unless the ledger has it with the same size;
/// recorded in the ledger only once written. Shown in `activity` as
/// `item` while it goes, then as an entry.
#[allow(clippy::too_many_arguments)]
pub async fn send_file(
    target: &dyn Target,
    ledger: &dyn Ledger,
    worker: &Worker,
    local: &Path,
    remote: &str,
    enc: &Encoding,
    start_ms: Option<i64>,
    activity: &Arc<Activity>,
    item: Item,
) -> Result<SendOutcome, TargetError> {
    let bytes = tokio::fs::metadata(local)
        .await
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                TargetError::not_found(&local.display().to_string())
            } else {
                TargetError::other(format!("{} : {e}", local.display()))
            }
        })?
        .len();
    let known = ledger.sent_size(remote).await.map_err(TargetError::other)?;
    if known == Some(bytes) {
        return Ok(SendOutcome::AlreadyThere);
    }
    let started = std::time::Instant::now();
    let progress = activity.begin(item.clone(), bytes);
    let put = target
        .put(
            remote,
            worker.encode(local.to_owned(), enc.clone(), Some(progress.counter())),
        )
        .await;
    drop(progress);
    let written = match put {
        Ok(_) => ledger
            .mark_sent(remote, bytes, start_ms, now_ms())
            .await
            .map_err(TargetError::other),
        Err(e) => Err(e),
    };
    match written {
        Ok(()) => {
            activity.push(EntryKind::Sent, Some(item), bytes, started.elapsed(), None);
            Ok(SendOutcome::Sent(bytes))
        }
        Err(e) => {
            activity.push(
                EntryKind::Failed,
                Some(item),
                0,
                started.elapsed(),
                Some(e.message.clone()),
            );
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::MemoryLedger;
    use crate::target::{RemoteEntry, TargetError};
    use crate::{FolderTarget, MasterKey};
    use futures::FutureExt as _;
    use futures::future::BoxFuture;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// Counts the writes, fails them while `broken`.
    struct Flaky {
        inner: FolderTarget,
        puts: AtomicUsize,
        broken: AtomicBool,
    }

    impl Target for Flaky {
        fn list(&self, p: &str) -> BoxFuture<'_, Result<Vec<RemoteEntry>, TargetError>> {
            self.inner.list(p)
        }
        fn put(&self, path: &str, body: Body) -> BoxFuture<'_, Result<u64, TargetError>> {
            self.puts.fetch_add(1, Ordering::SeqCst);
            if self.broken.load(Ordering::SeqCst) {
                return async { Err(TargetError::other("réseau coupé")) }.boxed();
            }
            self.inner.put(path, body)
        }
        fn get(&self, p: &str) -> BoxFuture<'_, Result<Body, TargetError>> {
            self.inner.get(p)
        }
        fn delete(&self, p: &str) -> BoxFuture<'_, Result<(), TargetError>> {
            self.inner.delete(p)
        }
        fn free_bytes(&self) -> BoxFuture<'_, Option<u64>> {
            self.inner.free_bytes()
        }
        fn describe(&self) -> String {
            "flaky".to_owned()
        }
        fn offsite(&self) -> bool {
            false
        }
    }

    fn setup(broken: bool) -> (tempfile::TempDir, Flaky, PathBuf) {
        let dir = tempfile::tempdir().expect("dir");
        let src = dir.path().join("src.mp4");
        std::fs::write(
            &src,
            (0..700_000u32)
                .map(|i| (i % 241) as u8)
                .collect::<Vec<u8>>(),
        )
        .expect("write");
        let t = Flaky {
            inner: FolderTarget::new(dir.path().join("dest"), Arc::new(|| None)),
            puts: AtomicUsize::new(0),
            broken: AtomicBool::new(broken),
        };
        (dir, t, src)
    }

    fn it() -> Item {
        Item::new("video", Some("a"), "a.mp4")
    }

    fn plain() -> Encoding {
        Encoding {
            compress: false,
            key: None,
        }
    }

    #[tokio::test]
    async fn sends_then_skips() {
        let (_dir, t, src) = setup(false);
        let ledger = MemoryLedger::default();
        let worker = Worker::spawn("test", Arc::new(RateLimit::new(None))).expect("worker");
        let act = Arc::new(Activity::default());
        let first = send_file(
            &t,
            &ledger,
            &worker,
            &src,
            "m/v/a.mp4",
            &plain(),
            Some(5),
            &act,
            it(),
        )
        .await
        .expect("send");
        assert_eq!(first, SendOutcome::Sent(700_000));
        assert_eq!(ledger.totals("").await.expect("totals"), (1, 700_000));
        let snap = act.snapshot(0);
        assert_eq!(snap.entries.len(), 1);
        assert_eq!(snap.entries[0].kind, EntryKind::Sent);
        assert!(snap.current.is_none());
        let again = send_file(
            &t,
            &ledger,
            &worker,
            &src,
            "m/v/a.mp4",
            &plain(),
            Some(5),
            &act,
            it(),
        )
        .await
        .expect("send");
        assert_eq!(again, SendOutcome::AlreadyThere);
        assert_eq!(t.puts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn failed_put_leaves_ledger_untouched() {
        let (_dir, t, src) = setup(true);
        let ledger = MemoryLedger::default();
        let worker = Worker::spawn("test", Arc::new(RateLimit::new(None))).expect("worker");
        let act = Arc::new(Activity::default());
        assert!(
            send_file(
                &t,
                &ledger,
                &worker,
                &src,
                "m/a.mp4",
                &plain(),
                None,
                &act,
                it()
            )
            .await
            .is_err()
        );
        assert_eq!(ledger.totals("").await.expect("totals"), (0, 0));
        let snap = act.snapshot(0);
        assert_eq!(snap.entries[0].kind, EntryKind::Failed);
        assert!(snap.entries[0].message.is_some());
        assert!(snap.current.is_none());
        t.broken.store(false, Ordering::SeqCst);
        let ok = send_file(
            &t,
            &ledger,
            &worker,
            &src,
            "m/a.mp4",
            &plain(),
            None,
            &act,
            it(),
        )
        .await
        .expect("send");
        assert_eq!(ok, SendOutcome::Sent(700_000));
    }

    #[tokio::test]
    async fn sent_file_decodes_to_original() {
        let (dir, t, src) = setup(false);
        let ledger = MemoryLedger::default();
        let worker = Worker::spawn("test", Arc::new(RateLimit::new(None))).expect("worker");
        let act = Arc::new(Activity::default());
        let enc = Encoding {
            compress: true,
            key: Some(MasterKey::generate().expect("key")),
        };
        send_file(
            &t,
            &ledger,
            &worker,
            &src,
            "m/a.mp4.zst.rnvr",
            &enc,
            None,
            &act,
            it(),
        )
        .await
        .expect("send");
        let stored = std::fs::read(dir.path().join("dest/m/a.mp4.zst.rnvr")).expect("read");
        let mut back = Vec::new();
        crate::decode(stored.as_slice(), &mut back, &enc).expect("decode");
        assert_eq!(back, std::fs::read(&src).expect("read"));
    }

    #[tokio::test]
    async fn missing_local_file_is_an_error() {
        let (dir, t, _src) = setup(false);
        let ledger = MemoryLedger::default();
        let worker = Worker::spawn("test", Arc::new(RateLimit::new(None))).expect("worker");
        let act = Arc::new(Activity::default());
        let gone = dir.path().join("gone.mp4");
        let err = send_file(
            &t,
            &ledger,
            &worker,
            &gone,
            "m/g.mp4",
            &plain(),
            None,
            &act,
            it(),
        )
        .await
        .expect_err("gone");
        assert_eq!(err.kind, crate::TargetErrorKind::NotFound);
        assert!(t.list("").await.expect("list").is_empty());
    }
}
