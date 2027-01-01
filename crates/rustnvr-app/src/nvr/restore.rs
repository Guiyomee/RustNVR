//! Restoring from a backup, from the interface (no SSH, a new installation
//! too once its administrator exists): a backup is opened (a job, or a
//! target described with the passphrase or the recovery code), then the
//! configuration, the database, recordings and pictures chosen are written
//! back by one task in the background.
//!
//! The database is not replaced while the server runs: it is written to
//! [`RESTORED_DB`], checked, and takes the place of the current one at the
//! next start ([`apply_restored_database`]).

use super::{Shared, backup_jobs, backups, index};
use rustnvr_api::{
    BackupPreview, BackupRestored, ControlError, RestoreCamera, RestoreCatalog, RestoreDay,
    RestoreFile, RestoreImages, RestoreOpenInput, RestoreProgress, RestoreRunInput, RestoreState,
};
use rustnvr_backup::restore::{self as engine, Access, Catalog, Opened};
use rustnvr_backup::{MasterKey, Target};
use rustnvr_core::CameraId;
use rustnvr_storage::Database;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// The database restored, used from the next start (in the data folder).
pub(super) const RESTORED_DB: &str = "rustnvr.db.restore";

/// Removes a staged restored database together with its -wal/-shm.
fn remove_staged(staged: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(with_suffix(staged, suffix));
    }
}
/// Periods protected by restores, made again in a restored database at the
/// next start (it does not have them).
const RESTORED_PROTECT: &str = "rustnvr.db.restore-protect.json";
/// An open backup is forgotten after this long without use.
const IDLE: Duration = Duration::from_secs(3_600);
/// Longest wait for a target to open.
const OPEN_TIMEOUT: Duration = Duration::from_secs(120);
/// Errors listed at most.
const MAX_ERRORS: usize = 50;
/// Largest configuration backup read (they weigh a few kilobytes).
const MAX_CONFIG: u64 = 4 * 1024 * 1024;
const DAY_MS: i64 = 86_400_000;

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The open backup.
struct Session {
    generation: u64,
    target: Arc<dyn Target>,
    opened: Opened,
    catalog: Catalog,
    used: Instant,
    run: Option<Run>,
}

/// A restore started.
struct Run {
    cancel: CancellationToken,
    progress: Arc<std::sync::Mutex<RestoreProgress>>,
}

impl Run {
    fn progress(&self) -> RestoreProgress {
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn running(&self) -> bool {
        self.progress().running
    }
}

/// The restore session (one at a time).
#[derive(Default)]
pub(super) struct Restores {
    session: tokio::sync::Mutex<Option<Session>>,
}

fn invalid(e: impl std::fmt::Display) -> ControlError {
    ControlError::Invalid(e.to_string())
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn state_of(session: Option<&Session>) -> RestoreState {
    RestoreState {
        open: session.is_some(),
        origin: session.map(|s| s.opened.origin.clone()),
        progress: session.and_then(|s| s.run.as_ref().map(Run::progress)),
    }
}

/// Opens a backup: a job of this installation, or a target described.
pub(super) async fn open(
    shared: &Arc<Shared>,
    input: RestoreOpenInput,
) -> Result<RestoreCatalog, ControlError> {
    if shared
        .restores
        .session
        .lock()
        .await
        .as_ref()
        .and_then(|s| s.run.as_ref())
        .is_some_and(Run::running)
    {
        return Err(invalid("une restauration est en cours"));
    }
    let settings = shared.backup_jobs.settings();
    let (target, origin, access) = match (input.job, input.target) {
        (Some(id), _) => {
            let job = settings
                .jobs
                .iter()
                .find(|j| j.id == id)
                .ok_or_else(|| ControlError::NotFound(format!("aucune sauvegarde « {id} »")))?;
            let target = backup_jobs::target_for(shared, &job.target, &settings.origin)
                .await
                .map_err(ControlError::Invalid)?;
            let key = settings
                .master_key
                .as_deref()
                .and_then(|k| MasterKey::from_text(k).ok());
            let access = match (key, settings.passphrase.clone()) {
                (Some(key), passphrase) => Access::Key { key, passphrase },
                (None, Some(p)) => Access::Passphrase(p),
                (None, None) => return Err(invalid("pas de phrase secrète enregistrée")),
            };
            (target, Some(settings.origin.clone()), access)
        }
        (None, Some(target)) => {
            let origin = input
                .origin
                .map(|o| o.trim().to_owned())
                .filter(|o| !o.is_empty());
            if let Some(o) = &origin
                && CameraId::new(o.as_str()).is_err()
            {
                return Err(invalid(
                    "nom de l'installation : lettres minuscules, chiffres, _ et - seulement",
                ));
            }
            // Another RustNVR keeps one origin per code: its files are read
            // under any local name.
            let local = origin.clone().unwrap_or_else(|| settings.origin.clone());
            let origin = match &target {
                rustnvr_core::config::BackupTargetConfig::Rustnvr { .. } => Some(local.clone()),
                _ => origin,
            };
            let target = backup_jobs::target_for(shared, &target, &local)
                .await
                .map_err(ControlError::Invalid)?;
            let access = match (
                input.passphrase.filter(|p| !p.is_empty()),
                input.recovery_code.filter(|c| !c.trim().is_empty()),
            ) {
                (Some(p), _) => Access::Passphrase(p),
                (None, Some(c)) => Access::RecoveryCode(c),
                (None, None) => {
                    return Err(invalid("donnez la phrase secrète ou la clé de secours"));
                }
            };
            (target, origin, access)
        }
        (None, None) => return Err(invalid("quelle sauvegarde ouvrir ?")),
    };
    let opening = async {
        let opened = engine::open(target.as_ref(), origin.as_deref(), access).await?;
        let catalog = engine::catalog(target.as_ref(), &opened).await?;
        Ok::<_, rustnvr_backup::TargetError>((opened, catalog))
    };
    let (opened, catalog) = tokio::time::timeout(OPEN_TIMEOUT, opening)
        .await
        .map_err(|_| invalid("pas de réponse en 120 s"))?
        .map_err(|e| invalid(e.message))?;
    if opened.keys.is_empty() && catalog.entries.iter().any(|e| e.path.ends_with(".rnvr")) {
        return Err(invalid("phrase secrète ou clé de secours nécessaire"));
    }
    let here: Vec<String> = shared
        .state
        .lock()
        .await
        .configs
        .iter()
        .map(|c| c.id.to_string())
        .collect();
    let file = |f: &engine::StoredFile| RestoreFile {
        path: f.path.clone(),
        at_ms: f.at_ms,
        bytes: f.bytes,
    };
    let dto = RestoreCatalog {
        origin: opened.origin.clone(),
        rustnvr: opened.rustnvr.clone(),
        created_ms: opened.created_ms,
        configs: catalog.configs.iter().map(file).collect(),
        databases: catalog.databases.iter().map(file).collect(),
        cameras: catalog
            .cameras
            .iter()
            .map(|c| RestoreCamera {
                id: c.id.clone(),
                name: c.name.clone(),
                here: here.contains(&c.id),
                days: c
                    .days
                    .iter()
                    .map(|d| RestoreDay {
                        day: d.day.clone(),
                        files: d.files,
                        bytes: d.bytes,
                    })
                    .collect(),
            })
            .collect(),
        images: RestoreImages {
            thumbnails: catalog.thumbnails,
            timelapses: catalog.timelapses,
        },
        has_passphrase: opened.passphrase.is_some(),
    };
    info!(
        origin = %opened.origin,
        files = catalog.entries.len(),
        "backup opened for a restore"
    );
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    {
        let mut session = shared.restores.session.lock().await;
        if session
            .as_ref()
            .and_then(|s| s.run.as_ref())
            .is_some_and(Run::running)
        {
            return Err(invalid("une restauration est en cours"));
        }
        *session = Some(Session {
            generation,
            target,
            opened,
            catalog,
            used: Instant::now(),
            run: None,
        });
    }
    tokio::spawn(expire(Arc::downgrade(shared), generation));
    Ok(dto)
}

/// Forgets session `generation` once unused for [`IDLE`].
async fn expire(shared: Weak<Shared>, generation: u64) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let mut session = shared.restores.session.lock().await;
        match session.as_ref() {
            Some(s) if s.generation == generation => {
                let busy = s.run.as_ref().is_some_and(Run::running);
                if !busy && s.used.elapsed() >= IDLE {
                    *session = None;
                    info!("backup opened for a restore closed (unused)");
                    return;
                }
            }
            _ => return,
        }
    }
}

/// Configuration `path` of the open backup, and its passphrase.
async fn config_of(shared: &Shared, path: &str) -> Result<(Vec<u8>, String), ControlError> {
    let (target, passphrase) = {
        let mut session = shared.restores.session.lock().await;
        let s = session
            .as_mut()
            .ok_or_else(|| invalid("aucune sauvegarde ouverte"))?;
        s.used = Instant::now();
        let file = s
            .catalog
            .configs
            .iter()
            .find(|c| c.path == path)
            .ok_or_else(|| ControlError::NotFound(format!("aucune configuration « {path} »")))?;
        if file.bytes > MAX_CONFIG {
            return Err(invalid("fichier trop gros pour une configuration"));
        }
        (s.target.clone(), s.opened.passphrase.clone())
    };
    let passphrase = passphrase.ok_or_else(|| {
        invalid("phrase secrète inconnue : ouvrez la sauvegarde avec la phrase secrète")
    })?;
    let body = target.get(path).await.map_err(|e| invalid(e.message))?;
    let data = rustnvr_backup::target::read_body(body)
        .await
        .map_err(|e| invalid(format!("lecture impossible : {e}")))?;
    Ok((data, passphrase))
}

/// What restoring configuration `path` would do.
pub(super) async fn config_inspect(
    shared: &Shared,
    path: &str,
) -> Result<BackupPreview, ControlError> {
    let (data, passphrase) = config_of(shared, path).await?;
    backups::inspect(shared, data, passphrase).await
}

/// Restores files `files` of configuration `path` (from the next start).
pub(super) async fn config_apply(
    shared: &Shared,
    path: &str,
    files: Vec<String>,
    motion: bool,
) -> Result<BackupRestored, ControlError> {
    let (data, passphrase) = config_of(shared, path).await?;
    backups::restore(shared, data, passphrase, files, motion).await
}

/// What a file restored is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Database,
    /// A segment of camera `camera` (as restored) starting at `start_ms`.
    Video {
        camera: String,
        start_ms: i64,
    },
    Image,
}

/// One file to restore.
struct Item {
    remote: String,
    bytes: u64,
    to: PathBuf,
    kind: Kind,
}

fn day_ms(day: &str) -> Option<i64> {
    jiff::civil::Date::strptime("%Y-%m-%d", day)
        .ok()?
        .at(0, 0, 0, 0)
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .ok()
        .map(|z| z.timestamp().as_millisecond())
}

/// `rel` (from the target) as a relative path that stays where it is put.
fn safe_rel(rel: &str) -> Option<PathBuf> {
    rustnvr_backup::target::check_path(rel).ok()?;
    let p = PathBuf::from(engine::decoded_name(rel));
    p.components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then_some(p)
}

/// Where the recordings of `camera` go here: its recording destination (not
/// an outbox), else the local disk.
async fn recordings_root(shared: &Shared, camera: &str) -> PathBuf {
    let state = shared.state.lock().await;
    let outbox = |id: &str| {
        state
            .storage
            .destinations
            .iter()
            .any(|d| d.id == id && d.remote.is_some())
    };
    state
        .configs
        .iter()
        .find(|c| c.id.as_str() == camera)
        .and_then(|c| {
            c.record
                .destinations
                .iter()
                .find(|d| !outbox(d))
                .and_then(|d| state.storage.destination(d))
        })
        .unwrap_or_else(|| state.storage.local())
        .root
}

/// The files `input` asks for, from the catalog.
async fn plan(
    shared: &Shared,
    catalog: &Catalog,
    origin: &str,
    input: &RestoreRunInput,
) -> Result<Vec<Item>, ControlError> {
    let mut items = Vec::new();
    if let Some(path) = &input.database {
        let file = catalog
            .databases
            .iter()
            .find(|d| &d.path == path)
            .ok_or_else(|| ControlError::NotFound(format!("aucune copie de la base « {path} »")))?;
        items.push(Item {
            remote: file.path.clone(),
            bytes: file.bytes,
            to: shared.data_dir.join(RESTORED_DB),
            kind: Kind::Database,
        });
    }
    let prefix = format!("{origin}/");
    for v in &input.videos {
        let to_camera = v.to.clone().unwrap_or_else(|| v.camera.clone());
        if CameraId::new(v.camera.as_str()).is_err() || CameraId::new(to_camera.as_str()).is_err() {
            return Err(invalid(
                "caméra : lettres minuscules, chiffres, _ et - seulement",
            ));
        }
        let (Some(from), Some(to)) = (day_ms(&v.from_day), day_ms(&v.to_day)) else {
            return Err(invalid("jours au format AAAA-MM-JJ"));
        };
        if from > to {
            return Err(invalid("le premier jour est après le dernier"));
        }
        let root = recordings_root(shared, &to_camera).await;
        for e in &catalog.entries {
            let Some(rel) = e.path.strip_prefix(&prefix) else {
                continue;
            };
            let Some((camera, day, file, start_ms)) =
                rustnvr_backup::engine::paths::parse_video_path(rel)
            else {
                continue;
            };
            if camera != v.camera
                || rel.ends_with(".part")
                || day.as_str() < v.from_day.as_str()
                || day.as_str() > v.to_day.as_str()
            {
                continue;
            }
            let Some(name) = safe_rel(&format!("{to_camera}/{day}/{file}")) else {
                continue;
            };
            items.push(Item {
                remote: e.path.clone(),
                bytes: e.bytes,
                to: root.join(name),
                kind: Kind::Video {
                    camera: to_camera.clone(),
                    start_ms,
                },
            });
        }
    }
    if input.images {
        let timelapses = super::timelapse::roots(shared);
        let local = shared.state.lock().await.storage.local().root;
        for e in &catalog.entries {
            let Some(rel) = e.path.strip_prefix(&prefix) else {
                continue;
            };
            if rel.ends_with(".part") {
                continue;
            }
            let to = if let Some(rest) = rel.strip_prefix("images/thumbnails/") {
                safe_rel(rest).map(|r| shared.data_dir.join("thumbnails").join(r))
            } else if let Some(rest) = rel.strip_prefix("images/timelapses-") {
                rest.split_once('/').and_then(|(id, rest)| {
                    let root = timelapses
                        .iter()
                        .find(|(d, _)| d == id)
                        .map_or_else(|| local.clone(), |(_, r)| r.clone());
                    safe_rel(rest).map(|r| root.join(rustnvr_api::timelapse::DIR).join(r))
                })
            } else {
                None
            };
            if let Some(to) = to {
                items.push(Item {
                    remote: e.path.clone(),
                    bytes: e.bytes,
                    to,
                    kind: Kind::Image,
                });
            }
        }
    }
    Ok(items)
}

/// Starts restoring what `input` asks for.
pub(super) async fn run(
    shared: &Arc<Shared>,
    input: RestoreRunInput,
) -> Result<RestoreState, ControlError> {
    if input.protect && !input.videos.is_empty() && shared.database.is_none() {
        return Err(invalid(
            "pas de base de données : décochez « protéger les vidéos restaurées »",
        ));
    }
    let mut session = shared.restores.session.lock().await;
    let s = session
        .as_mut()
        .ok_or_else(|| invalid("aucune sauvegarde ouverte"))?;
    if s.run.as_ref().is_some_and(Run::running) {
        return Err(invalid("une restauration est déjà en cours"));
    }
    let origin = s.opened.origin.clone();
    let (target, keys) = (s.target.clone(), s.opened.keys.clone());
    let items = plan(shared, &s.catalog, &origin, &input).await?;
    drop(session);
    if items.is_empty() {
        return Err(invalid("rien à restaurer dans ce choix"));
    }
    let progress = Arc::new(std::sync::Mutex::new(RestoreProgress {
        running: true,
        files_total: items.len() as u64,
        bytes_total: items.iter().map(|i| i.bytes).sum(),
        started_ms: now_ms(),
        ..Default::default()
    }));
    let cancel = CancellationToken::new();
    let mut session = shared.restores.session.lock().await;
    let s = session
        .as_mut()
        .ok_or_else(|| invalid("aucune sauvegarde ouverte"))?;
    if s.run.as_ref().is_some_and(Run::running) {
        return Err(invalid("une restauration est déjà en cours"));
    }
    s.run = Some(Run {
        cancel: cancel.clone(),
        progress: progress.clone(),
    });
    s.used = Instant::now();
    let state = state_of(Some(s));
    drop(session);
    info!(
        origin = %origin,
        files = items.len(),
        database = input.database.is_some(),
        "restore started"
    );
    let work = Work {
        shared: Arc::downgrade(shared),
        target,
        keys,
        progress,
        cancel,
        protect: input.protect,
        ranges: input
            .videos
            .iter()
            .filter_map(|v| {
                Some((
                    v.to.clone().unwrap_or_else(|| v.camera.clone()),
                    day_ms(&v.to_day)? + DAY_MS,
                ))
            })
            .collect(),
    };
    tokio::spawn(work.run(items));
    Ok(state)
}

/// The task of a restore.
struct Work {
    shared: Weak<Shared>,
    target: Arc<dyn Target>,
    keys: Vec<MasterKey>,
    progress: Arc<std::sync::Mutex<RestoreProgress>>,
    cancel: CancellationToken,
    protect: bool,
    /// Camera restored, end of its last day.
    ranges: Vec<(String, i64)>,
}

impl Work {
    fn update(&self, f: impl FnOnce(&mut RestoreProgress)) {
        f(&mut self.progress.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn error(&self, what: &str, why: &str) {
        self.update(|p| {
            if p.errors.len() < MAX_ERRORS {
                p.errors.push(format!("{what} : {why}"));
            } else {
                p.more_errors += 1;
            }
        });
    }

    async fn run(self, items: Vec<Item>) {
        // Per camera restored: the first segment there.
        let mut first: Vec<(String, i64)> = Vec::new();
        let mut videos = false;
        for item in items {
            if self.cancel.is_cancelled() {
                self.update(|p| p.cancelled = true);
                break;
            }
            let shown = item
                .remote
                .split_once('/')
                .map_or(item.remote.as_str(), |(_, r)| r)
                .to_owned();
            self.update(|p| p.current = Some(shown.clone()));
            let there = item.kind != Kind::Database
                && tokio::fs::try_exists(&item.to).await.unwrap_or(false);
            let result = if there {
                self.update(|p| p.skipped += 1);
                Ok(())
            } else {
                tokio::select! {
                    r = self.restore(&item) => r,
                    () = self.cancel.cancelled() => {
                        self.update(|p| p.cancelled = true);
                        break;
                    }
                }
            };
            match result {
                Ok(()) => {
                    if let Kind::Video { camera, start_ms } = &item.kind {
                        videos = true;
                        match first.iter_mut().find(|(c, _)| c == camera) {
                            Some((_, s)) => *s = (*s).min(*start_ms),
                            None => first.push((camera.clone(), *start_ms)),
                        }
                    }
                }
                Err(e) => {
                    warn!(file = %shown, error = %e, "file not restored");
                    self.error(&shown, &e);
                }
            }
            self.update(|p| {
                p.files_done += 1;
                p.bytes_done += item.bytes;
            });
        }
        if let Some(shared) = self.shared.upgrade()
            && let Some(db) = &shared.database
        {
            if self.protect {
                let note = format!(
                    "Restaurée le {}",
                    jiff::ZonedDateTime::now().strftime("%d/%m/%Y")
                );
                let mut made = Vec::new();
                for (camera, start) in &first {
                    let end = self
                        .ranges
                        .iter()
                        .filter(|(c, _)| c == camera)
                        .map(|(_, e)| *e)
                        .max()
                        .unwrap_or(start + DAY_MS);
                    match db.protect(camera, *start, end, &note, now_ms()).await {
                        Ok(_) => made.push(Protection {
                            camera: camera.clone(),
                            start_ms: *start,
                            end_ms: end,
                            note: note.clone(),
                        }),
                        Err(e) => {
                            warn!(%camera, error = %e, "restored period not protected");
                            self.error(camera, &format!("période non protégée : {e}"));
                        }
                    }
                }
                if !made.is_empty() {
                    keep_protections(&shared.data_dir, made).await;
                }
            }
            if videos {
                index::reconcile(&shared, db).await;
            }
        }
        let p = {
            let mut p = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            p.running = false;
            p.current = None;
            p.finished_ms = Some(now_ms());
            p.clone()
        };
        info!(
            files = p.files_done,
            skipped = p.skipped,
            errors = p.errors.len() as u64 + p.more_errors,
            cancelled = p.cancelled,
            "restore finished"
        );
    }

    async fn restore(&self, item: &Item) -> Result<(), String> {
        match item.kind {
            Kind::Database => self.database(item).await,
            _ => engine::fetch(self.target.as_ref(), &item.remote, &self.keys, &item.to)
                .await
                .map(|_| ())
                .map_err(|e| e.message),
        }
    }

    /// The database: read, checked on a copy, then put in [`RESTORED_DB`].
    async fn database(&self, item: &Item) -> Result<(), String> {
        let download = with_suffix(&item.to, ".download");
        let copy = with_suffix(&item.to, ".check");
        engine::fetch(self.target.as_ref(), &item.remote, &self.keys, &download)
            .await
            .map_err(|e| e.message)?;
        let (d, c) = (download.clone(), copy.clone());
        let prepared = tokio::task::spawn_blocking(move || -> Result<(), String> {
            use std::io::Read as _;
            let mut head = [0u8; 16];
            std::fs::File::open(&d)
                .and_then(|mut f| f.read_exact(&mut head))
                .map_err(|e| format!("lecture impossible : {e}"))?;
            if &head != b"SQLite format 3\0" {
                return Err("ce n'est pas une base SQLite".to_owned());
            }
            remove_db_files(&c);
            std::fs::copy(&d, &c).map_err(|e| format!("copie impossible : {e}"))?;
            Ok(())
        })
        .await
        .map_err(|_| "vérification interrompue".to_owned())
        .and_then(|r| r);
        let checked = match prepared {
            Ok(()) => Database::check_file(&copy)
                .await
                .map_err(|e| format!("base abîmée : {e}")),
            Err(e) => Err(e),
        };
        let to = item.to.clone();
        let placed = tokio::task::spawn_blocking(move || {
            remove_db_files(&copy);
            match checked {
                Ok(()) => std::fs::rename(&download, &to)
                    .map_err(|e| format!("écriture impossible : {e}")),
                Err(e) => {
                    let _ = std::fs::remove_file(&download);
                    Err(e)
                }
            }
        })
        .await
        .map_err(|_| "écriture interrompue".to_owned())
        .and_then(|r| r);
        if placed.is_ok() {
            self.update(|p| p.database_ready = true);
            info!("restored database ready, used from the next start");
        }
        placed
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    PathBuf::from(p)
}

/// Removes a database file and its `-wal`, `-shm`.
fn remove_db_files(path: &Path) {
    for p in [
        path.to_path_buf(),
        with_suffix(path, "-wal"),
        with_suffix(path, "-shm"),
    ] {
        let _ = std::fs::remove_file(p);
    }
}

/// The open backup and the progress of its restore.
pub(super) async fn state(shared: &Shared) -> RestoreState {
    let session = shared.restores.session.lock().await;
    state_of(session.as_ref())
}

/// Stops the restore running.
pub(super) async fn cancel(shared: &Shared) -> RestoreState {
    let session = shared.restores.session.lock().await;
    if let Some(run) = session.as_ref().and_then(|s| s.run.as_ref()) {
        run.cancel.cancel();
    }
    state_of(session.as_ref())
}

/// Closes the open backup (a restore running is stopped).
pub(super) async fn close(shared: &Shared) -> RestoreState {
    let mut session = shared.restores.session.lock().await;
    if let Some(run) = session.as_ref().and_then(|s| s.run.as_ref()) {
        run.cancel.cancel();
    }
    *session = None;
    state_of(None)
}

/// A period protected by a restore.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Protection {
    camera: String,
    start_ms: i64,
    end_ms: i64,
    note: String,
}

/// Kept for a database restored before or after them, used at the next
/// start.
async fn keep_protections(data_dir: &Path, made: Vec<Protection>) {
    let file = data_dir.join(RESTORED_PROTECT);
    let written = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let mut all: Vec<Protection> = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        all.extend(made);
        let data = serde_json::to_vec(&all).map_err(std::io::Error::other)?;
        std::fs::write(&file, data)
    })
    .await;
    if !matches!(written, Ok(Ok(()))) {
        warn!("restored periods not kept for the restored database");
    }
}

/// Once the database is open at the start: when it was restored, the
/// sessions and the state of the backup jobs are forgotten and the periods
/// protected by restores made again; those are forgotten either way.
pub(super) async fn after_start(db: &Database, data_dir: &Path, restored: bool) {
    let file = data_dir.join(RESTORED_PROTECT);
    if restored {
        if let Err(e) = db.forget_after_restore().await {
            warn!(error = %e, "restored database: sessions and backup state not cleared");
        }
        let kept: Vec<Protection> = tokio::fs::read(&file)
            .await
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for p in kept {
            if let Err(e) = db
                .protect(&p.camera, p.start_ms, p.end_ms, &p.note, now_ms())
                .await
            {
                warn!(camera = %p.camera, error = %e, "restored period not protected again");
            }
        }
    }
    let _ = tokio::fs::remove_file(&file).await;
}

/// At the start, before the database is opened: a database restored takes
/// the place of the current one, kept as `rustnvr.db.before-restore-<time>`
/// (with its `-wal` and `-shm`). Returns whether it did.
pub(super) fn apply_restored_database(data_dir: &Path) -> bool {
    let restored = data_dir.join(RESTORED_DB);
    if !restored.is_file() {
        return false;
    }
    let current = data_dir.join("rustnvr.db");
    let stamp = jiff::ZonedDateTime::now()
        .strftime("%Y%m%d-%H%M%S")
        .to_string();
    let kept = data_dir.join(format!("rustnvr.db.before-restore-{stamp}"));

    // Stage the restored database (with its -wal/-shm) beside the current
    // one, then set it aside and swap atomically: there is never a moment
    // without a rustnvr.db.
    let staged = data_dir.join(format!("{RESTORED_DB}.staged-{stamp}"));
    let mut ok = true;
    for suffix in ["", "-wal", "-shm"] {
        let from = with_suffix(&restored, suffix);
        if from.exists()
            && let Err(e) = std::fs::rename(&from, with_suffix(&staged, suffix))
        {
            warn!(error = %e, "restored database not used: cannot stage it");
            ok = false;
        }
    }
    if !ok {
        remove_staged(&staged);
        return false;
    }
    // The current database kept by a second name (a hard link, or a copy):
    // `rustnvr.db` itself stays in place until the atomic rename.
    let unstage = |staged: &Path| {
        for s in ["", "-wal", "-shm"] {
            let _ = std::fs::rename(with_suffix(staged, s), with_suffix(&restored, s));
        }
    };
    let mut linked: Vec<PathBuf> = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let from = with_suffix(&current, suffix);
        if !from.exists() {
            continue;
        }
        let to = with_suffix(&kept, suffix);
        let done =
            std::fs::hard_link(&from, &to).or_else(|_| std::fs::copy(&from, &to).map(|_| ()));
        if let Err(e) = done {
            warn!(error = %e, "restored database not used: the current one cannot be kept");
            for l in &linked {
                let _ = std::fs::remove_file(l);
            }
            let _ = std::fs::remove_file(&to);
            unstage(&staged);
            return false;
        }
        linked.push(to);
    }
    // The sidecars of the current database would be read with the restored
    // one: removed (kept under the second name).
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(with_suffix(&current, suffix));
    }
    match std::fs::rename(&staged, &current) {
        Ok(()) => {
            for suffix in ["-wal", "-shm"] {
                let from = with_suffix(&staged, suffix);
                if from.exists() {
                    let _ = std::fs::rename(from, with_suffix(&current, suffix));
                }
            }
            info!(kept = %kept.display(), "restored database in use, the previous one kept");
            true
        }
        Err(e) => {
            warn!(error = %e, "restored database not used");
            // The current database is still in place: its sidecars back.
            for suffix in ["-wal", "-shm"] {
                let from = with_suffix(&kept, suffix);
                if from.exists() {
                    let _ =
                        std::fs::hard_link(&from, with_suffix(&current, suffix)).or_else(|_| {
                            std::fs::copy(&from, with_suffix(&current, suffix)).map(|_| ())
                        });
                }
            }
            unstage(&staged);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_paths_stay_inside() {
        assert_eq!(
            safe_rel("jardin/2026-12-31/a.mp4.rnvr"),
            Some(PathBuf::from("jardin/2026-12-31/a.mp4"))
        );
        assert_eq!(safe_rel("../etc/passwd"), None);
        assert_eq!(safe_rel("/etc/passwd"), None);
        assert_eq!(safe_rel("a/../../b"), None);
    }

    #[test]
    fn a_restored_database_takes_the_place_of_the_current_one() {
        let dir = tempfile::tempdir().expect("dir");
        let d = dir.path();
        assert!(!apply_restored_database(d));
        std::fs::write(d.join("rustnvr.db"), b"old").expect("write");
        std::fs::write(d.join("rustnvr.db-wal"), b"old wal").expect("write");
        std::fs::write(d.join("rustnvr.db-shm"), b"old shm").expect("write");
        std::fs::write(d.join(RESTORED_DB), b"new").expect("write");
        let wal = format!("{RESTORED_DB}-wal");
        let shm = format!("{RESTORED_DB}-shm");
        std::fs::write(d.join(&wal), b"new wal").expect("write");
        std::fs::write(d.join(&shm), b"new shm").expect("write");
        assert!(apply_restored_database(d));
        assert_eq!(std::fs::read(d.join("rustnvr.db")).expect("read"), b"new");
        assert_eq!(
            std::fs::read(d.join("rustnvr.db-wal")).expect("read"),
            b"new wal"
        );
        assert_eq!(
            std::fs::read(d.join("rustnvr.db-shm")).expect("read"),
            b"new shm"
        );
        assert!(!d.join(&wal).exists());
        assert!(!d.join(&shm).exists());
        assert!(!d.join(RESTORED_DB).exists());
        let kept: Vec<String> = std::fs::read_dir(d)
            .expect("dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("rustnvr.db.before-restore-"))
            .collect();
        assert_eq!(kept.len(), 3, "{kept:?}");
        let base = kept
            .iter()
            .find(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
            .expect("kept database");
        assert_eq!(std::fs::read(d.join(base)).expect("read"), b"old");
        assert_eq!(
            std::fs::read(d.join(format!("{base}-wal"))).expect("read"),
            b"old wal"
        );
        assert!(kept.iter().any(|n| n.ends_with("-wal")));
        assert!(kept.iter().any(|n| n.ends_with("-shm")));
    }

    #[test]
    fn a_restored_database_is_atomic() {
        let dir = tempfile::tempdir().expect("dir");
        let d = dir.path();
        std::fs::write(d.join("rustnvr.db"), b"old").expect("write");
        std::fs::write(d.join(RESTORED_DB), b"new").expect("write");
        std::fs::write(d.join("rustnvr.db-wal"), b"old wal").expect("write");
        assert!(apply_restored_database(d));
        assert_eq!(std::fs::read(d.join("rustnvr.db")).expect("read"), b"new");
        assert!(!d.join(RESTORED_DB).exists());
        // The old write-ahead log is not read with the restored database.
        assert!(!d.join("rustnvr.db-wal").exists());
        // No intermediate state leaves the folder without a database.
        assert!(d.join("rustnvr.db").exists());
    }

    #[test]
    fn a_restored_database_that_cannot_be_put_in_place_changes_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let d = dir.path();
        std::fs::write(d.join(RESTORED_DB), b"new").expect("write");
        // `rustnvr.db` is a folder: the rename onto it fails.
        std::fs::create_dir(d.join("rustnvr.db")).expect("mkdir");
        assert!(!apply_restored_database(d));
        assert!(d.join("rustnvr.db").is_dir());
        assert_eq!(std::fs::read(d.join(RESTORED_DB)).expect("read"), b"new");
    }
}
