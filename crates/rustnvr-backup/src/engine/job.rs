//! A backup job: its task, its passes, its status.

use super::guard::{GroupCount, RECENT_DAYS, allowed_deletes, group_of};
use super::paths::{
    MANIFEST, config_path, database_path, events_path, image_path, parse_video_path,
    segment_start_ms, strip_suffix, video_path, with_origin, without_origin,
};
use super::plan::{in_window, next_window_start, window_start};
use super::rate::RateLimit;
use super::send::{SendOutcome, Worker, send_file};
use super::waiting::Waiting;
use crate::activity::{Activity, EntryKind, Item};
use crate::ledger::Ledger;
use crate::sources::{CameraSource, Sources};
use crate::status::JobStatus;
use crate::target::{Target, TargetError, TargetErrorKind, body_from_bytes, read_body};
use crate::{Encoding, MasterKey, WrappedKey};
use rustnvr_core::config::{BackupJob, BackupMode, BackupRetention, Compression};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

/// Finished segments waiting to be sent (instant mode); beyond, they are
/// taken by the next full pass.
const SEGMENT_QUEUE: usize = 256;
const COMMAND_QUEUE: usize = 64;
/// Instant mode: configuration, database, pictures and deletions…
const LIGHT_EVERY: Duration = Duration::from_secs(600);
/// … and every recording compared once a day.
const FULL_EVERY: Duration = Duration::from_secs(86_400);
const FIRST_RETRY: Duration = Duration::from_secs(60);
/// The live sender blocked by a failure of the target tries a segment
/// again after this (doubled each time, up to `MAX_RETRY`).
const LIVE_RETRY: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(60)
};
const MAX_RETRY: Duration = Duration::from_secs(1_800);
/// Deletions made by one pass at most.
const DELETES_PER_PASS: u32 = if cfg!(test) { 3 } else { 5_000 };
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
/// Files failing in a row beyond which a pass stops: the target is likely
/// down, even when its errors do not say so.
const MAX_FAILURES_IN_ROW: u32 = if cfg!(test) { 3 } else { 20 };
/// Names of the automatic backups of the configuration made before the
/// backup jobs, at the root of the target (kept for the job that took them
/// over).
pub(crate) const LEGACY_PREFIX: &str = "rustnvr-config-";

/// What a job is.
#[derive(Clone, Debug)]
pub struct JobSpec {
    /// Identifier of the job.
    pub id: String,
    /// Name of the installation on the target.
    pub origin: String,
    /// Its settings.
    pub config: BackupJob,
    /// The master key (required when the job encrypts).
    pub key: Option<MasterKey>,
    /// The passphrase, to wrap the key in the manifest.
    pub passphrase: Option<String>,
    /// Random identifier of this installation: two RustNVR never write
    /// under the same origin.
    pub installation: String,
}

enum Command {
    RunNow,
    Confirm,
    Verify,
    /// The live sender could not reach the target: a retry pass is due.
    LiveFailed,
}

/// Remote paths being sent: the live sender and a pass never send the same
/// segment at once.
type InFlight = Arc<std::sync::Mutex<HashSet<String>>>;

/// A remote path taken in [`InFlight`] until dropped.
struct Claim {
    set: InFlight,
    path: String,
}

impl Claim {
    /// `None`: someone else is sending it.
    fn take(set: &InFlight, path: &str) -> Option<Self> {
        let fresh = set
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_owned());
        fresh.then(|| Self {
            set: set.clone(),
            path: path.to_owned(),
        })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.path);
    }
}

/// How a file of `kind` is encoded for the target.
fn encoding_of(spec: &JobSpec, target: &dyn Target, kind: Kind) -> Encoding {
    let c = &spec.config;
    // A receiving RustNVR reads the recordings, pictures and events as
    // they are (HTTPS protects them on the way); the configuration and
    // the database stay encrypted with the master key.
    if target.media_in_clear() && kind != Kind::Database {
        return Encoding {
            compress: false,
            key: None,
        };
    }
    Encoding {
        compress: match c.compression {
            Compression::Off => false,
            Compression::Auto => matches!(kind, Kind::Database | Kind::Events),
            Compression::Strong => true,
        },
        key: if c.encrypt { spec.key.clone() } else { None },
    }
}

/// Sends one finished segment: shared by the passes and the live sender.
struct Shipper {
    spec: JobSpec,
    target: Arc<dyn Target>,
    ledger: Arc<dyn Ledger>,
    sources: Arc<dyn Sources>,
    activity: Arc<Activity>,
    in_flight: InFlight,
}

impl Shipper {
    /// `Some(bytes)` when written, `None` when there was nothing to send
    /// (outside the events, already there, deleted meanwhile, being sent
    /// by the other sender).
    async fn send(
        &self,
        worker: &Worker,
        src: &CameraSource,
        day: &str,
        seg: &LocalSegment,
    ) -> Result<Option<u64>, TargetError> {
        if self.spec.config.only_events
            && !self
                .sources
                .events_overlap(&src.camera, seg.start_ms, seg.end_ms)
                .await
        {
            return Ok(None);
        }
        let enc = encoding_of(&self.spec, self.target.as_ref(), Kind::Video);
        let remote = with_origin(
            &self.spec.origin,
            &video_path(&src.camera, day, &seg.file, &enc),
        );
        let Some(_claim) = Claim::take(&self.in_flight, &remote) else {
            return Ok(None);
        };
        let local = src.root.join(&src.camera).join(day).join(&seg.file);
        match send_file(
            self.target.as_ref(),
            self.ledger.as_ref(),
            worker,
            &local,
            &remote,
            &enc,
            Some(seg.start_ms),
            &self.activity,
            Item::new("video", Some(&src.camera), format!("{day}/{}", seg.file)),
        )
        .await
        {
            Ok(SendOutcome::Sent(n)) => Ok(Some(n)),
            Ok(SendOutcome::AlreadyThere) => Ok(None),
            // Deleted meanwhile (retention).
            Err(e) if e.kind == TargetErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Sends the segments as they finish (instant mode), on its own task:
/// whatever a pass is doing (pictures, database, deletions, a check), the
/// recordings keep going.
struct Live {
    ship: Arc<Shipper>,
    worker: Worker,
    status: watch::Sender<JobStatus>,
    /// Set when a segment is left to the next full pass.
    missed: Arc<AtomicBool>,
    /// The queue overflowed (told once); cleared when it drains.
    overflow: Arc<AtomicBool>,
    /// The target failed: the segments are left to the pass of the retry
    /// until `retry_at`, then one is tried again.
    blocked: Arc<AtomicBool>,
    /// The next pass comes in a minute, not ten (queue full, target down).
    hurry: Arc<AtomicBool>,
    /// The first pass checked the target and wrote its manifest.
    ready: watch::Receiver<bool>,
    commands: mpsc::Sender<Command>,
    failures_in_row: u32,
    waiting: Waiting,
    /// While blocked: when a segment is tried again, and the next wait.
    retry_at: Option<Instant>,
    backoff: Duration,
}

impl Live {
    async fn run(
        mut self,
        mut segments: mpsc::Receiver<(String, PathBuf)>,
        cancel: CancellationToken,
    ) {
        loop {
            let (camera, path) = tokio::select! {
                () = cancel.cancelled() => return,
                s = segments.recv() => match s {
                    Some(s) => s,
                    None => return,
                },
            };
            tokio::select! {
                () = cancel.cancelled() => return,
                r = self.ready.wait_for(|r| *r) => if r.is_err() { return },
            }
            // Blocked: left to the pass of the retry, but tried again now
            // and then (a long pass must not hold the recordings for hours
            // after a short cut of the target).
            if self.blocked.load(Ordering::Relaxed)
                && self.retry_at.is_some_and(|at| Instant::now() < at)
            {
                self.missed.store(true, Ordering::Relaxed);
                self.waiting.live_left();
                continue;
            }
            let sent = tokio::select! {
                () = cancel.cancelled() => return,
                r = self.send(&camera, &path) => r,
            };
            match sent {
                Ok(()) => {
                    self.waiting.live_done();
                    self.failures_in_row = 0;
                    self.blocked.store(false, Ordering::Relaxed);
                    self.retry_at = None;
                    self.backoff = LIVE_RETRY;
                    if segments.len() < SEGMENT_QUEUE / 2 {
                        self.overflow.store(false, Ordering::Relaxed);
                    }
                }
                Err(e) => {
                    self.failures_in_row += 1;
                    let down = e.kind == TargetErrorKind::Unavailable
                        || self.failures_in_row >= MAX_FAILURES_IN_ROW;
                    tracing::warn!(job = %self.ship.spec.id, %camera, error = %e.message, "backup: segment not sent");
                    // Sent again by the next full pass (a file refused
                    // alone waits for it: no full pass every minute).
                    self.missed.store(true, Ordering::Relaxed);
                    self.waiting.live_left();
                    let message = e.message.clone();
                    self.status.send_modify(|s| s.last_error = Some(message));
                    if down {
                        // The pass of the retry takes this one and the next.
                        self.blocked.store(true, Ordering::Relaxed);
                        self.hurry.store(true, Ordering::Relaxed);
                        self.retry_at = Some(Instant::now() + self.backoff);
                        self.backoff = (self.backoff * 2).min(MAX_RETRY);
                        let _ = self.commands.try_send(Command::LiveFailed);
                    }
                }
            }
        }
    }

    /// A segment just finished; `Ok` also when it is not to be sent.
    async fn send(&self, camera: &str, path: &Path) -> Result<(), TargetError> {
        let c = &self.ship.spec.config;
        if !c.contents.videos
            || c.cameras
                .as_ref()
                .is_some_and(|l| !l.iter().any(|x| x == camera))
        {
            return Ok(());
        }
        if c.encrypt && self.ship.spec.key.is_none() {
            // The passes report it; never sent in clear.
            return Ok(());
        }
        let Some(src) = self
            .ship
            .sources
            .cameras()
            .await
            .into_iter()
            .find(|s| s.camera == camera)
        else {
            return Ok(());
        };
        if src.problem.is_some() || !path.starts_with(src.root.join(camera)) {
            tracing::debug!(job = %self.ship.spec.id, %camera, "backup: segment outside its source, left to the full pass");
            return Ok(());
        }
        let (Some(file), Some(day)) = (
            path.file_name().and_then(|f| f.to_str()).map(str::to_owned),
            path.parent()
                .and_then(Path::file_name)
                .and_then(|d| d.to_str())
                .map(str::to_owned),
        ) else {
            return Ok(());
        };
        let Some(start_ms) = segment_start_ms(&file) else {
            return Ok(());
        };
        let bytes = tokio::fs::metadata(path).await.map_or(0, |m| m.len());
        let seg = LocalSegment {
            file,
            start_ms,
            end_ms: now_ms(),
            bytes,
        };
        if let Some(n) = self.ship.send(&self.worker, &src, &day, &seg).await? {
            self.status.send_modify(|s| {
                s.sent_files += 1;
                s.sent_bytes += n;
                s.last_error = None;
            });
        }
        Ok(())
    }
}

/// Files read back by a check.
const VERIFY_FILES: u32 = 5;

/// What the last check found, kept next to the scratch files.
#[derive(Debug, Default, Serialize, Deserialize)]
struct VerifyRecord {
    at_ms: i64,
    problem: Option<String>,
}

/// A running job.
pub struct JobHandle {
    id: String,
    cancel: CancellationToken,
    /// The task of the passes, and the live sender.
    tasks: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
    segments: mpsc::Sender<(String, PathBuf)>,
    commands: mpsc::Sender<Command>,
    /// Scheduled mode: no live sending, the passes take everything.
    scheduled: bool,
    missed: Arc<AtomicBool>,
    /// The queue of the live sender overflowed (told once).
    overflow: Arc<AtomicBool>,
    /// The next pass comes in a minute (queue full).
    hurry: Arc<AtomicBool>,
    /// The job sends the recordings of `camera`.
    wants: Box<dyn Fn(&str) -> bool + Send + Sync>,
    waiting: Waiting,
    /// The next full pass compares the ledger with the disk (deletions of
    /// the retention may have been missed).
    reconcile: Arc<AtomicBool>,
    status: watch::Receiver<JobStatus>,
    /// Follows the retention of the server (deletions recorded at once).
    follows: bool,
    origin: String,
    ledger: Arc<dyn Ledger>,
    sources: Arc<dyn Sources>,
    activity: Arc<Activity>,
}

/// What a manifest holds.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Manifest {
    pub(crate) format: u32,
    pub(crate) origin: String,
    pub(crate) rustnvr: String,
    pub(crate) created_ms: i64,
    pub(crate) key: Option<WrappedKey>,
    /// The cameras of the sender, `{ "id", "name" }`: rewritten when the
    /// list changes.
    #[serde(default)]
    pub(crate) cameras: Vec<ManifestCamera>,
    /// The installation writing under this origin.
    #[serde(default)]
    pub(crate) installation: Option<String>,
    /// Keys the files written before were encrypted with (the key of an
    /// installation set up again), newest first.
    #[serde(default)]
    pub(crate) previous_keys: Vec<WrappedKey>,
    /// The passphrase encrypted with the master key (a blob, base64): the
    /// recovery code alone opens the configurations too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) passphrase: Option<String>,
}

/// One camera named in the manifest.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ManifestCamera {
    pub(crate) id: String,
    pub(crate) name: String,
}

/// Previous keys kept in a manifest at most.
const PREVIOUS_KEYS: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Database,
    /// The events of a day (JSON lines).
    Events,
    Video,
    Image,
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn stamp_now() -> String {
    jiff::ZonedDateTime::now()
        .strftime("%Y%m%d-%H%M%S")
        .to_string()
}

/// Time of a `YYYYMMDD-HHMMSS` stamp (local time) found after `prefix`.
pub(crate) fn stamp_ms(name: &str, prefix: &str) -> Option<i64> {
    let stamp = name.rsplit('/').next()?.strip_prefix(prefix)?.get(..15)?;
    let dt = jiff::civil::DateTime::strptime("%Y%m%d-%H%M%S", stamp).ok()?;
    Some(
        dt.to_zoned_datetime(jiff::tz::TimeZone::system())
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// A finished segment on the disk.
struct LocalSegment {
    file: String,
    start_ms: i64,
    end_ms: i64,
    bytes: u64,
}

/// Day folders of `<root>/<camera>` (names, dot folders left out). Blocking.
fn local_day_names(dir: &Path) -> Vec<String> {
    let Ok(days) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    days.flatten()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|d| d.file_name().to_str().map(str::to_owned))
        .filter(|d| !d.starts_with('.'))
        .collect()
}

/// Finished segments of a day folder: name and start, read from the names
/// only (no `stat`). Blocking.
fn day_segments(dir: &Path) -> Vec<(String, i64)> {
    let Ok(files) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    files
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().to_str()?.to_owned();
            let start = segment_start_ms(&name)?;
            Some((name, start))
        })
        .collect()
}

/// Whether `<root>/<camera>` holds a finished segment: stops at the first
/// name found, without `stat`. Blocking.
fn has_segments(dir: &Path) -> bool {
    let Ok(days) = std::fs::read_dir(dir) else {
        return false;
    };
    days.flatten()
        .filter(|d| !d.file_name().to_str().is_some_and(|n| n.starts_with('.')))
        .any(|d| {
            std::fs::read_dir(d.path()).is_ok_and(|mut files| {
                files.any(|f| {
                    f.ok()
                        .and_then(|f| f.file_name().to_str().and_then(segment_start_ms))
                        .is_some()
                })
            })
        })
}

/// The remote paths (without the suffix of an encoding) of the segments of
/// `destination` the retention deleted, for the cameras whose source it
/// is.
fn follow_bases(
    origin: &str,
    sources: &[CameraSource],
    destination: &str,
    paths: &[PathBuf],
) -> Vec<String> {
    let mut out = Vec::new();
    for p in paths {
        let Some(src) = sources
            .iter()
            .find(|s| s.destination == destination && p.starts_with(s.root.join(&s.camera)))
        else {
            continue;
        };
        let (Some(file), Some(day)) = (
            p.file_name().and_then(|f| f.to_str()),
            p.parent()
                .and_then(Path::file_name)
                .and_then(|d| d.to_str()),
        ) else {
            continue;
        };
        out.push(with_origin(
            origin,
            &format!("videos/{}/{day}/{file}", src.camera),
        ));
    }
    out
}

/// Files under `root` (dot folders, `.part` and `.tmp` left out), as
/// `(relative path, bytes, mtime)`. Blocking.
fn local_files(root: &Path) -> Vec<(String, u64, i64)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || name.ends_with(".part") || name.ends_with(".tmp") {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                stack.push(e.path());
            } else if meta.is_file()
                && let Ok(rel) = e.path().strip_prefix(root)
            {
                let parts: Option<Vec<&str>> = rel.iter().map(|p| p.to_str()).collect();
                if let Some(parts) = parts {
                    out.push((parts.join("/"), meta.len(), mtime_ms(&meta)));
                }
            }
        }
    }
    out
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

fn other(e: String) -> TargetError {
    TargetError::other(e)
}

struct Job {
    spec: JobSpec,
    target: Arc<dyn Target>,
    ledger: Arc<dyn Ledger>,
    sources: Arc<dyn Sources>,
    worker: Worker,
    status: watch::Sender<JobStatus>,
    missed: Arc<AtomicBool>,
    reconcile: Arc<AtomicBool>,
    manifest_ok: bool,
    confirmed: bool,
    /// Bytes sent during the current pass.
    pass_bytes: u64,
    /// Files of the current pass that could not be sent (skipped).
    file_failures: u64,
    /// The first reason of those.
    first_file_error: Option<String>,
    /// Files failing in a row, up to [`MAX_FAILURES_IN_ROW`].
    failures_in_row: u32,
    /// What it is doing, for the interface.
    activity: Arc<Activity>,
    /// Sends the segments (shared with the live sender).
    ship: Arc<Shipper>,
    /// Set once the manifest is written: the live sender may go.
    ready: watch::Sender<bool>,
    /// The live sender stopped on a failure of the target; cleared by a
    /// successful pass.
    live_blocked: Arc<AtomicBool>,
    /// Segments wait for a full pass that should come soon.
    hurry: Arc<AtomicBool>,
    waiting: Waiting,
}

impl JobHandle {
    /// Starts a job; it runs until `cancel`.
    pub fn spawn(
        spec: JobSpec,
        target: Arc<dyn Target>,
        ledger: Arc<dyn Ledger>,
        sources: Arc<dyn Sources>,
        cancel: CancellationToken,
    ) -> std::io::Result<Self> {
        let rate = Arc::new(RateLimit::new(
            spec.config.max_kbps.map(|k| u64::from(k) * 1_000),
        ));
        // Both share the rate: the highest rate holds for the whole job.
        let worker = Worker::spawn(&spec.id, rate.clone())?;
        let live_worker = Worker::spawn(&format!("{}-live", spec.id), rate)?;
        let (seg_tx, seg_rx) = mpsc::channel(SEGMENT_QUEUE);
        let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_QUEUE);
        let (status_tx, status_rx) = watch::channel(JobStatus::default());
        let waiting = Waiting::new(status_tx.clone());
        let (ready_tx, ready_rx) = watch::channel(false);
        let missed = Arc::new(AtomicBool::new(false));
        let overflow = Arc::new(AtomicBool::new(false));
        let live_blocked = Arc::new(AtomicBool::new(false));
        let hurry = Arc::new(AtomicBool::new(false));
        let wants = {
            let (videos, cameras) = (spec.config.contents.videos, spec.config.cameras.clone());
            Box::new(move |camera: &str| {
                videos
                    && cameras
                        .as_ref()
                        .is_none_or(|c| c.iter().any(|x| x == camera))
            })
        };
        let reconcile = Arc::new(AtomicBool::new(false));
        let follows =
            spec.config.retention == BackupRetention::Follow && spec.config.contents.videos;
        let origin = spec.origin.clone();
        let id = spec.id.clone();
        let scheduled = spec.config.mode == BackupMode::Scheduled;
        let (handle_ledger, handle_sources) = (ledger.clone(), sources.clone());
        let activity = Arc::new(Activity::default());
        let ship = Arc::new(Shipper {
            spec: spec.clone(),
            target: target.clone(),
            ledger: ledger.clone(),
            sources: sources.clone(),
            activity: activity.clone(),
            in_flight: InFlight::default(),
        });
        let live = Live {
            ship: ship.clone(),
            worker: live_worker,
            status: status_tx.clone(),
            missed: missed.clone(),
            overflow: overflow.clone(),
            blocked: live_blocked.clone(),
            hurry: hurry.clone(),
            ready: ready_rx,
            commands: cmd_tx.clone(),
            failures_in_row: 0,
            waiting: waiting.clone(),
            retry_at: None,
            backoff: LIVE_RETRY,
        };
        let job = Job {
            ship,
            ready: ready_tx,
            live_blocked,
            hurry: hurry.clone(),
            waiting: waiting.clone(),
            spec,
            target,
            ledger,
            sources,
            worker,
            status: status_tx,
            missed: missed.clone(),
            reconcile: reconcile.clone(),
            manifest_ok: false,
            confirmed: false,
            pass_bytes: 0,
            file_failures: 0,
            first_file_error: None,
            failures_in_row: 0,
            activity: activity.clone(),
        };
        let cancel = cancel.child_token();
        let mut tasks = vec![tokio::spawn(job.run(cmd_rx, cancel.clone()))];
        if !scheduled {
            tasks.push(tokio::spawn(live.run(seg_rx, cancel.clone())));
        }
        Ok(Self {
            id,
            cancel,
            tasks: std::sync::Mutex::new(tasks),
            segments: seg_tx,
            commands: cmd_tx,
            scheduled,
            missed,
            overflow,
            hurry,
            wants,
            waiting,
            reconcile,
            status: status_rx,
            follows,
            origin,
            ledger: handle_ledger,
            sources: handle_sources,
            activity,
        })
    }

    /// A segment of `camera` of `bytes` was finished at `path` (instant
    /// mode: sent at once). `false`: not queued (scheduled mode, or the
    /// queue is full: the next full pass takes it, and it is told once).
    pub fn offer_segment(&self, camera: &str, path: PathBuf, bytes: u64) -> bool {
        if self.scheduled || !(self.wants)(camera) {
            return false;
        }
        // Counted before it is queued: the live sender may take it at once.
        self.waiting.queued(bytes);
        let Err(e) = self.segments.try_send((camera.to_owned(), path)) else {
            return true;
        };
        // Not queued after all: the newest entry goes to the next pass.
        self.waiting.unqueued(bytes);
        self.missed.store(true, Ordering::Relaxed);
        self.hurry.store(true, Ordering::Relaxed);
        if let mpsc::error::TrySendError::Full((camera, path)) = e
            && !self.overflow.swap(true, Ordering::Relaxed)
        {
            tracing::warn!(job = %self.id, %camera, "backup: too many segments waiting, the next ones go with the next full pass");
            let name = path
                .parent()
                .and_then(Path::file_name)
                .zip(path.file_name())
                .map(|(d, f)| format!("{}/{}", d.to_string_lossy(), f.to_string_lossy()))
                .unwrap_or_default();
            self.activity.push(
                EntryKind::Failed,
                Some(Item::new("video", Some(&camera), name)),
                0,
                Duration::ZERO,
                Some(
                    "trop de vidéos en attente : celle-ci et les suivantes partent avec la prochaine passe complète"
                        .to_owned(),
                ),
            );
        }
        false
    }

    /// The retention of `destination` deleted `paths`: recorded at once in
    /// the ledger (never lost while a pass runs), made by the next pass.
    pub async fn retention_deleted(&self, destination: &str, paths: Vec<PathBuf>) {
        if !self.follows {
            return;
        }
        let sources = self.sources.cameras().await;
        let bases = follow_bases(&self.origin, &sources, destination, &paths);
        if bases.is_empty() {
            return;
        }
        if let Err(e) = self.ledger.add_deletes_any_suffix(&bases, now_ms()).await {
            tracing::warn!(error = %e, "backup: deletions not recorded");
        }
    }

    /// Events were missed: the next pass compares everything, and the
    /// ledger with the disk (a deletion of the retention may be among them).
    pub fn missed_events(&self) {
        self.reconcile.store(true, Ordering::Relaxed);
        self.missed.store(true, Ordering::Relaxed);
    }

    /// Stops the job and waits for its task to end.
    pub async fn stop(&self) {
        self.cancel.cancel();
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(|e| e.into_inner()));
        for task in tasks {
            let _ = task.await;
        }
    }

    /// A full pass now, even outside the window.
    pub fn run_now(&self) {
        let _ = self.commands.try_send(Command::RunNow);
    }

    /// Lets the next pass make the deletions blocked as too many, and
    /// starts it.
    pub fn confirm_deletes(&self) {
        let _ = self.commands.try_send(Command::Confirm);
    }

    /// Reads a few files of the backup back now.
    pub fn verify_now(&self) {
        let _ = self.commands.try_send(Command::Verify);
    }

    /// What the job is doing, file by file.
    pub fn activity(&self) -> Arc<Activity> {
        self.activity.clone()
    }

    /// The state of the job.
    pub fn status(&self) -> watch::Receiver<JobStatus> {
        self.status.clone()
    }
}

impl Job {
    fn config(&self) -> &BackupJob {
        &self.spec.config
    }

    fn scheduled(&self) -> bool {
        self.config().mode == BackupMode::Scheduled
    }

    fn origin_prefix(&self) -> String {
        if self.config().legacy {
            String::new()
        } else {
            format!("{}/", self.spec.origin)
        }
    }

    fn remote(&self, rel: &str) -> String {
        with_origin(&self.spec.origin, rel)
    }

    fn encoding(&self, kind: Kind) -> Encoding {
        encoding_of(&self.spec, self.target.as_ref(), kind)
    }

    fn update(&self, f: impl FnOnce(&mut JobStatus)) {
        self.status.send_modify(f);
    }

    fn wanted_camera(&self, camera: &str) -> bool {
        self.config()
            .cameras
            .as_ref()
            .is_none_or(|c| c.iter().any(|x| x == camera))
    }

    fn still_in_window(&self, forced: bool) -> bool {
        if forced || !self.scheduled() {
            return true;
        }
        self.config()
            .schedule
            .as_ref()
            .is_some_and(|s| in_window(s, &jiff::ZonedDateTime::now()))
    }

    async fn run(mut self, mut commands: mpsc::Receiver<Command>, cancel: CancellationToken) {
        let scheduled = self.scheduled();
        let mut next_full = (!scheduled).then(Instant::now);
        let mut next_light = Instant::now() + LIGHT_EVERY;
        let mut retry: Option<(Instant, Duration)> = None;
        // Scheduled: the window whose pass is done.
        let mut done_window: Option<jiff::Timestamp> = None;
        let record = self.verify_record().await;
        if let Some(r) = record {
            self.update(|s| {
                s.last_verify_ms = Some(r.at_ms);
                s.verify_problem = r.problem;
            });
        }
        loop {
            let (due, due_ms) = self.next_due(next_full, next_light, retry, done_window);
            self.update(|s| s.next_pass_ms = due_ms);
            let sleep = due.map_or(Duration::from_secs(3_600), |d| {
                d.saturating_duration_since(Instant::now())
            });
            let pass: Option<(bool, bool)> = tokio::select! {
                () = cancel.cancelled() => return,
                Some(cmd) = commands.recv() => match cmd {
                    Command::LiveFailed => {
                        // The pass of the retry takes the segments left.
                        retry.get_or_insert((Instant::now() + FIRST_RETRY, FIRST_RETRY));
                        None
                    }
                    Command::RunNow => Some((true, true)),
                    Command::Confirm => {
                        self.confirmed = true;
                        Some((false, true))
                    }
                    Command::Verify => {
                        tokio::select! {
                            () = self.verify() => {}
                            () = cancel.cancelled() => return,
                        }
                        None
                    }
                },
                () = tokio::time::sleep(sleep) => {
                    let now = Instant::now();
                    // Always taken: this pass is full either way.
                    let missed = self.missed.swap(false, Ordering::Relaxed);
                    let full = retry.is_some_and(|(at, _)| at <= now)
                        || next_full.is_some_and(|at| at <= now)
                        || scheduled
                        || missed;
                    Some((full, false))
                }
            };
            let Some((full, forced)) = pass else {
                continue;
            };
            let window = if scheduled && !forced {
                self.config()
                    .schedule
                    .as_ref()
                    .and_then(|s| window_start(s, &jiff::ZonedDateTime::now()))
            } else {
                None
            };
            if scheduled && !forced && window.is_none() {
                continue;
            }
            // A job stopped (settings changed, removed) stops at once, even
            // in the middle of a pass.
            let result = tokio::select! {
                r = self.pass(full, forced) => r,
                () = cancel.cancelled() => return,
            };
            match result {
                Ok(complete) => {
                    retry = None;
                    self.live_blocked.store(false, Ordering::Relaxed);
                    // Segments left to a full pass (queue full, target
                    // down meanwhile): taken soon, not in ten minutes.
                    next_light = if self.hurry.swap(false, Ordering::Relaxed) {
                        Instant::now() + FIRST_RETRY
                    } else {
                        Instant::now() + LIGHT_EVERY
                    };
                    if full && !scheduled {
                        next_full = Some(Instant::now() + FULL_EVERY);
                    }
                    if complete && let Some(w) = window {
                        done_window = Some(w.timestamp());
                    }
                    if self.verify_due().await {
                        tokio::select! {
                            () = self.verify() => {}
                            () = cancel.cancelled() => return,
                        }
                    }
                }
                Err(_) => {
                    let wait = retry.map_or(FIRST_RETRY, |(_, w)| (w * 2).min(MAX_RETRY));
                    retry = Some((Instant::now() + wait, wait));
                }
            }
        }
    }

    /// When the next pass is due (and as milliseconds since the epoch).
    fn next_due(
        &self,
        next_full: Option<Instant>,
        next_light: Instant,
        retry: Option<(Instant, Duration)>,
        done_window: Option<jiff::Timestamp>,
    ) -> (Option<Instant>, Option<i64>) {
        let to_ms = |i: Instant| {
            let ahead = i.saturating_duration_since(Instant::now());
            now_ms() + i64::try_from(ahead.as_millis()).unwrap_or(i64::MAX / 2)
        };
        if self.scheduled() {
            let Some(s) = self.config().schedule.as_ref() else {
                return (None, None);
            };
            let now = jiff::ZonedDateTime::now();
            if let Some((at, _)) = retry
                && in_window(s, &now)
            {
                return (Some(at), Some(to_ms(at)));
            }
            if let Some(start) = window_start(s, &now)
                && done_window != Some(start.timestamp())
            {
                return (Some(Instant::now()), Some(now_ms()));
            }
            let next = next_window_start(s, &now);
            let ms = next.as_ref().map(|z| z.timestamp().as_millisecond());
            let at = ms.map(|m| {
                Instant::now()
                    + Duration::from_millis(u64::try_from((m - now_ms()).max(0)).unwrap_or(0))
            });
            return (at, ms);
        }
        let mut at = next_light;
        if let Some(f) = next_full {
            at = at.min(f);
        }
        if let Some((r, _)) = retry {
            at = at.min(r);
        }
        (Some(at), Some(to_ms(at)))
    }

    fn fail(&self, e: &TargetError) {
        let message = e.message.clone();
        self.update(|s| s.last_error = Some(message));
    }

    /// One pass: `full` compares every recording. Returns whether it went
    /// to its end (a scheduled pass stops with its window).
    async fn pass(&mut self, full: bool, forced: bool) -> Result<bool, TargetError> {
        self.update(|s| s.running = true);
        self.activity
            .push(EntryKind::PassStart, None, 0, Duration::ZERO, None);
        self.pass_bytes = 0;
        self.file_failures = 0;
        self.first_file_error = None;
        self.failures_in_row = 0;
        let started = Instant::now();
        let result = self.pass_steps(full, forced).await;
        let totals = self
            .ledger
            .totals(&self.origin_prefix())
            .await
            .unwrap_or_default();
        let free = self.target.free_bytes().await;
        let unbackable = self.sources.unbackable().await;
        let secs = started.elapsed().as_secs_f64().max(0.001);
        let rate = (self.pass_bytes as f64 / secs) as u64;
        let at = now_ms();
        // Files skipped: the pass went on, but it is not a success (the
        // alert comes when none succeeds for long).
        let outcome = match &result {
            Ok(_) if self.file_failures > 0 => Some(format!(
                "{} fichier(s) non envoyé(s), repris à la prochaine passe : {}",
                self.file_failures,
                self.first_file_error.as_deref().unwrap_or("")
            )),
            Ok(_) => None,
            Err(e) => Some(e.message.clone()),
        };
        if let Some(e) = &outcome {
            tracing::warn!(job = %self.spec.id, error = %e, "backup pass failed");
        }
        self.activity.push(
            EntryKind::PassEnd,
            None,
            self.pass_bytes,
            started.elapsed(),
            outcome.clone(),
        );
        self.update(|s| {
            s.running = false;
            s.passes += 1;
            s.last_pass_ms = Some(at);
            if outcome.is_none() {
                s.last_success_ms = Some(at);
            }
            s.last_error = outcome;
            s.sent_files = totals.0;
            s.sent_bytes = totals.1;
            s.free_bytes = free;
            s.unbackable = unbackable;
            if self.pass_bytes > 0 {
                s.rate_bps = rate;
            }
        });
        result
    }

    async fn pass_steps(&mut self, full: bool, forced: bool) -> Result<bool, TargetError> {
        let c = self.config().clone();
        if c.encrypt && self.spec.key.is_none() {
            return Err(TargetError::other(
                "pas de clé de chiffrement : enregistrez la phrase secrète",
            ));
        }
        self.manifest().await?;
        let follows = c.retention == BackupRetention::Follow && c.contents.videos;
        if full
            && !c.legacy
            && (c.contents.videos || c.contents.images || c.contents.database)
            && self.rebuild_ledger().await?
            && follows
        {
            // Files sent before whose recording is gone: deleted too.
            self.reconcile.store(true, Ordering::Relaxed);
        }
        if full {
            // The live sender may go: the target is this installation's,
            // and an empty ledger was rebuilt from it (a segment recorded
            // before would skip that, and everything would go again).
            self.ready.send_replace(true);
        }
        if c.contents.config {
            self.config_step().await?;
        }
        if c.contents.database {
            self.database_step().await?;
        }
        if c.contents.videos && self.still_in_window(forced) {
            self.events_step(full, forced).await?;
        }
        let mut complete = true;
        if full && c.contents.videos {
            complete = self.videos_step(forced).await?;
        }
        if c.contents.images && self.still_in_window(forced) {
            self.images_step().await?;
        }
        if full
            && follows
            && self.reconcile.swap(false, Ordering::Relaxed)
            && let Err(e) = self.queue_missing_follow_deletes().await
        {
            self.reconcile.store(true, Ordering::Relaxed);
            return Err(e);
        }
        self.deletions().await?;
        Ok(complete)
    }

    /// A file could not be sent: skipped and counted, the pass goes on;
    /// `Err` when the target itself is unavailable or too many files failed
    /// in a row (the pass stops).
    fn file_failed(&mut self, file: &str, e: TargetError) -> Result<(), TargetError> {
        if e.kind == TargetErrorKind::Unavailable {
            return Err(e);
        }
        self.file_failures += 1;
        self.failures_in_row += 1;
        tracing::warn!(job = %self.spec.id, file = %file, error = %e.message, "backup: file skipped");
        if self.first_file_error.is_none() {
            self.first_file_error = Some(e.message.clone());
        }
        if self.failures_in_row >= MAX_FAILURES_IN_ROW {
            return Err(e);
        }
        Ok(())
    }

    /// A file was sent: the failures in a row start again.
    fn file_sent(&mut self) {
        self.failures_in_row = 0;
    }

    /// An empty ledger (a new job, a database restored, another target)
    /// rebuilt from what the target holds under the origin: those files are
    /// not sent again, and come under the retention. Whether it did.
    async fn rebuild_ledger(&self) -> Result<bool, TargetError> {
        let prefix = self.origin_prefix();
        let (files, _) = self.ledger.totals(&prefix).await.map_err(other)?;
        if files > 0 {
            return Ok(false);
        }
        let listed = self.target.list(&prefix).await?;
        if listed.is_empty() {
            return Ok(false);
        }
        let roots: HashMap<String, PathBuf> = self.sources.image_roots().into_iter().collect();
        let now = now_ms();
        // (remote path, remote bytes, start, local picture)
        let mut found: Vec<(String, u64, Option<i64>, Option<PathBuf>)> = Vec::new();
        for e in listed {
            let Some(rel) = without_origin(&self.spec.origin, &e.path) else {
                continue;
            };
            if rel == MANIFEST || rel.starts_with("config/") {
                continue;
            }
            if let Some((.., start)) = parse_video_path(rel) {
                found.push((e.path, e.bytes, Some(start), None));
            } else if let Some((kind, pic)) =
                rel.strip_prefix("images/").and_then(|r| r.split_once('/'))
            {
                // The ledger keeps the size of the local picture: the
                // pictures step compares it.
                let local = roots.get(kind).map(|r| r.join(strip_suffix(pic)));
                found.push((e.path, e.bytes, Some(now), local));
            } else {
                found.push((e.path, e.bytes, Some(now), None));
            }
        }
        if found.is_empty() {
            return Ok(false);
        }
        let found = blocking(move || {
            found
                .into_iter()
                .map(|(path, bytes, start, local)| {
                    match local.and_then(|l| std::fs::metadata(l).ok()) {
                        Some(m) if m.is_file() => (path, m.len(), Some(mtime_ms(&m))),
                        _ => (path, bytes, start),
                    }
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let n = found.len();
        for (path, bytes, start) in found {
            self.ledger
                .mark_sent(&path, bytes, start, now)
                .await
                .map_err(other)?;
        }
        tracing::info!(job = %self.spec.id, files = n, "backup: ledger rebuilt from the target");
        Ok(true)
    }

    /// Recordings in the ledger whose segment is no longer on the disk (a
    /// deletion of the retention missed, files found on the target):
    /// queued as deletions, judged by the guards like any other.
    async fn queue_missing_follow_deletes(&self) -> Result<(), TargetError> {
        let sources: Vec<CameraSource> = self
            .sources
            .cameras()
            .await
            .into_iter()
            .filter(|s| self.wanted_camera(&s.camera) && s.problem.is_none())
            .collect();
        let mut queued = 0usize;
        for src in sources {
            let prefix = self.remote(&format!("videos/{}/", src.camera));
            let sent = self.ledger.sent_under(&prefix).await.map_err(other)?;
            if sent.is_empty() {
                continue;
            }
            let dir = src.root.join(&src.camera);
            let paths: Vec<String> = sent.into_keys().collect();
            let missing = blocking(move || {
                // A source without any segment is not trusted (share not
                // mounted, disk replaced): nothing judged missing.
                if !has_segments(&dir) {
                    return Vec::new();
                }
                let mut days: HashMap<String, HashSet<String>> = HashMap::new();
                paths
                    .into_iter()
                    .filter(|p| {
                        let Some((_, day, file, _)) = parse_video_path(p) else {
                            return false;
                        };
                        let names = days.entry(day.clone()).or_insert_with(|| {
                            day_segments(&dir.join(&day))
                                .into_iter()
                                .map(|(n, _)| n)
                                .collect()
                        });
                        !names.contains(&file)
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            if missing.is_empty() {
                continue;
            }
            queued += missing.len();
            self.ledger
                .add_deletes(&missing, now_ms())
                .await
                .map_err(other)?;
        }
        if queued > 0 {
            tracing::info!(job = %self.spec.id, files = queued, "backup: recordings gone from the disk, deletions queued");
        }
        Ok(())
    }

    /// The events of each camera, one file per day: today and yesterday
    /// at each pass (they still change), the older days of the recordings
    /// at a full pass when the ledger does not have them. A receiving
    /// RustNVR shows them with the received recordings.
    async fn events_step(&mut self, full: bool, forced: bool) -> Result<(), TargetError> {
        let sources: Vec<CameraSource> = self
            .sources
            .cameras()
            .await
            .into_iter()
            .filter(|s| self.wanted_camera(&s.camera) && s.problem.is_none())
            .collect();
        let enc = self.encoding(Kind::Events);
        let now = now_ms();
        let recent: Vec<String> = [now - DAY_MS, now]
            .iter()
            .filter_map(|ms| jiff::Timestamp::from_millisecond(*ms).ok())
            .map(|t| t.strftime("%Y-%m-%d").to_string())
            .collect();
        let scratch = self.sources.scratch_dir();
        for src in &sources {
            let mut days = recent.clone();
            let prefix = self.remote(&format!("events/{}/", src.camera));
            if full {
                let sent = self.ledger.sent_under(&prefix).await.map_err(other)?;
                let dir = src.root.join(&src.camera);
                let mut older = blocking(move || local_day_names(&dir))
                    .await
                    .unwrap_or_default();
                older.sort();
                for d in older {
                    let path = self.remote(&events_path(&src.camera, &d, &enc));
                    if !days.contains(&d) && !self.beyond_days_name(&d) && !sent.contains_key(&path)
                    {
                        days.push(d);
                    }
                }
            }
            for day in days {
                if !self.still_in_window(forced) {
                    return Ok(());
                }
                let Some(data) = self.sources.events_of_day(&src.camera, &day).await else {
                    continue;
                };
                let local = scratch.join(format!(
                    ".{}-events-{}-{day}.jsonl",
                    self.spec.id, src.camera
                ));
                let write = local.clone();
                let written = blocking(move || {
                    std::fs::create_dir_all(write.parent().unwrap_or(&write))?;
                    std::fs::write(&write, data)
                })
                .await;
                if !matches!(written, Some(Ok(()))) {
                    continue;
                }
                let remote = self.remote(&events_path(&src.camera, &day, &enc));
                let sent = send_file(
                    self.target.as_ref(),
                    self.ledger.as_ref(),
                    &self.worker,
                    &local,
                    &remote,
                    &enc,
                    Some(now),
                    &self.activity,
                    Item::new("events", Some(&src.camera), day.clone()),
                )
                .await;
                blocking(move || std::fs::remove_file(local)).await;
                match sent {
                    Ok(SendOutcome::Sent(n)) => {
                        self.pass_bytes += n;
                        self.file_sent();
                    }
                    Ok(SendOutcome::AlreadyThere) => {}
                    Err(e) if e.kind == TargetErrorKind::NotFound => {}
                    Err(e) => self.file_failed(&remote, e)?,
                }
            }
        }
        Ok(())
    }

    /// Whether a day folder (`YYYY-MM-DD`) is older than a job keeping N
    /// days keeps.
    fn beyond_days_name(&self, day: &str) -> bool {
        let Ok(d) = jiff::civil::Date::strptime("%Y-%m-%d", day) else {
            return true;
        };
        let Ok(z) = d.at(0, 0, 0, 0).to_zoned_datetime(jiff::tz::TimeZone::UTC) else {
            return true;
        };
        self.beyond_days(z.timestamp().as_millisecond() + DAY_MS)
    }

    /// Writes the manifest when missing, or when the key or the passphrase
    /// changed (the previous keys kept); refuses an origin another
    /// installation writes under.
    async fn manifest(&mut self) -> Result<(), TargetError> {
        if self.manifest_ok || self.config().legacy {
            return Ok(());
        }
        let path = self.remote(MANIFEST);
        // Only a manifest really absent is written anew: one cut short or
        // unreadable fails the pass, never overwritten (that would drop
        // its previous keys and skip the other-installation check).
        let current: Option<Manifest> = match self.target.get(&path).await {
            Ok(body) => {
                let bytes = read_body(body).await.map_err(|e| {
                    TargetError::other(format!("manifeste de la sauvegarde illisible : {e}"))
                })?;
                Some(serde_json::from_slice(&bytes).map_err(|e| {
                    TargetError::other(format!("manifeste de la sauvegarde illisible : {e}"))
                })?)
            }
            Err(e) if e.kind == TargetErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if let Some(theirs) = current.as_ref().and_then(|m| m.installation.as_deref())
            && theirs != self.spec.installation
        {
            return Err(TargetError::other(format!(
                "une autre installation de RustNVR écrit déjà sous le nom « {} » à cet endroit : \
                 donnez un autre nom à cette installation (Paramètres → Sauvegarde)",
                self.spec.origin
            )));
        }
        let ours = self.spec.key.as_ref().map(MasterKey::to_text);
        let pass = self.spec.passphrase.clone();
        // What the manifest's key is, opened with our passphrase.
        let opened = match (&current, &pass) {
            (Some(m), Some(p)) => {
                let (k, p) = (m.key.clone(), p.clone());
                blocking(move || k.and_then(|k| k.unwrap(&p).ok()).map(|k| k.to_text()))
                    .await
                    .flatten()
            }
            _ => None,
        };
        let up_to_date = match &current {
            None => false,
            Some(m) => {
                // The passphrase it holds is ours (written by older versions
                // without it).
                let same_passphrase = match (&self.spec.key, &pass) {
                    (Some(k), Some(p)) => {
                        m.passphrase
                            .as_deref()
                            .and_then(|b| crate::restore::open_passphrase(k, b))
                            .as_deref()
                            == Some(p.as_str())
                    }
                    _ => true,
                };
                m.installation.is_some()
                    && same_passphrase
                    && match &ours {
                        Some(k) => opened.as_ref() == Some(k),
                        None => true,
                    }
            }
        };
        if !up_to_date {
            let key = match (&self.spec.key, &pass) {
                (Some(k), Some(p)) => {
                    let (k, p) = (k.clone(), p.clone());
                    blocking(move || k.wrap(&p).ok()).await.flatten()
                }
                _ => None,
            };
            let mut previous = Vec::new();
            if let Some(m) = &current {
                // Its key, unless it is ours under the same passphrase.
                if let Some(k) = &m.key
                    && !(ours.is_some() && opened == ours)
                {
                    previous.push(k.clone());
                }
                previous.extend(m.previous_keys.iter().cloned());
            }
            previous.dedup_by(|a, b| a.data == b.data);
            previous.truncate(PREVIOUS_KEYS);
            let manifest = Manifest {
                format: 1,
                origin: self.spec.origin.clone(),
                rustnvr: rustnvr_core::release_version().to_owned(),
                created_ms: current.as_ref().map_or_else(now_ms, |m| m.created_ms),
                key,
                cameras: self
                    .sources
                    .camera_names()
                    .await
                    .into_iter()
                    .map(|(id, name)| ManifestCamera { id, name })
                    .collect(),
                installation: Some(self.spec.installation.clone()),
                previous_keys: previous,
                passphrase: match (&self.spec.key, &pass) {
                    (Some(k), Some(p)) => crate::restore::seal_passphrase(k, p),
                    _ => None,
                },
            };
            let data = serde_json::to_vec_pretty(&manifest).map_err(|e| other(e.to_string()))?;
            self.target.put(&path, body_from_bytes(data.into())).await?;
        }
        self.manifest_ok = true;
        Ok(())
    }

    fn verify_file(&self) -> PathBuf {
        self.sources
            .scratch_dir()
            .join(format!(".{}.last-verify", self.spec.id))
    }

    async fn verify_record(&self) -> Option<VerifyRecord> {
        let file = self.verify_file();
        blocking(move || std::fs::read(file).ok())
            .await
            .flatten()
            .and_then(|b| serde_json::from_slice(&b).ok())
    }

    /// A check is due (every `verify_every_days`).
    async fn verify_due(&self) -> bool {
        let days = i64::from(self.config().verify_every_days.max(1));
        self.verify_record()
            .await
            .is_none_or(|r| now_ms() >= r.at_ms + days * DAY_MS - HOUR_MS)
    }

    /// Reads a few files back (decoded whole: the tags of the encryption
    /// prove them intact) and opens the newest configuration; the result
    /// goes in the status, and is kept.
    async fn verify(&mut self) {
        let result = self.verify_files().await;
        if let Err(e) = &result
            && e.kind == TargetErrorKind::Unavailable
        {
            // Not a problem of the backup: checked when it is back.
            self.fail(e);
            return;
        }
        let record = VerifyRecord {
            at_ms: now_ms(),
            problem: result.err().map(|e| e.message),
        };
        match &record.problem {
            Some(p) => tracing::warn!(job = %self.spec.id, problem = %p, "backup check failed"),
            None => tracing::info!(job = %self.spec.id, "backup checked"),
        }
        let file = self.verify_file();
        if let Ok(data) = serde_json::to_vec(&record) {
            blocking(move || {
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(file, data);
            })
            .await;
        }
        // Shown once kept: a job stopped right after it is seen still has
        // it at the next start.
        self.update(|s| {
            s.last_verify_ms = Some(record.at_ms);
            s.verify_problem = record.problem;
        });
    }

    async fn verify_files(&mut self) -> Result<(), TargetError> {
        let mut keys: Vec<MasterKey> = self.spec.key.iter().cloned().collect();
        let passphrase = self.spec.passphrase.clone();
        if !self.config().legacy
            && let Some(p) = &passphrase
            && let Some(m) =
                crate::restore::read_manifest(self.target.as_ref(), &self.spec.origin).await?
        {
            keys.extend(crate::restore::previous_keys(&m, p).await);
        }
        let sample = self
            .ledger
            .sample(&self.origin_prefix(), VERIFY_FILES)
            .await
            .map_err(other)?;
        for (path, bytes) in sample {
            let read = crate::restore::read_into(self.target.as_ref(), &path, &keys, || {
                Ok(crate::restore::Probe::default())
            })
            .await;
            let (n, probe) = match read {
                Ok(r) => r,
                Err(e) if e.kind == TargetErrorKind::Unavailable => return Err(e),
                Err(e) if e.kind == TargetErrorKind::NotFound => {
                    return Err(other(format!("« {path} » manque sur la sauvegarde")));
                }
                Err(e) => return Err(other(format!("« {path} » : {}", e.message))),
            };
            if parse_video_path(&path).is_some() {
                if probe.head.get(4..8) != Some(b"ftyp".as_slice()) {
                    return Err(other(format!("« {path} » : ce n'est pas une vidéo MP4")));
                }
                if n != bytes {
                    return Err(other(format!("« {path} » : {n} octets au lieu de {bytes}")));
                }
            }
        }
        if self.config().contents.config
            && let Some(p) = passphrase
        {
            let prefix = if self.config().legacy {
                LEGACY_PREFIX.to_owned()
            } else {
                self.remote("config/")
            };
            let newest = self
                .target
                .list(&prefix)
                .await?
                .into_iter()
                .map(|e| e.path)
                .filter(|p| p.ends_with(".rnvrbak"))
                .max();
            if let Some(path) = newest {
                let data = read_body(self.target.get(&path).await?)
                    .await
                    .map_err(|e| other(format!("dernière configuration : {e}")))?;
                self.sources
                    .open_config(data, p)
                    .await
                    .map_err(|e| other(format!("dernière configuration : {e}")))?;
            }
        }
        Ok(())
    }

    fn digest_file(&self) -> PathBuf {
        self.sources
            .scratch_dir()
            .join(format!(".{}.config-digest", self.spec.id))
    }

    /// The configuration, when it changed (or every `config_every_days`),
    /// then the oldest beyond `keep_configs` deleted.
    async fn config_step(&mut self) -> Result<(), TargetError> {
        let c = self.config().clone();
        let (prefix, name_prefix) = if c.legacy {
            (LEGACY_PREFIX.to_owned(), "rustnvr-config-")
        } else {
            (self.remote("config/"), "rustnvr-config-")
        };
        let mut existing: Vec<String> = self
            .target
            .list(&prefix)
            .await?
            .into_iter()
            .map(|e| e.path)
            .filter(|p| p.ends_with(".rnvrbak"))
            .collect();
        existing.sort();
        let newest_ms = existing.last().and_then(|p| stamp_ms(p, name_prefix));
        let digest = self.sources.config_digest().await.map_err(other)?;
        let digest_file = self.digest_file();
        let due = match c.config_every_days {
            None => {
                let file = digest_file.clone();
                let last = blocking(move || std::fs::read(file).ok()).await.flatten();
                existing.is_empty() || last.as_deref() != Some(digest.as_slice())
            }
            Some(days) => {
                newest_ms.is_none_or(|t| now_ms() >= t + i64::from(days) * DAY_MS - HOUR_MS)
            }
        };
        if due {
            let data = self.sources.config_backup().await.map_err(other)?;
            let stamp = stamp_now();
            let path = if c.legacy {
                format!("{LEGACY_PREFIX}{stamp}.rnvrbak")
            } else {
                self.remote(&config_path(&stamp))
            };
            self.pass_bytes += data.len() as u64;
            let size = data.len() as u64;
            let started = Instant::now();
            let progress = self
                .activity
                .begin(Item::new("config", None, stamp.clone()), size);
            let put = self
                .target
                .put(&path, progress.count(body_from_bytes(data.into())))
                .await;
            drop(progress);
            let item = Some(Item::new("config", None, stamp.clone()));
            match put {
                Ok(_) => self
                    .activity
                    .push(EntryKind::Sent, item, size, started.elapsed(), None),
                Err(e) => {
                    self.activity.push(
                        EntryKind::Failed,
                        item,
                        0,
                        started.elapsed(),
                        Some(e.message.clone()),
                    );
                    return Err(e);
                }
            }
            let file = digest_file;
            blocking(move || {
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(file, digest);
            })
            .await;
            if !existing.contains(&path) {
                existing.push(path);
            }
            existing.sort();
        }
        let extra = existing
            .len()
            .saturating_sub(c.keep_configs.max(1) as usize);
        for old in existing.into_iter().take(extra) {
            self.target.delete(&old).await?;
        }
        Ok(())
    }

    /// A copy of the database every `database_every_hours`, the oldest
    /// beyond `keep_databases` deleted.
    async fn database_step(&mut self) -> Result<(), TargetError> {
        let c = self.config().clone();
        let prefix = self.remote("db/");
        let mut existing: Vec<String> = self
            .target
            .list(&prefix)
            .await?
            .into_iter()
            .map(|e| e.path)
            .collect();
        existing.sort();
        let newest = existing.last().and_then(|p| stamp_ms(p, "rustnvr-db-"));
        let due = newest.is_none_or(|t| {
            now_ms() >= t + i64::from(c.database_every_hours) * HOUR_MS - 5 * 60_000
        });
        if due {
            let stamp = stamp_now();
            let scratch = self.sources.scratch_dir();
            let local = scratch.join(format!("{}-{stamp}.sqlite", self.spec.id));
            let prepare = local.clone();
            blocking(move || {
                let _ = std::fs::create_dir_all(&scratch);
                let _ = std::fs::remove_file(&prepare);
            })
            .await;
            let enc = self.encoding(Kind::Database);
            let path = self.remote(&database_path(&stamp, &enc));
            // A copy that fails (here or on the target) is skipped: the
            // recordings still go.
            let sent = match self.sources.database_snapshot(local.clone()).await {
                Ok(()) => {
                    send_file(
                        self.target.as_ref(),
                        self.ledger.as_ref(),
                        &self.worker,
                        &local,
                        &path,
                        &enc,
                        Some(now_ms()),
                        &self.activity,
                        Item::new("database", None, stamp.clone()),
                    )
                    .await
                }
                Err(e) => Err(other(e)),
            };
            let cleanup = local.clone();
            blocking(move || std::fs::remove_file(cleanup)).await;
            match sent {
                Ok(outcome) => {
                    if let SendOutcome::Sent(n) = outcome {
                        self.pass_bytes += n;
                        self.file_sent();
                    }
                    existing.push(path);
                    existing.sort();
                }
                Err(e) => self.file_failed(&path, e)?,
            }
        }
        let extra = existing
            .len()
            .saturating_sub(c.keep_databases.max(1) as usize);
        for old in existing.into_iter().take(extra) {
            self.target.delete(&old).await?;
            self.ledger.deleted(&old).await.map_err(other)?;
        }
        Ok(())
    }

    /// Whether a local segment is too old for a job keeping N days.
    fn beyond_days(&self, start_ms: i64) -> bool {
        match self.config().retention {
            BackupRetention::Days { days } => start_ms < now_ms() - i64::from(days) * DAY_MS,
            _ => false,
        }
    }

    /// `Ok(false)`: not sent, skipped (the pass goes on).
    async fn send_segment(
        &mut self,
        src: &CameraSource,
        day: &str,
        seg: &LocalSegment,
    ) -> Result<bool, TargetError> {
        match self.ship.send(&self.worker, src, day, seg).await {
            Ok(Some(n)) => {
                self.pass_bytes += n;
                self.file_sent();
                self.update(|s| {
                    s.sent_files += 1;
                    s.sent_bytes += n;
                });
                Ok(true)
            }
            Ok(None) => Ok(true),
            // Too big for the target, unreadable here…: skipped, the
            // others still go.
            Err(e) => self
                .file_failed(&format!("{}/{day}/{}", src.camera, seg.file), e)
                .map(|()| false),
        }
    }

    /// The segments of `day` of `src` not sent yet (the ledger compared by
    /// name: segments never change once finished); `stat` only for those.
    async fn missing_of_day(
        &self,
        src: &CameraSource,
        day: &str,
        enc: &Encoding,
    ) -> Result<Vec<LocalSegment>, TargetError> {
        let dir = src.root.join(&src.camera).join(day);
        let names = blocking({
            let dir = dir.clone();
            move || day_segments(&dir)
        })
        .await
        .unwrap_or_default();
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let prefix = self.remote(&format!("videos/{}/{day}/", src.camera));
        let sent = self.ledger.sent_under(&prefix).await.map_err(other)?;
        let todo: Vec<(String, i64)> = names
            .into_iter()
            .filter(|(_, start)| !self.beyond_days(*start))
            .filter(|(name, _)| {
                !sent.contains_key(&self.remote(&video_path(&src.camera, day, name, enc)))
            })
            .collect();
        if todo.is_empty() {
            return Ok(Vec::new());
        }
        Ok(blocking(move || {
            todo.into_iter()
                .filter_map(|(file, start_ms)| {
                    let meta = std::fs::metadata(dir.join(&file)).ok()?;
                    meta.is_file().then(|| LocalSegment {
                        end_ms: mtime_ms(&meta).max(start_ms),
                        bytes: meta.len(),
                        file,
                        start_ms,
                    })
                })
                .collect()
        })
        .await
        .unwrap_or_default())
    }

    /// Forgets in the ledger the files under `rel` the target no longer
    /// has (a backup disk replaced, objects removed): they are sent again.
    async fn reconcile(&self, rel: &str) -> Result<(), TargetError> {
        let prefix = self.remote(rel);
        let listed: HashSet<String> = self
            .target
            .list(&prefix)
            .await?
            .into_iter()
            .map(|e| e.path)
            .collect();
        let sent = self.ledger.sent_under(&prefix).await.map_err(other)?;
        let lost: Vec<&String> = sent.keys().filter(|p| !listed.contains(*p)).collect();
        if !lost.is_empty() {
            tracing::warn!(job = %self.spec.id, files = lost.len(), "backup: files missing on the target, sent again");
        }
        for p in lost {
            self.ledger.deleted(p).await.map_err(other)?;
        }
        Ok(())
    }

    /// Every recording compared with the ledger, day by day from the
    /// newest, every camera together (the live sender sends the new ones meanwhile).
    async fn videos_step(&mut self, forced: bool) -> Result<bool, TargetError> {
        let sources: Vec<CameraSource> = self
            .sources
            .cameras()
            .await
            .into_iter()
            .filter(|s| self.wanted_camera(&s.camera) && s.problem.is_none())
            .collect();
        let enc = self.encoding(Kind::Video);
        for src in &sources {
            self.reconcile(&format!("videos/{}/", src.camera)).await?;
        }
        // What was left to this pass is on the disk: listed below.
        self.waiting.catchup_begin();
        let mut days: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
        for (i, src) in sources.iter().enumerate() {
            let dir = src.root.join(&src.camera);
            for d in blocking(move || local_day_names(&dir))
                .await
                .unwrap_or_default()
            {
                days.entry(d).or_default().push(i);
            }
        }
        // What is missing, for the status.
        let (mut files, mut bytes, mut oldest) = (0u64, 0u64, None::<i64>);
        for (day, cams) in &days {
            for &i in cams {
                for s in self.missing_of_day(&sources[i], day, &enc).await? {
                    files += 1;
                    bytes += s.bytes;
                    oldest = Some(oldest.map_or(s.start_ms, |o: i64| o.min(s.start_ms)));
                }
            }
        }
        self.waiting.catchup_found(files, bytes);
        self.update(|s| s.oldest_pending_ms = oldest);
        for (day, cams) in days.iter().rev() {
            let mut todo: Vec<(usize, LocalSegment)> = Vec::new();
            for &i in cams {
                todo.extend(
                    self.missing_of_day(&sources[i], day, &enc)
                        .await?
                        .into_iter()
                        .map(|s| (i, s)),
                );
            }
            todo.sort_by_key(|t| std::cmp::Reverse(t.1.start_ms));
            for (i, seg) in todo {
                if !self.still_in_window(forced) {
                    return Ok(false);
                }
                if self.send_segment(&sources[i], day, &seg).await? {
                    self.waiting.catchup_one(seg.bytes);
                } else {
                    // Still not on the target: late until a pass sends it.
                    self.waiting.catchup_failed(seg.bytes, seg.end_ms);
                }
            }
        }
        self.waiting.catchup_done();
        self.update(|s| s.oldest_pending_ms = None);
        Ok(true)
    }

    /// Days the pictures of `kind` are kept on the backup.
    fn image_days(&self, kind: &str) -> Option<u32> {
        match self.config().retention {
            BackupRetention::Days { days } => Some(days),
            BackupRetention::Follow => self.sources.images_keep_days(kind),
            BackupRetention::Forever => None,
        }
    }

    /// Pictures: sent when new. Never deleted because they are missing on
    /// the disk; those older than the days kept are (see `deletions`).
    async fn images_step(&mut self) -> Result<(), TargetError> {
        let enc = self.encoding(Kind::Image);
        let now = now_ms();
        for (kind, root) in self.sources.image_roots() {
            let keep = self.image_days(&kind);
            let walk = root.clone();
            let local = blocking(move || local_files(&walk))
                .await
                .unwrap_or_default();
            let prefix = self.remote(&format!("images/{kind}/"));
            let sent = self.ledger.sent_under(&prefix).await.map_err(other)?;
            for (rel, size, mtime) in &local {
                if keep.is_some_and(|d| *mtime < now - i64::from(d) * DAY_MS) {
                    continue;
                }
                let remote = self.remote(&image_path(&kind, rel, &enc));
                if sent.get(&remote) == Some(size) {
                    continue;
                }
                match send_file(
                    self.target.as_ref(),
                    self.ledger.as_ref(),
                    &self.worker,
                    &root.join(rel),
                    &remote,
                    &enc,
                    Some(*mtime),
                    &self.activity,
                    Item::new("image", None, format!("{kind}/{rel}")),
                )
                .await
                {
                    Ok(SendOutcome::Sent(n)) => {
                        self.pass_bytes += n;
                        self.file_sent();
                    }
                    Ok(SendOutcome::AlreadyThere) => {}
                    Err(e) if e.kind == TargetErrorKind::NotFound => {}
                    Err(e) => self.file_failed(&remote, e)?,
                }
            }
        }
        Ok(())
    }

    /// Counts of the groups of `follow` and `own`: on the backup, sent last
    /// week, deletions waiting (all of them).
    async fn group_counts(
        &self,
        follow: &[String],
        own: &[String],
        now: i64,
    ) -> Result<HashMap<String, GroupCount>, TargetError> {
        let mut own_n: HashMap<String, u64> = HashMap::new();
        for p in own {
            if let Some(g) = group_of(&self.spec.origin, p) {
                *own_n.entry(g).or_default() += 1;
            }
        }
        let follow_groups: HashSet<String> = follow
            .iter()
            .filter_map(|p| group_of(&self.spec.origin, p))
            .collect();
        let mut counts = HashMap::new();
        for g in follow_groups.iter().chain(own_n.keys()) {
            if counts.contains_key(g) {
                continue;
            }
            let remote = self.ledger.totals(g).await.map_err(other)?.0;
            let recent = self
                .ledger
                .sent_since(g, now - RECENT_DAYS * DAY_MS)
                .await
                .map_err(other)?;
            let mut pending = own_n.get(g).copied().unwrap_or(0);
            if follow_groups.contains(g) {
                pending += self.ledger.pending_count(g).await.map_err(other)?;
            }
            counts.insert(
                g.clone(),
                GroupCount {
                    remote,
                    recent,
                    pending,
                },
            );
        }
        Ok(counts)
    }

    /// Whether the source of each camera of `follow` can be trusted (read,
    /// not empty).
    async fn health_of(&self, follow: &[String]) -> HashMap<String, bool> {
        let cameras: HashSet<String> = follow
            .iter()
            .filter_map(|p| parse_video_path(p).map(|(c, ..)| c))
            .collect();
        let mut healthy = HashMap::new();
        if cameras.is_empty() {
            return healthy;
        }
        for src in self.sources.cameras().await {
            if !cameras.contains(&src.camera) {
                continue;
            }
            let ok = src.problem.is_none() && {
                let dir = src.root.join(&src.camera);
                blocking(move || has_segments(&dir)).await.unwrap_or(false)
            };
            healthy.insert(src.camera, ok);
        }
        healthy
    }

    /// Pending follow-retention deletions that still exist on the target.
    ///
    /// The ledger is an index, not proof that a remote object remains: list
    /// the target before deleting and forget entries that disappeared.
    async fn existing_follow_deletes(&self) -> Result<Vec<String>, TargetError> {
        let pending = self
            .ledger
            .pending_deletes(DELETES_PER_PASS)
            .await
            .map_err(other)?;
        if pending.is_empty() {
            return Ok(Vec::new());
        }
        // Only the folders (camera, day) of the deletions are listed, not
        // the whole origin (huge on an object store or an online service).
        let folders: std::collections::BTreeSet<String> = pending
            .iter()
            .map(|p| {
                p.rsplit_once('/')
                    .map_or_else(String::new, |(d, _)| format!("{d}/"))
            })
            .collect();
        let mut listed: HashSet<String> = HashSet::new();
        for folder in folders {
            listed.extend(self.target.list(&folder).await?.into_iter().map(|e| e.path));
        }
        let mut existing = Vec::new();
        for path in pending {
            if listed.contains(&path) {
                existing.push(path);
            } else {
                self.ledger.deleted(&path).await.map_err(other)?;
            }
        }
        Ok(existing)
    }

    /// Deletions due: those of the retention (« follow »), those beyond the
    /// days kept or the largest size; checked by the guards, by batches,
    /// the whole wave counted.
    async fn deletions(&mut self) -> Result<(), TargetError> {
        let c = self.config().clone();
        let now = now_ms();
        let follows = c.retention == BackupRetention::Follow;
        let mut own: Vec<String> = Vec::new();
        if let BackupRetention::Days { days } = c.retention {
            let before = now - i64::from(days) * DAY_MS;
            for prefix in ["videos/", "images/"] {
                own.extend(
                    self.ledger
                        .sent_before(&self.remote(prefix), before)
                        .await
                        .map_err(other)?,
                );
            }
        }
        if follows {
            for (kind, _) in self.sources.image_roots() {
                if let Some(d) = self.sources.images_keep_days(&kind) {
                    own.extend(
                        self.ledger
                            .sent_before(
                                &self.remote(&format!("images/{kind}/")),
                                now - i64::from(d) * DAY_MS,
                            )
                            .await
                            .map_err(other)?,
                    );
                }
            }
        }
        if let Some(gb) = c.max_size_gb {
            let max = u64::from(gb) * 1_000_000_000;
            let prefix = self.remote("videos/");
            let (_, total) = self.ledger.totals(&prefix).await.map_err(other)?;
            if total > max {
                let mut over = total - max;
                for (p, b) in self
                    .ledger
                    .sent_oldest(&prefix, DELETES_PER_PASS)
                    .await
                    .map_err(other)?
                {
                    if over == 0 {
                        break;
                    }
                    over = over.saturating_sub(b);
                    if !own.contains(&p) {
                        own.push(p);
                    }
                }
            }
        }
        let mut blocked: Vec<String> = Vec::new();
        loop {
            let follow: Vec<String> = if follows {
                self.existing_follow_deletes().await?
            } else {
                Vec::new()
            };
            let mine = std::mem::take(&mut own);
            if follow.is_empty() && mine.is_empty() {
                break;
            }
            let counts = self.group_counts(&follow, &mine, now).await?;
            let healthy = self.health_of(&follow).await;
            blocked.clear();
            let mut allowed = Vec::new();
            for (list, is_follow) in [(&follow, true), (&mine, false)] {
                match allowed_deletes(
                    &self.spec.origin,
                    list,
                    &counts,
                    &healthy,
                    is_follow,
                    self.confirmed,
                ) {
                    Ok(v) => allowed.extend(v),
                    Err(e) => blocked.push(e),
                }
            }
            if allowed.is_empty() {
                break;
            }
            let more = follow.len() >= DELETES_PER_PASS as usize;
            for p in allowed {
                self.target.delete(&p).await?;
                self.ledger.deleted(&p).await.map_err(other)?;
            }
            if !more {
                break;
            }
        }
        // A confirmation holds until what it let through is done.
        if blocked.is_empty() {
            let left = if follows {
                self.ledger
                    .pending_count(&self.origin_prefix())
                    .await
                    .map_err(other)?
            } else {
                0
            };
            if left == 0 {
                self.confirmed = false;
            }
        }
        let blocked = (!blocked.is_empty()).then(|| blocked.join(" ; "));
        if let Some(b) = &blocked {
            tracing::warn!(job = %self.spec.id, reason = %b, "backup: deletions blocked");
        }
        self.update(|s| s.deletes_blocked = blocked);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::MemoryLedger;
    use crate::{FolderTarget, MasterKey, WrappedKey};
    use futures::future::BoxFuture;
    use rustnvr_core::config::{
        BackupContents, BackupJob, BackupMode, BackupRetention, BackupSchedule, BackupTargetConfig,
        Compression,
    };
    use std::sync::Mutex;
    use std::time::Duration;

    struct Fake {
        cameras: Mutex<Vec<CameraSource>>,
        digest: Mutex<[u8; 32]>,
        scratch: PathBuf,
        images: Mutex<Vec<(String, PathBuf)>>,
        keep_thumbnails: Option<u32>,
        /// Has events to send.
        events: AtomicBool,
    }

    impl Sources for Fake {
        fn cameras(&self) -> BoxFuture<'_, Vec<CameraSource>> {
            let c = self.cameras.lock().expect("lock").clone();
            Box::pin(async move { c })
        }
        fn unbackable(&self) -> BoxFuture<'_, Vec<String>> {
            Box::pin(async { vec!["dehors".to_owned()] })
        }
        fn config_digest(&self) -> BoxFuture<'_, Result<[u8; 32], String>> {
            let d = *self.digest.lock().expect("lock");
            Box::pin(async move { Ok(d) })
        }
        fn config_backup(&self) -> BoxFuture<'_, Result<Vec<u8>, String>> {
            let d = *self.digest.lock().expect("lock");
            Box::pin(async move { Ok(d.to_vec()) })
        }
        fn database_snapshot(&self, to: PathBuf) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(
                async move { std::fs::write(to, b"SQLite format 3\0").map_err(|e| e.to_string()) },
            )
        }
        fn image_roots(&self) -> Vec<(String, PathBuf)> {
            self.images.lock().expect("lock").clone()
        }
        fn images_keep_days(&self, kind: &str) -> Option<u32> {
            (kind == "thumbnails")
                .then_some(self.keep_thumbnails)
                .flatten()
        }
        fn events_overlap(&self, _: &str, _: i64, _: i64) -> BoxFuture<'_, bool> {
            Box::pin(async { true })
        }
        fn camera_names(&self) -> BoxFuture<'_, Vec<(String, String)>> {
            Box::pin(async { vec![("jardin".to_owned(), "Jardin".to_owned())] })
        }
        fn events_of_day(&self, camera: &str, day: &str) -> BoxFuture<'_, Option<Vec<u8>>> {
            if !self.events.load(Ordering::Relaxed) {
                return Box::pin(async { None });
            }
            let line = format!("{{\"camera\":\"{camera}\",\"day\":\"{day}\"}}\n");
            Box::pin(async move { Some(line.into_bytes()) })
        }
        fn scratch_dir(&self) -> PathBuf {
            self.scratch.clone()
        }
    }

    /// A folder that remembers the order of the writes.
    struct Recording {
        inner: FolderTarget,
        order: Mutex<Vec<String>>,
        /// Milliseconds each write waits (a slow uplink).
        delay_ms: std::sync::atomic::AtomicU64,
        /// Imitates a receiving RustNVR.
        clear: AtomicBool,
        /// Writes of paths holding this fail (a file too big for the target).
        fail_on: Mutex<Option<String>>,
    }

    impl Target for Recording {
        fn list(
            &self,
            p: &str,
        ) -> BoxFuture<'_, Result<Vec<crate::RemoteEntry>, crate::TargetError>> {
            self.inner.list(p)
        }
        fn put(
            &self,
            path: &str,
            body: crate::Body,
        ) -> BoxFuture<'_, Result<u64, crate::TargetError>> {
            self.order.lock().expect("lock").push(path.to_owned());
            if let Some(f) = self.fail_on.lock().expect("lock").as_deref()
                && path.contains(f)
            {
                return Box::pin(async { Err(crate::TargetError::other("fichier trop gros")) });
            }
            let delay = self.delay_ms.load(std::sync::atomic::Ordering::Relaxed);
            let put = self.inner.put(path, body);
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                put.await
            })
        }
        fn get(&self, p: &str) -> BoxFuture<'_, Result<crate::Body, crate::TargetError>> {
            self.inner.get(p)
        }
        fn delete(&self, p: &str) -> BoxFuture<'_, Result<(), crate::TargetError>> {
            self.inner.delete(p)
        }
        fn free_bytes(&self) -> BoxFuture<'_, Option<u64>> {
            self.inner.free_bytes()
        }
        fn describe(&self) -> String {
            self.inner.describe()
        }
        fn offsite(&self) -> bool {
            false
        }
        fn media_in_clear(&self) -> bool {
            self.clear.load(Ordering::Relaxed)
        }
    }

    struct Setup {
        _dir: tempfile::TempDir,
        rec: PathBuf,
        dest: PathBuf,
        sources: Arc<Fake>,
        ledger: Arc<MemoryLedger>,
        target: Arc<Recording>,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().expect("dir");
        let rec = dir.path().join("rec");
        let dest = dir.path().join("dest");
        let scratch = dir.path().join("tmp");
        std::fs::create_dir_all(&rec).expect("mkdir");
        std::fs::create_dir_all(&scratch).expect("mkdir");
        let sources = Arc::new(Fake {
            cameras: Mutex::new(vec![CameraSource {
                camera: "jardin".to_owned(),
                destination: "local".to_owned(),
                root: rec.clone(),
                problem: None,
            }]),
            digest: Mutex::new([1u8; 32]),
            scratch,
            images: Mutex::new(Vec::new()),
            keep_thumbnails: None,
            events: AtomicBool::new(false),
        });
        let target = Arc::new(Recording {
            inner: FolderTarget::new(dest.clone(), Arc::new(|| None)),
            order: Mutex::new(Vec::new()),
            delay_ms: std::sync::atomic::AtomicU64::new(0),
            clear: AtomicBool::new(false),
            fail_on: Mutex::new(None),
        });
        Setup {
            _dir: dir,
            rec,
            dest,
            sources,
            ledger: Arc::new(MemoryLedger::default()),
            target,
        }
    }

    fn job(mode: BackupMode, contents: BackupContents, retention: BackupRetention) -> BackupJob {
        BackupJob {
            id: "nas".to_owned(),
            name: "NAS".to_owned(),
            enabled: true,
            target: BackupTargetConfig::Folder {
                destination: "nas".to_owned(),
            },
            contents,
            cameras: None,
            only_events: false,
            mode,
            schedule: (mode == BackupMode::Scheduled).then(|| BackupSchedule {
                // A window that is never now: one hour, on no day of this week… but
                // `days` must not be empty: tomorrow's weekday at an hour ago.
                days: vec![
                    u8::try_from(
                        jiff::ZonedDateTime::now()
                            .tomorrow()
                            .expect("t")
                            .weekday()
                            .to_monday_one_offset(),
                    )
                    .expect("day"),
                ],
                start_hour: 0,
                end_hour: 1,
            }),
            retention,
            max_size_gb: None,
            compression: Compression::Auto,
            encrypt: false,
            max_kbps: None,
            keep_configs: 30,
            config_every_days: None,
            keep_databases: 14,
            database_every_hours: 24,
            alert_after_hours: 24,
            verify_every_days: 7,
            legacy: false,
        }
    }

    const VIDEOS: BackupContents = BackupContents {
        config: false,
        database: false,
        videos: true,
        images: false,
    };

    fn spec(config: BackupJob) -> JobSpec {
        JobSpec {
            id: config.id.clone(),
            origin: "maison".to_owned(),
            config,
            installation: "test-installation".to_owned(),
            key: None,
            passphrase: None,
        }
    }

    fn segment(rec: &Path, day: &str, name: &str) -> PathBuf {
        segment_of(rec, "jardin", day, name)
    }

    fn segment_of(rec: &Path, camera: &str, day: &str, name: &str) -> PathBuf {
        let d = rec.join(camera).join(day);
        std::fs::create_dir_all(&d).expect("mkdir");
        let p = d.join(name);
        std::fs::write(&p, b"fake mp4").expect("write");
        p
    }

    fn start(s: &Setup, config: BackupJob) -> (JobHandle, CancellationToken) {
        let cancel = CancellationToken::new();
        let h = JobHandle::spawn(
            spec(config),
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            cancel.clone(),
        )
        .expect("spawn");
        (h, cancel)
    }

    async fn passes(h: &JobHandle, at_least: u64) -> JobStatus {
        let mut rx = h.status();
        // Only against a test that never ends: hundreds of files written one by
        // one take long on a slow disk.
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let s = rx.borrow_and_update().clone();
                if s.passes >= at_least {
                    return s;
                }
                rx.changed().await.expect("status");
            }
        })
        .await
        .expect("pass in time")
    }

    async fn remote(s: &Setup) -> Vec<String> {
        s.target
            .list("")
            .await
            .expect("list")
            .into_iter()
            .map(|e| e.path)
            .collect()
    }

    #[tokio::test]
    async fn instant_segment_is_sent() {
        let s = setup();
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        let seg = segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        assert!(h.offer_segment("jardin", seg, 8));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !remote(&s)
                .await
                .contains(&"maison/videos/jardin/2026-12-31/20261231T101500.000Z.mp4".to_owned())
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("sent in time");
        assert!(s.dest.join("maison/rustnvr-backup.json").is_file());
        // Sent: nothing waits, no delay.
        let mut rx = h.status();
        tokio::time::timeout(Duration::from_secs(5), async {
            while {
                let st = rx.borrow_and_update();
                st.pending_files > 0 || st.videos_late_since_ms.is_some()
            } {
                rx.changed().await.expect("status");
            }
        })
        .await
        .expect("up to date");
    }

    #[tokio::test]
    async fn catch_up_sends_missing_newest_first() {
        let s = setup();
        segment(&s.rec, "2026-12-29", "20261229T100000.000Z.mp4");
        segment(&s.rec, "2026-12-31", "20261231T100000.000Z.mp4");
        segment(&s.rec, "2026-12-30", "20261230T100000.000Z.mp4");
        segment(&s.rec, "2026-12-30", "20261230T100000.000Z.mp4.part");
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        let st = passes(&h, 1).await;
        assert_eq!(st.last_error, None);
        let got = remote(&s).await;
        let videos: Vec<&String> = got.iter().filter(|p| p.contains("/videos/")).collect();
        assert_eq!(videos.len(), 3, "{got:?}");
        assert_eq!(st.sent_files, 3);
        let order: Vec<String> = s
            .target
            .order
            .lock()
            .expect("lock")
            .iter()
            .filter(|p| p.contains("/videos/"))
            .cloned()
            .collect();
        assert_eq!(
            order,
            vec![
                "maison/videos/jardin/2026-12-31/20261231T100000.000Z.mp4".to_owned(),
                "maison/videos/jardin/2026-12-30/20261230T100000.000Z.mp4".to_owned(),
                "maison/videos/jardin/2026-12-29/20261229T100000.000Z.mp4".to_owned(),
            ]
        );
    }

    #[tokio::test]
    async fn follow_deletes_only_retention_removed() {
        let s = setup();
        let a = segment(&s.rec, "2026-12-30", "20261230T100000.000Z.mp4");
        let b = segment(&s.rec, "2026-12-30", "20261230T110000.000Z.mp4");
        for n in 0..20 {
            segment(
                &s.rec,
                "2026-12-31",
                &format!("20261231T1000{n:02}.000Z.mp4"),
            );
        }
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        // The retention deletes a; b disappears without being announced.
        std::fs::remove_file(&a).expect("rm");
        std::fs::remove_file(&b).expect("rm");
        h.retention_deleted("local", vec![a]).await;
        h.run_now();
        passes(&h, 2).await;
        let got = remote(&s).await;
        assert!(
            !got.iter().any(|p| p.ends_with("20261230T100000.000Z.mp4")),
            "{got:?}"
        );
        assert!(
            got.iter().any(|p| p.ends_with("20261230T110000.000Z.mp4")),
            "{got:?}"
        );
    }

    #[tokio::test]
    async fn one_failing_file_does_not_stop_the_pass() {
        let s = setup();
        segment(&s.rec, "2026-12-29", "20261229T100000.000Z.mp4");
        segment(&s.rec, "2026-12-30", "20261230T100000.000Z.mp4");
        segment(&s.rec, "2026-12-31", "20261231T100000.000Z.mp4");
        *s.target.fail_on.lock().expect("lock") = Some("20261230".to_owned());
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        let st = passes(&h, 1).await;
        let got = remote(&s).await;
        assert!(
            got.iter().any(|p| p.ends_with("20261229T100000.000Z.mp4")),
            "{got:?}"
        );
        assert!(
            got.iter().any(|p| p.ends_with("20261231T100000.000Z.mp4")),
            "{got:?}"
        );
        let e = st.last_error.expect("reported");
        assert!(e.starts_with("1 fichier(s) non envoyé(s)"), "{e}");
        assert_eq!(st.last_success_ms, None);
    }

    #[tokio::test]
    async fn an_unreadable_manifest_fails_the_pass_and_stays() {
        let s = setup();
        segment(&s.rec, "2026-12-31", "20261231T100000.000Z.mp4");
        let manifest = s.dest.join("maison/rustnvr-backup.json");
        std::fs::create_dir_all(manifest.parent().expect("dir")).expect("mkdir");
        std::fs::write(&manifest, b"{\"format\": 1, \"orig").expect("write");
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        let st = passes(&h, 1).await;
        assert!(st.last_error.expect("error").contains("manifeste"));
        assert_eq!(
            std::fs::read(&manifest).expect("read"),
            b"{\"format\": 1, \"orig"
        );
        assert!(!remote(&s).await.iter().any(|p| p.contains("/videos/")));
    }

    #[tokio::test]
    async fn an_emptied_ledger_is_rebuilt_from_the_target() {
        let s = setup();
        let gone = segment(&s.rec, "2026-12-30", "20261230T100000.000Z.mp4");
        for n in 0..20 {
            segment(
                &s.rec,
                "2026-12-31",
                &format!("20261231T1000{n:02}.000Z.mp4"),
            );
        }
        let (h, c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        c.cancel();
        h.stop().await;
        // A database restored: the ledger is empty; a recording deleted
        // meanwhile left its copy behind.
        std::fs::remove_file(&gone).expect("rm");
        s.target.order.lock().expect("lock").clear();
        let ledger = Arc::new(MemoryLedger::default());
        let h = JobHandle::spawn(
            spec(job(BackupMode::Instant, VIDEOS, BackupRetention::Follow)),
            s.target.clone(),
            ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        let st = passes(&h, 1).await;
        assert_eq!(st.last_error, None);
        let puts = s.target.order.lock().expect("lock").clone();
        assert!(
            !puts.iter().any(|p| p.contains("/videos/")),
            "sent again: {puts:?}"
        );
        assert_eq!(ledger.totals("maison/videos/").await.expect("totals").0, 20);
        let got = remote(&s).await;
        assert!(
            !got.iter().any(|p| p.ends_with("20261230T100000.000Z.mp4")),
            "{got:?}"
        );
    }

    #[tokio::test]
    async fn missed_events_delete_the_copies_of_vanished_recordings() {
        let s = setup();
        let gone = segment(&s.rec, "2026-12-30", "20261230T100000.000Z.mp4");
        for n in 0..20 {
            segment(
                &s.rec,
                "2026-12-31",
                &format!("20261231T1000{n:02}.000Z.mp4"),
            );
        }
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        // The retention deleted it, its event was lost.
        std::fs::remove_file(&gone).expect("rm");
        h.missed_events();
        h.run_now();
        passes(&h, 2).await;
        let got = remote(&s).await;
        assert!(
            !got.iter().any(|p| p.ends_with("20261230T100000.000Z.mp4")),
            "{got:?}"
        );
        assert_eq!(got.iter().filter(|p| p.contains("/videos/")).count(), 20);
    }

    #[tokio::test]
    async fn no_delete_when_source_unhealthy() {
        let s = setup();
        let a = segment(&s.rec, "2026-12-30", "20261230T100000.000Z.mp4");
        for n in 0..20 {
            segment(
                &s.rec,
                "2026-12-31",
                &format!("20261231T1000{n:02}.000Z.mp4"),
            );
        }
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        s.sources.cameras.lock().expect("lock")[0].problem = Some("partage non monté".to_owned());
        h.retention_deleted("local", vec![a]).await;
        h.run_now();
        let st = passes(&h, 2).await;
        assert_eq!(st.deletes_blocked, None);
        assert!(
            remote(&s)
                .await
                .iter()
                .any(|p| p.ends_with("20261230T100000.000Z.mp4"))
        );
        assert_eq!(
            s.ledger.pending_deletes(10).await.expect("pending").len(),
            1
        );
    }

    #[tokio::test]
    async fn mass_delete_is_blocked_then_confirmed() {
        let s = setup();
        let mut gone = Vec::new();
        for n in 0..20 {
            let p = segment(
                &s.rec,
                "2026-12-31",
                &format!("20261231T1000{n:02}.000Z.mp4"),
            );
            if n < 5 {
                gone.push(p);
            }
        }
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        // What was just sent counts as the normal flow: make it old.
        s.ledger.age_all(8 * 86_400_000);
        for p in &gone {
            std::fs::remove_file(p).expect("rm");
        }
        h.retention_deleted("local", gone).await;
        h.run_now();
        let st = passes(&h, 2).await;
        assert!(st.deletes_blocked.is_some());
        assert_eq!(
            remote(&s)
                .await
                .iter()
                .filter(|p| p.contains("/videos/"))
                .count(),
            20
        );
        h.confirm_deletes();
        let st = passes(&h, 3).await;
        assert_eq!(st.deletes_blocked, None);
        assert_eq!(
            remote(&s)
                .await
                .iter()
                .filter(|p| p.contains("/videos/"))
                .count(),
            15
        );
    }

    #[tokio::test]
    async fn days_retention_on_backup() {
        let s = setup();
        let now = jiff::Timestamp::now();
        let name = |t: jiff::Timestamp| t.strftime("%Y%m%dT%H%M%S.000Z.mp4").to_string();
        let day = |t: jiff::Timestamp| t.strftime("%Y-%m-%d").to_string();
        let old = now - jiff::SignedDuration::from_hours(72);
        let recent = now - jiff::SignedDuration::from_hours(20);
        segment(&s.rec, &day(old), &name(old));
        segment(&s.rec, &day(recent), &name(recent));
        for n in 0..10 {
            let t = now - jiff::SignedDuration::from_mins(n);
            segment(&s.rec, &day(t), &name(t));
        }
        let (h, _c) = start(
            &s,
            job(
                BackupMode::Instant,
                VIDEOS,
                BackupRetention::Days { days: 2 },
            ),
        );
        passes(&h, 1).await;
        h.run_now();
        passes(&h, 2).await;
        let got = remote(&s).await;
        assert!(!got.iter().any(|p| p.ends_with(&name(old))), "{got:?}");
        assert!(got.iter().any(|p| p.ends_with(&name(recent))), "{got:?}");
    }

    #[tokio::test]
    async fn scheduled_waits_for_window() {
        let s = setup();
        let (h, _c) = start(
            &s,
            job(BackupMode::Scheduled, VIDEOS, BackupRetention::Follow),
        );
        let seg = segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        h.offer_segment("jardin", seg, 8);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(remote(&s).await.is_empty());
        assert!(h.status().borrow().next_pass_ms.is_some());
        h.run_now();
        passes(&h, 1).await;
        assert_eq!(
            remote(&s)
                .await
                .iter()
                .filter(|p| p.contains("/videos/"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn config_sent_only_when_changed() {
        let s = setup();
        let contents = BackupContents {
            config: true,
            database: false,
            videos: false,
            images: false,
        };
        let mut config = job(BackupMode::Instant, contents, BackupRetention::Follow);
        config.keep_configs = 1;
        let (h, _c) = start(&s, config);
        passes(&h, 1).await;
        h.run_now();
        passes(&h, 2).await;
        let configs = |r: Vec<String>| {
            r.into_iter()
                .filter(|p| p.starts_with("maison/config/"))
                .count()
        };
        assert_eq!(configs(remote(&s).await), 1);
        *s.sources.digest.lock().expect("lock") = [2u8; 32];
        // Names carry the second: wait for the next one.
        tokio::time::sleep(Duration::from_millis(1_100)).await;
        h.run_now();
        passes(&h, 3).await;
        // keep_configs = 1: the new one replaced the old one.
        let r = remote(&s).await;
        assert_eq!(configs(r.clone()), 1, "{r:?}");
        let only = r
            .iter()
            .find(|p| p.starts_with("maison/config/"))
            .expect("config");
        assert_eq!(
            std::fs::read(s.dest.join(only)).expect("read"),
            vec![2u8; 32]
        );
    }

    #[tokio::test]
    async fn database_copy_is_sent_and_kept() {
        let s = setup();
        let contents = BackupContents {
            config: false,
            database: true,
            videos: false,
            images: false,
        };
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, contents, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        h.run_now();
        passes(&h, 2).await;
        let dbs: Vec<String> = remote(&s)
            .await
            .into_iter()
            .filter(|p| p.starts_with("maison/db/"))
            .collect();
        assert_eq!(dbs.len(), 1, "every 24 h, not at each pass: {dbs:?}");
        assert!(dbs[0].ends_with(".sqlite.zst"), "{dbs:?}");
        assert_eq!(
            std::fs::read_dir(s.sources.scratch_dir())
                .expect("dir")
                .flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .count(),
            0,
            "temporary copy removed"
        );
    }

    #[tokio::test]
    async fn manifest_rewrapped_on_new_passphrase() {
        let s = setup();
        let key = MasterKey::generate().expect("key");
        let mut sp = spec(job(BackupMode::Instant, VIDEOS, BackupRetention::Follow));
        sp.key = Some(key.clone());
        sp.passphrase = Some("première phrase".to_owned());
        let cancel = CancellationToken::new();
        let h = JobHandle::spawn(
            sp.clone(),
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            cancel.clone(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        cancel.cancel();
        sp.passphrase = Some("seconde phrase".to_owned());
        let h = JobHandle::spawn(
            sp,
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        let text =
            std::fs::read_to_string(s.dest.join("maison/rustnvr-backup.json")).expect("manifest");
        let manifest: serde_json::Value = serde_json::from_str(&text).expect("json");
        let wrapped: WrappedKey = serde_json::from_value(manifest["key"].clone()).expect("key");
        assert_eq!(
            wrapped.unwrap("seconde phrase").expect("unwrap").to_text(),
            key.to_text()
        );
        assert_eq!(manifest["origin"], "maison");
    }

    #[tokio::test]
    async fn encrypted_job_names_and_decodes() {
        let s = setup();
        segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        let key = MasterKey::generate().expect("key");
        let mut config = job(BackupMode::Instant, VIDEOS, BackupRetention::Follow);
        config.encrypt = true;
        let mut sp = spec(config);
        sp.key = Some(key.clone());
        sp.passphrase = Some("une phrase".to_owned());
        let h = JobHandle::spawn(
            sp,
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        let p = s
            .dest
            .join("maison/videos/jardin/2026-12-31/20261231T101500.000Z.mp4.rnvr");
        let mut back = Vec::new();
        crate::decode(
            std::fs::read(&p).expect("read").as_slice(),
            &mut back,
            &crate::Encoding {
                compress: false,
                key: Some(key),
            },
        )
        .expect("decode");
        assert_eq!(back, b"fake mp4");
    }

    #[tokio::test]
    async fn a_receiving_rustnvr_gets_media_in_clear_and_events() {
        let s = setup();
        s.target.clear.store(true, Ordering::Relaxed);
        s.sources.events.store(true, Ordering::Relaxed);
        // Of yesterday: an older day would have its own events file.
        let yesterday = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(24);
        let day = yesterday.strftime("%Y-%m-%d").to_string();
        let file = yesterday.strftime("%Y%m%dT101500.000Z.mp4").to_string();
        segment(&s.rec, &day, &file);
        let key = MasterKey::generate().expect("key");
        let mut config = job(
            BackupMode::Instant,
            BackupContents {
                database: true,
                ..VIDEOS
            },
            BackupRetention::Follow,
        );
        config.encrypt = true;
        config.compression = Compression::Strong;
        let mut sp = spec(config);
        sp.key = Some(key.clone());
        sp.passphrase = Some("une phrase".to_owned());
        let h = JobHandle::spawn(
            sp,
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        // The recording as it is: the receiver plays it.
        let video = s.dest.join(format!("maison/videos/jardin/{day}/{file}"));
        assert_eq!(std::fs::read(&video).expect("plain video"), b"fake mp4");
        // The database stays encrypted.
        let files = remote(&s).await;
        assert!(
            files
                .iter()
                .any(|p| p.starts_with("maison/db/") && p.ends_with(".rnvr")),
            "{files:?}"
        );
        // The events of today and yesterday, as JSON lines.
        let today = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();
        let events = s.dest.join(format!("maison/events/jardin/{today}.jsonl"));
        let text = std::fs::read_to_string(&events).expect("events");
        assert!(text.contains(&today), "{text}");
        assert_eq!(
            files.iter().filter(|p| p.contains("/events/")).count(),
            2,
            "{files:?}"
        );
        // The names of the cameras in the manifest.
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(s.dest.join("maison/rustnvr-backup.json")).expect("manifest"),
        )
        .expect("json");
        assert_eq!(manifest["cameras"][0]["id"], "jardin");
        assert_eq!(manifest["cameras"][0]["name"], "Jardin");
    }

    #[tokio::test]
    async fn status_reports_unbackable_cameras() {
        let s = setup();
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        let st = passes(&h, 1).await;
        assert_eq!(st.unbackable, vec!["dehors".to_owned()]);
        assert!(st.last_success_ms.is_some());
    }

    #[tokio::test]
    async fn unavailable_target_is_reported_and_retried() {
        let s = setup();
        segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        let down = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let flag = down.clone();
        let target = Arc::new(FolderTarget::new(
            s.dest.clone(),
            Arc::new(move || {
                flag.load(std::sync::atomic::Ordering::SeqCst)
                    .then(|| "partage non monté".to_owned())
            }),
        ));
        let h = JobHandle::spawn(
            spec(job(BackupMode::Instant, VIDEOS, BackupRetention::Follow)),
            target,
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        let st = passes(&h, 1).await;
        assert!(
            st.last_error
                .as_deref()
                .is_some_and(|e| e.contains("non monté")),
            "{st:?}"
        );
        assert_eq!(st.last_success_ms, None);
        down.store(false, std::sync::atomic::Ordering::SeqCst);
        h.run_now();
        let st = passes(&h, 2).await;
        assert_eq!(st.last_error, None);
        assert_eq!(st.sent_files, 1);
    }

    fn minute(n: u32) -> String {
        format!("20261231T10{:02}{:02}.000Z.mp4", n / 60, n % 60)
    }

    #[tokio::test]
    async fn mass_delete_wave_is_judged_whole_not_per_batch() {
        // 40 on the backup, 9 deleted at once: beyond a tenth, even though
        // one batch of deletions (3 in tests) is under it.
        let s = setup();
        let mut gone = Vec::new();
        for n in 0..40 {
            let p = segment(&s.rec, "2026-12-31", &minute(n));
            if n < 9 {
                gone.push(p);
            }
        }
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        s.ledger.age_all(8 * 86_400_000);
        for p in &gone {
            std::fs::remove_file(p).expect("rm");
        }
        h.retention_deleted("local", gone).await;
        h.run_now();
        let st = passes(&h, 2).await;
        assert!(st.deletes_blocked.is_some(), "{st:?}");
        assert_eq!(
            remote(&s)
                .await
                .iter()
                .filter(|p| p.contains("/videos/"))
                .count(),
            40
        );
    }

    #[tokio::test]
    async fn follow_deletions_are_all_recorded() {
        let s = setup();
        let paths: Vec<PathBuf> = (0..200)
            .map(|n| segment(&s.rec, "2026-12-31", &minute(n)))
            .collect();
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        for p in paths {
            h.retention_deleted("local", vec![p]).await;
        }
        assert_eq!(
            s.ledger
                .pending_deletes(1_000)
                .await
                .expect("pending")
                .len(),
            200
        );
    }

    #[tokio::test]
    async fn missing_on_target_is_sent_again() {
        let s = setup();
        segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        let file = s
            .dest
            .join("maison/videos/jardin/2026-12-31/20261231T101500.000Z.mp4");
        std::fs::remove_file(&file).expect("rm");
        h.run_now();
        passes(&h, 2).await;
        assert!(file.is_file(), "sent again");
    }

    #[tokio::test]
    async fn catch_up_is_newest_first_across_cameras() {
        let s = setup();
        s.sources.cameras.lock().expect("lock").push(CameraSource {
            camera: "allee".to_owned(),
            destination: "local".to_owned(),
            root: s.rec.clone(),
            problem: None,
        });
        segment_of(&s.rec, "jardin", "2026-12-29", "20261229T100000.000Z.mp4");
        segment_of(&s.rec, "jardin", "2026-12-30", "20261230T100000.000Z.mp4");
        segment_of(&s.rec, "allee", "2026-12-29", "20261229T110000.000Z.mp4");
        segment_of(&s.rec, "allee", "2026-12-31", "20261231T100000.000Z.mp4");
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        let order: Vec<String> = s
            .target
            .order
            .lock()
            .expect("lock")
            .iter()
            .filter(|p| p.contains("/videos/"))
            .cloned()
            .collect();
        assert_eq!(
            order,
            vec![
                "maison/videos/allee/2026-12-31/20261231T100000.000Z.mp4".to_owned(),
                "maison/videos/jardin/2026-12-30/20261230T100000.000Z.mp4".to_owned(),
                "maison/videos/allee/2026-12-29/20261229T110000.000Z.mp4".to_owned(),
                "maison/videos/jardin/2026-12-29/20261229T100000.000Z.mp4".to_owned(),
            ]
        );
    }

    /// Never ends a write.
    struct Hanging;

    impl Target for Hanging {
        fn list(
            &self,
            _: &str,
        ) -> BoxFuture<'_, Result<Vec<crate::RemoteEntry>, crate::TargetError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
        fn put(&self, _: &str, _: crate::Body) -> BoxFuture<'_, Result<u64, crate::TargetError>> {
            Box::pin(std::future::pending())
        }
        fn get(&self, p: &str) -> BoxFuture<'_, Result<crate::Body, crate::TargetError>> {
            let e = crate::TargetError::not_found(p);
            Box::pin(async move { Err(e) })
        }
        fn delete(&self, _: &str) -> BoxFuture<'_, Result<(), crate::TargetError>> {
            Box::pin(async { Ok(()) })
        }
        fn free_bytes(&self) -> BoxFuture<'_, Option<u64>> {
            Box::pin(async { None })
        }
        fn describe(&self) -> String {
            "hanging".to_owned()
        }
        fn offsite(&self) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn stop_ends_a_running_pass() {
        let s = setup();
        segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        let h = JobHandle::spawn(
            spec(job(BackupMode::Instant, VIDEOS, BackupRetention::Follow)),
            Arc::new(Hanging),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        let mut rx = h.status();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !rx.borrow_and_update().running {
                rx.changed().await.expect("status");
            }
        })
        .await
        .expect("running");
        tokio::time::timeout(Duration::from_secs(2), h.stop())
            .await
            .expect("stopped in time");
    }

    #[tokio::test]
    async fn other_installation_on_the_same_origin_is_refused() {
        let s = setup();
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        assert_eq!(passes(&h, 1).await.last_error, None);
        h.stop().await;
        let mut other = spec(job(BackupMode::Instant, VIDEOS, BackupRetention::Follow));
        other.installation = "autre".to_owned();
        let h = JobHandle::spawn(
            other,
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        let st = passes(&h, 1).await;
        assert!(
            st.last_error
                .as_deref()
                .is_some_and(|e| e.contains("autre installation")),
            "{st:?}"
        );
    }

    #[tokio::test]
    async fn a_new_key_keeps_the_previous_one_in_the_manifest() {
        let s = setup();
        let (k1, k2) = (
            MasterKey::generate().expect("key"),
            MasterKey::generate().expect("key"),
        );
        let mut sp = spec(job(BackupMode::Instant, VIDEOS, BackupRetention::Follow));
        sp.passphrase = Some("une phrase".to_owned());
        sp.key = Some(k1.clone());
        let h = JobHandle::spawn(
            sp.clone(),
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        h.stop().await;
        sp.key = Some(k2.clone());
        let h = JobHandle::spawn(
            sp,
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        let text =
            std::fs::read_to_string(s.dest.join("maison/rustnvr-backup.json")).expect("manifest");
        let m: serde_json::Value = serde_json::from_str(&text).expect("json");
        let key: WrappedKey = serde_json::from_value(m["key"].clone()).expect("key");
        assert_eq!(
            key.unwrap("une phrase").expect("unwrap").to_text(),
            k2.to_text()
        );
        let old: Vec<WrappedKey> =
            serde_json::from_value(m["previous_keys"].clone()).expect("previous");
        assert_eq!(old.len(), 1);
        assert_eq!(
            old[0].unwrap("une phrase").expect("unwrap").to_text(),
            k1.to_text()
        );
    }

    const IMAGES: BackupContents = BackupContents {
        config: false,
        database: false,
        videos: false,
        images: true,
    };

    #[tokio::test]
    async fn pictures_are_not_deleted_because_missing() {
        let s = setup();
        let thumbs = s.rec.parent().expect("dir").join("thumbs");
        std::fs::create_dir_all(thumbs.join("jardin")).expect("mkdir");
        for n in 0..30 {
            std::fs::write(thumbs.join(format!("jardin/{n}.jpg")), b"jpeg").expect("write");
        }
        *s.sources.images.lock().expect("lock") = vec![("thumbnails".to_owned(), thumbs.clone())];
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, IMAGES, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        std::fs::remove_file(thumbs.join("jardin/0.jpg")).expect("rm");
        h.run_now();
        passes(&h, 2).await;
        assert!(
            remote(&s)
                .await
                .iter()
                .any(|p| p.ends_with("thumbnails/jardin/0.jpg"))
        );
    }

    #[tokio::test]
    async fn thumbnails_follow_the_event_retention() {
        let mut s = setup();
        Arc::get_mut(&mut s.sources).expect("only").keep_thumbnails = Some(2);
        let thumbs = s.rec.parent().expect("dir").join("thumbs");
        std::fs::create_dir_all(thumbs.join("jardin")).expect("mkdir");
        let old = thumbs.join("jardin/old.jpg");
        std::fs::write(&old, b"jpeg").expect("write");
        let three_days = std::time::SystemTime::now() - Duration::from_secs(3 * 86_400);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .expect("open")
            .set_modified(three_days)
            .expect("mtime");
        std::fs::write(thumbs.join("jardin/new.jpg"), b"jpeg").expect("write");
        *s.sources.images.lock().expect("lock") = vec![("thumbnails".to_owned(), thumbs.clone())];
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, IMAGES, BackupRetention::Follow),
        );
        passes(&h, 1).await;
        let r = remote(&s).await;
        assert!(r.iter().any(|p| p.ends_with("jardin/new.jpg")), "{r:?}");
        assert!(!r.iter().any(|p| p.ends_with("jardin/old.jpg")), "{r:?}");
    }

    #[tokio::test]
    async fn offered_segments_go_during_a_long_pass() {
        let s = setup();
        for n in 0..300 {
            segment(
                &s.rec,
                "2026-12-30",
                &format!("20261230T10{:02}{:02}.000Z.mp4", n / 60, n % 60),
            );
        }
        s.target
            .delay_ms
            .store(10, std::sync::atomic::Ordering::Relaxed);
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        let mut rx = h.status();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !rx.borrow_and_update().running {
                rx.changed().await.expect("status");
            }
        })
        .await
        .expect("running");
        // The listing of the pass is made: it cannot see the new segment.
        tokio::time::timeout(Duration::from_secs(5), async {
            while s
                .target
                .order
                .lock()
                .expect("lock")
                .iter()
                .filter(|p| p.contains("/videos/"))
                .count()
                < 2
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("sending");
        let fresh = segment(&s.rec, "2026-12-31", "20261231T235900.000Z.mp4");
        assert!(h.offer_segment("jardin", fresh, 8));
        passes(&h, 1).await;
        let order: Vec<String> = s
            .target
            .order
            .lock()
            .expect("lock")
            .iter()
            .filter(|p| p.contains("/videos/"))
            .cloned()
            .collect();
        let at = order
            .iter()
            .position(|p| p.ends_with("20261231T235900.000Z.mp4"))
            .expect("sent");
        assert!(at < 299, "sent among the catch-up, not after it: {at}");
    }

    /// Remote writes of paths ending with `end`.
    fn puts_of(s: &Setup, end: &str) -> Vec<usize> {
        s.target
            .order
            .lock()
            .expect("lock")
            .iter()
            .enumerate()
            .filter(|(_, p)| p.ends_with(end))
            .map(|(i, _)| i)
            .collect()
    }

    #[tokio::test]
    async fn offered_segments_go_while_the_pictures_are_sent() {
        let s = setup();
        let thumbs = s.rec.parent().expect("dir").join("thumbs");
        std::fs::create_dir_all(thumbs.join("jardin")).expect("mkdir");
        for n in 0..200 {
            std::fs::write(thumbs.join(format!("jardin/{n}.jpg")), b"jpeg").expect("write");
        }
        *s.sources.images.lock().expect("lock") = vec![("thumbnails".to_owned(), thumbs)];
        s.target
            .delay_ms
            .store(10, std::sync::atomic::Ordering::Relaxed);
        let both = BackupContents {
            images: true,
            ..VIDEOS
        };
        let (h, _c) = start(&s, job(BackupMode::Instant, both, BackupRetention::Follow));
        // The pass is sending the pictures (the catch-up had nothing).
        tokio::time::timeout(Duration::from_secs(5), async {
            while s
                .target
                .order
                .lock()
                .expect("lock")
                .iter()
                .filter(|p| p.contains("/thumbnails/"))
                .count()
                < 2
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("sending the pictures");
        let fresh = segment(&s.rec, "2026-12-31", "20261231T235900.000Z.mp4");
        assert!(h.offer_segment("jardin", fresh, 8));
        passes(&h, 1).await;
        let order = s.target.order.lock().expect("lock").clone();
        let at = order
            .iter()
            .position(|p| p.ends_with("20261231T235900.000Z.mp4"))
            .expect("sent");
        let last_picture = order
            .iter()
            .rposition(|p| p.contains("/thumbnails/"))
            .expect("pictures");
        assert!(
            at < last_picture,
            "sent while the pictures go, not after them: {at} / {last_picture}"
        );
    }

    #[tokio::test]
    async fn a_segment_is_never_sent_twice_at_once() {
        let s = setup();
        let seg = segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        s.target
            .delay_ms
            .store(300, std::sync::atomic::Ordering::Relaxed);
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, VIDEOS, BackupRetention::Follow),
        );
        // Offered while the catch-up of the first pass takes it too.
        assert!(h.offer_segment("jardin", seg, 8));
        passes(&h, 1).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(puts_of(&s, "20261231T101500.000Z.mp4").len(), 1);
    }

    #[tokio::test]
    async fn a_full_queue_is_told() {
        let s = setup();
        let h = JobHandle::spawn(
            spec(job(BackupMode::Instant, VIDEOS, BackupRetention::Follow)),
            Arc::new(Hanging),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        let mut refused = 0;
        for n in 0..SEGMENT_QUEUE + 10 {
            let name = format!("20261231T10{:02}{:02}.000Z.mp4", n / 60, n % 60);
            let p = segment(&s.rec, "2026-12-31", &name);
            if !h.offer_segment("jardin", p, 8) {
                refused += 1;
            }
        }
        assert!(refused > 0);
        let entries = h.activity().snapshot(0).entries;
        let told: Vec<_> = entries
            .iter()
            .filter(|e| e.kind == EntryKind::Failed)
            .collect();
        assert_eq!(told.len(), 1, "told once, not per segment: {entries:?}");
        // Every one still to send is counted, queued or left to the pass.
        let st = h.status().borrow().clone();
        assert_eq!(st.pending_files, SEGMENT_QUEUE as u64 + 10, "{st:?}");
        assert_eq!(st.pending_bytes, 8 * (SEGMENT_QUEUE as u64 + 10));
        assert!(st.videos_late_since_ms.is_some());
        h.stop().await;
    }

    #[tokio::test]
    async fn a_job_without_videos_counts_no_segment() {
        let s = setup();
        let (h, _c) = start(
            &s,
            job(BackupMode::Instant, IMAGES, BackupRetention::Follow),
        );
        let seg = segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        assert!(!h.offer_segment("jardin", seg, 8));
        let st = h.status().borrow().clone();
        assert_eq!((st.pending_files, st.videos_late_since_ms), (0, None));
    }

    #[tokio::test]
    async fn the_live_sender_tries_again_after_a_cut() {
        let s = setup();
        let down = Arc::new(AtomicBool::new(false));
        let flag = down.clone();
        let target = Arc::new(FolderTarget::new(
            s.dest.clone(),
            Arc::new(move || {
                flag.load(Ordering::SeqCst)
                    .then(|| "partage non monté".to_owned())
            }),
        ));
        let h = JobHandle::spawn(
            spec(job(BackupMode::Instant, VIDEOS, BackupRetention::Follow)),
            target,
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        down.store(true, Ordering::SeqCst);
        let cut = segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        assert!(h.offer_segment("jardin", cut, 8));
        let mut rx = h.status();
        tokio::time::timeout(Duration::from_secs(5), async {
            while rx.borrow_and_update().last_error.is_none() {
                rx.changed().await.expect("status");
            }
        })
        .await
        .expect("failure seen");
        // Back: the next segment goes without waiting for a pass.
        down.store(false, Ordering::SeqCst);
        tokio::time::sleep(LIVE_RETRY * 2).await;
        let back = segment(&s.rec, "2026-12-31", "20261231T101600.000Z.mp4");
        assert!(h.offer_segment("jardin", back, 8));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !remote(&s)
                .await
                .iter()
                .any(|p| p.ends_with("20261231T101600.000Z.mp4"))
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("sent after the cut");
        assert_eq!(
            h.status().borrow().passes,
            1,
            "by the live sender, not a pass"
        );
    }

    /// The beginning of an MP4 file, enough for the checks.
    const MP4: &[u8] = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2 rest of a segment";

    fn encrypted_spec(contents: BackupContents, key: &MasterKey) -> JobSpec {
        let mut config = job(BackupMode::Instant, contents, BackupRetention::Follow);
        config.encrypt = true;
        let mut sp = spec(config);
        sp.key = Some(key.clone());
        sp.passphrase = Some("une phrase".to_owned());
        sp
    }

    async fn verified(h: &JobHandle, done: impl Fn(&JobStatus) -> bool) -> JobStatus {
        let mut rx = h.status();
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let s = rx.borrow_and_update().clone();
                if done(&s) {
                    return s;
                }
                rx.changed().await.expect("status");
            }
        })
        .await
        .expect("checked in time")
    }

    #[tokio::test]
    async fn verification_finds_a_damaged_file() {
        let s = setup();
        let seg = segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        std::fs::write(&seg, MP4).expect("write");
        let key = MasterKey::generate().expect("key");
        let h = JobHandle::spawn(
            encrypted_spec(VIDEOS, &key),
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        // Checked after the first pass.
        let st = verified(&h, |s| s.last_verify_ms.is_some()).await;
        assert_eq!(st.verify_problem, None);
        let remote = s
            .dest
            .join("maison/videos/jardin/2026-12-31/20261231T101500.000Z.mp4.rnvr");
        let mut data = std::fs::read(&remote).expect("read");
        let last = data.len() - 20;
        data[last] ^= 0x40;
        std::fs::write(&remote, data).expect("write");
        h.verify_now();
        let st = verified(&h, |s| s.verify_problem.is_some()).await;
        assert!(
            st.verify_problem
                .as_deref()
                .is_some_and(|p| p.contains("20261231T101500.000Z.mp4")),
            "{st:?}"
        );
        // Kept: a new start shows it at once.
        h.stop().await;
        let h = JobHandle::spawn(
            encrypted_spec(VIDEOS, &key),
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        let st = verified(&h, |s| s.last_verify_ms.is_some()).await;
        assert!(st.verify_problem.is_some());
    }

    #[tokio::test]
    async fn the_recovery_code_alone_opens_the_configuration() {
        let s = setup();
        let key = MasterKey::generate().expect("key");
        let contents = BackupContents {
            config: true,
            ..VIDEOS
        };
        let h = JobHandle::spawn(
            encrypted_spec(contents, &key),
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        let text =
            std::fs::read_to_string(s.dest.join("maison/rustnvr-backup.json")).expect("manifest");
        assert!(!text.contains("une phrase"));
        let opened = crate::restore::open(
            s.target.as_ref(),
            None,
            crate::restore::Access::RecoveryCode(key.recovery_code()),
        )
        .await
        .expect("open");
        assert_eq!(opened.origin, "maison");
        assert_eq!(opened.passphrase.as_deref(), Some("une phrase"));
        let cat = crate::restore::catalog(s.target.as_ref(), &opened)
            .await
            .expect("catalog");
        assert_eq!(cat.configs.len(), 1);
        assert!(cat.configs[0].at_ms.is_some());
        // Another key does not open it.
        let other = MasterKey::generate().expect("key");
        assert!(
            crate::restore::open(
                s.target.as_ref(),
                Some("maison"),
                crate::restore::Access::RecoveryCode(other.recovery_code()),
            )
            .await
            .is_err()
        );
        assert!(
            crate::restore::open(
                s.target.as_ref(),
                Some("maison"),
                crate::restore::Access::Passphrase("mauvaise".to_owned()),
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn a_file_of_a_previous_key_is_restored() {
        let s = setup();
        let seg = segment(&s.rec, "2026-12-31", "20261231T101500.000Z.mp4");
        std::fs::write(&seg, MP4).expect("write");
        let (k1, k2) = (
            MasterKey::generate().expect("key"),
            MasterKey::generate().expect("key"),
        );
        let h = JobHandle::spawn(
            encrypted_spec(VIDEOS, &k1),
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        h.stop().await;
        let h = JobHandle::spawn(
            encrypted_spec(VIDEOS, &k2),
            s.target.clone(),
            s.ledger.clone(),
            s.sources.clone(),
            CancellationToken::new(),
        )
        .expect("spawn");
        passes(&h, 1).await;
        let opened = crate::restore::open(
            s.target.as_ref(),
            Some("maison"),
            crate::restore::Access::Passphrase("une phrase".to_owned()),
        )
        .await
        .expect("open");
        assert_eq!(opened.keys.len(), 2);
        let cat = crate::restore::catalog(s.target.as_ref(), &opened)
            .await
            .expect("catalog");
        assert_eq!(cat.cameras.len(), 1);
        assert_eq!(cat.cameras[0].days[0].files, 1);
        let path = "maison/videos/jardin/2026-12-31/20261231T101500.000Z.mp4.rnvr";
        let to = s.rec.join("back.mp4");
        crate::restore::fetch(s.target.as_ref(), path, &opened.keys, &to)
            .await
            .expect("fetch");
        assert_eq!(std::fs::read(&to).expect("read"), MP4);
    }
}
