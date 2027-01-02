//! The backup jobs of Paramètres → Sauvegarde: the engine of
//! `rustnvr-backup` given the recordings, pictures, database and
//! configuration of this NVR, and its events.
//!
//! The settings, passphrase and master key included, are in
//! [`MANAGED_BACKUP_JOBS_FILE`] next to the configuration file (owner only,
//! sealed with the program key when there is one); they are part of the
//! configuration backups.

use super::Shared;
use super::autobackup::FOLDER;
use super::backups;
use crate::backup::{MIN_PASSPHRASE, write_private_bytes};
use rustnvr_api::ControlError;
use rustnvr_backup::{
    CameraSource, FolderTarget, JobHandle, JobSpec, JobStatus, Ledger, MasterKey, ObjectTarget,
    RcloneTarget, RustnvrTarget, S3Settings, Sources, Target,
};
use rustnvr_core::config::{
    AutoBackupConfig, BackupContents, BackupJob, BackupJobsConfig, BackupMode, BackupRetention,
    BackupTargetConfig, Compression, MANAGED_BACKUP_FILE, MANAGED_BACKUP_JOBS_FILE,
};
use rustnvr_core::{NvrEvent, Secret};
use rustnvr_recorder::Destination;
use rustnvr_storage::Database;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// Identifier of the job taken over from the automatic backup.
const LEGACY_ID: &str = "config-auto";
/// How often the alerts are checked.
const ALERT_CHECK: Duration = Duration::from_secs(60);
/// Longest wait for a share to say whether it can be read.
const SHARE_TIMEOUT: Duration = Duration::from_secs(60);

/// A job started, or why it could not be.
struct Running {
    name: String,
    handle: Option<Arc<JobHandle>>,
    cancel: CancellationToken,
    started: Instant,
    /// Why it cannot start (target unknown…).
    failed: Option<String>,
    /// Why it is in alert (`None`: fine).
    alert: Option<String>,
    /// The kind of alert last published: a change of words (an error, a
    /// count) is not a new alert.
    alert_kind: Option<AlertKind>,
}

/// Why a job is in alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AlertKind {
    /// It cannot start.
    Failed,
    /// Deletions wait for a confirmation.
    Blocked,
    /// No successful pass for too long.
    Stale,
    /// Files read back were damaged or missing.
    Verify,
    /// Finished recordings wait too long to be sent.
    Late,
}

/// A finished recording waiting this long puts the job in alert.
const LATE_ALERT_MS: i64 = 30 * 60_000;

/// Why finished recordings waiting since `since_ms` put a job in alert at
/// `now_ms` (`why`: the last error).
fn late_alert(since_ms: Option<i64>, now_ms: i64, why: Option<&str>) -> Option<String> {
    let since = since_ms?;
    (now_ms - since > LATE_ALERT_MS).then(|| {
        let why = why.map(|e| format!(" ({e})")).unwrap_or_else(|| {
            " (la connexion ne suit pas l'enregistrement, ou la destination ne répond pas)"
                .to_owned()
        });
        format!(
            "des vidéos attendent d'être sauvegardées depuis plus de {} min{why}",
            LATE_ALERT_MS / 60_000
        )
    })
}

/// Settings and running jobs.
pub(super) struct BackupJobs {
    settings: std::sync::Mutex<BackupJobsConfig>,
    running: std::sync::Mutex<HashMap<String, Running>>,
    /// Settings changed: the jobs restart.
    wake: tokio::sync::Notify,
}

fn settings_file(config_file: &Path) -> PathBuf {
    config_file.with_file_name(MANAGED_BACKUP_JOBS_FILE)
}

fn read_settings(path: &Path) -> Option<BackupJobsConfig> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = match rustnvr_core::sealed::open_text(&text, rustnvr_core::sealed::current()) {
        Ok(t) => t,
        Err(e) => {
            warn!(path = %path.display(), error = %e, "backups: settings unreadable, off");
            return None;
        }
    };
    match toml::from_str::<BackupJobsConfig>(&text) {
        Ok(s) => Some(s),
        // The error quotes the line, which may hold a secret: its place only.
        Err(e) => {
            let at = e
                .span()
                .map(|s| text[..s.start.min(text.len())].lines().count());
            warn!(path = %path.display(), line = ?at, "backups: settings unreadable, off");
            None
        }
    }
}

/// Writes the settings (sealed, owner only). Blocking.
fn write_settings(path: &Path, settings: &BackupJobsConfig) -> Result<(), String> {
    let body = toml::to_string(settings).map_err(|e| e.to_string())?;
    let body = rustnvr_core::sealed::seal_current(body)?;
    let text = format!(
        "# Sauvegardes choisies dans l'interface web de RustNVR (fichier géré\n\
         # automatiquement, à garder privé : il contient la phrase secrète et la\n\
         # clé des sauvegardes).\n\n{body}"
    );
    write_private_bytes(path, text.as_bytes())
        .map_err(|e| format!("{MANAGED_BACKUP_JOBS_FILE} : {e}"))
}

/// The job doing what the automatic backup of the configuration did.
fn legacy_job(auto: &AutoBackupConfig) -> BackupJob {
    BackupJob {
        id: LEGACY_ID.to_owned(),
        name: "Configuration (automatique)".to_owned(),
        enabled: true,
        target: BackupTargetConfig::Folder {
            destination: auto.destination.clone(),
        },
        contents: BackupContents {
            config: true,
            database: false,
            videos: false,
            images: false,
        },
        cameras: None,
        only_events: false,
        mode: BackupMode::Instant,
        schedule: None,
        retention: BackupRetention::Forever,
        max_size_gb: None,
        compression: Compression::Off,
        // The configuration is sealed by the passphrase already.
        encrypt: false,
        max_kbps: None,
        keep_configs: auto.keep.max(1),
        config_every_days: Some(auto.every_days.clamp(1, 30)),
        keep_databases: 14,
        database_every_hours: 24,
        alert_after_hours: (auto.every_days.clamp(1, 30) * 24 + 24).min(720),
        verify_every_days: 7,
        legacy: true,
    }
}

/// When there are no backup jobs yet and the automatic backup of the
/// configuration is on: a job takes it over (same folder, same names), and
/// the automatic backup is switched off. Blocking.
fn migrate_legacy(config_file: &Path) -> Option<BackupJobsConfig> {
    let jobs_file = settings_file(config_file);
    if jobs_file.exists() {
        return None;
    }
    let auto_file = config_file.with_file_name(MANAGED_BACKUP_FILE);
    let text = std::fs::read_to_string(&auto_file).ok()?;
    let text = rustnvr_core::sealed::open_text(&text, rustnvr_core::sealed::current()).ok()?;
    let mut auto: AutoBackupConfig = toml::from_str(&text).ok()?;
    if !auto.enabled || auto.destination.is_empty() {
        return None;
    }
    let settings = BackupJobsConfig {
        installation: new_installation_id().ok(),
        passphrase: auto.passphrase.clone(),
        jobs: vec![legacy_job(&auto)],
        ..BackupJobsConfig::default()
    };
    if let Err(e) = write_settings(&jobs_file, &settings) {
        warn!(error = %e, "backups: automatic backup not taken over");
        return None;
    }
    auto.enabled = false;
    let body = toml::to_string(&auto).ok()?;
    let body = rustnvr_core::sealed::seal_current(body).ok()?;
    let text = format!(
        "# Sauvegardes automatiques choisies dans l'interface web de RustNVR (fichier\n\
         # géré automatiquement, à garder privé : il contient la phrase secrète).\n\
         # Reprises par les sauvegardes (backups.ui.toml).\n\n{body}"
    );
    if let Err(e) = write_private_bytes(&auto_file, text.as_bytes()) {
        warn!(error = %e, "backups: automatic backup still on");
    }
    info!("automatic backup of the configuration taken over by a backup job");
    Some(settings)
}

/// For each camera, the first destination that keeps its segments (not an
/// S3/SFTP outbox); the cameras without one cannot be backed up.
fn pick_sources(
    cameras: &[(String, Vec<String>)],
    is_outbox: impl Fn(&str) -> bool,
) -> (Vec<(String, String)>, Vec<String>) {
    let mut picked = Vec::new();
    let mut unbackable = Vec::new();
    for (camera, destinations) in cameras {
        match destinations.iter().find(|d| !is_outbox(d)) {
            Some(d) => picked.push((camera.clone(), d.clone())),
            None => unbackable.push(camera.clone()),
        }
    }
    (picked, unbackable)
}

impl BackupJobs {
    /// With the settings next to `config_file` (taking the automatic
    /// backup over when needed).
    pub(super) fn load(config_file: Option<&Path>) -> Self {
        let mut settings = config_file
            .and_then(|f| migrate_legacy(f).or_else(|| read_settings(&settings_file(f))))
            .unwrap_or_default();
        // Settings written before the installations had an identifier: one
        // is given, and kept.
        if settings.installation.is_none()
            && let Some(f) = config_file
            && settings_file(f).exists()
        {
            settings.installation = new_installation_id().ok();
            if let Err(e) = write_settings(&settings_file(f), &settings) {
                warn!(error = %e, "backups: identifier of the installation not kept");
            }
        }
        Self {
            settings: std::sync::Mutex::new(settings),
            running: std::sync::Mutex::new(HashMap::new()),
            wake: tokio::sync::Notify::new(),
        }
    }

    /// The settings in effect.
    pub(super) fn settings(&self) -> BackupJobsConfig {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// A job took the automatic backup of the configuration over.
    pub(super) fn has_legacy(&self) -> bool {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .jobs
            .iter()
            .any(|j| j.legacy && j.enabled)
    }

    /// The state of each job, by identifier, and why it is in alert.
    pub(super) fn statuses(&self) -> HashMap<String, (JobStatus, Option<String>)> {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(id, r)| {
                let mut status = r
                    .handle
                    .as_ref()
                    .map(|h| h.status().borrow().clone())
                    .unwrap_or_default();
                if let Some(f) = &r.failed {
                    status.last_error = Some(f.clone());
                }
                (id.clone(), (status, r.alert.clone()))
            })
            .collect()
    }

    /// End of the last successful pass of any job.
    pub(super) fn last_success_ms(&self) -> Option<i64> {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter_map(|r| r.handle.as_ref()?.status().borrow().last_success_ms)
            .max()
    }

    /// The jobs in alert: name, why.
    pub(super) fn alerts(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter_map(|r| Some((r.name.clone(), r.alert.clone()?)))
            .collect();
        out.sort();
        out
    }

    /// A pass of every running job now; how many.
    pub(super) fn run_all(&self) -> usize {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let mut n = 0;
        for h in running.values().filter_map(|r| r.handle.as_ref()) {
            h.run_now();
            n += 1;
        }
        n
    }

    /// Whether a job is in alert.
    pub(super) fn problem(&self) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|r| r.alert.is_some())
    }

    fn with_handle(&self, id: &str, f: impl FnOnce(&JobHandle)) -> Result<(), ControlError> {
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let handle = running
            .get(id)
            .and_then(|r| r.handle.as_deref())
            .ok_or_else(|| {
                ControlError::NotFound(format!("aucune sauvegarde « {id} » en marche"))
            })?;
        f(handle);
        Ok(())
    }

    /// Stops every job and waits for them (a pass stops at once).
    async fn stop_all(&self) {
        let stopped: Vec<Running> = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, r)| r)
            .collect();
        for r in stopped {
            r.cancel.cancel();
            if let Some(h) = r.handle {
                h.stop().await;
            }
        }
    }

    /// The running jobs.
    fn handles(&self) -> Vec<Arc<JobHandle>> {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter_map(|r| r.handle.clone())
            .collect()
    }
}

/// What a job sent, in the database.
struct DbLedger {
    db: Database,
    job: String,
}

fn db_error(e: rustnvr_storage::DbError) -> String {
    format!("base : {e}")
}

impl Ledger for DbLedger {
    fn mark_sent(
        &self,
        path: &str,
        bytes: u64,
        start_ms: Option<i64>,
        sent_ms: i64,
    ) -> futures::future::BoxFuture<'_, Result<(), String>> {
        let path = path.to_owned();
        Box::pin(async move {
            self.db
                .backup_mark_sent(&self.job, &path, bytes, start_ms, sent_ms)
                .await
                .map_err(db_error)
        })
    }

    fn sent_under(
        &self,
        prefix: &str,
    ) -> futures::future::BoxFuture<'_, Result<HashMap<String, u64>, String>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            self.db
                .backup_sent_under(&self.job, &prefix)
                .await
                .map_err(db_error)
        })
    }

    fn sent_before(
        &self,
        prefix: &str,
        before_ms: i64,
    ) -> futures::future::BoxFuture<'_, Result<Vec<String>, String>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            self.db
                .backup_sent_before(&self.job, &prefix, before_ms)
                .await
                .map_err(db_error)
        })
    }

    fn sent_oldest(
        &self,
        prefix: &str,
        limit: u32,
    ) -> futures::future::BoxFuture<'_, Result<Vec<(String, u64)>, String>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            self.db
                .backup_sent_oldest(&self.job, &prefix, limit)
                .await
                .map_err(db_error)
        })
    }

    fn sent_since(
        &self,
        prefix: &str,
        since_ms: i64,
    ) -> futures::future::BoxFuture<'_, Result<u64, String>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            self.db
                .backup_sent_since(&self.job, &prefix, since_ms)
                .await
                .map_err(db_error)
        })
    }

    fn sent_size(&self, path: &str) -> futures::future::BoxFuture<'_, Result<Option<u64>, String>> {
        let path = path.to_owned();
        Box::pin(async move {
            self.db
                .backup_sent_size(&self.job, &path)
                .await
                .map_err(db_error)
        })
    }

    fn pending_count(&self, prefix: &str) -> futures::future::BoxFuture<'_, Result<u64, String>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            self.db
                .backup_pending_count(&self.job, &prefix)
                .await
                .map_err(db_error)
        })
    }

    fn add_deletes_any_suffix(
        &self,
        bases: &[String],
        since_ms: i64,
    ) -> futures::future::BoxFuture<'_, Result<(), String>> {
        let bases = bases.to_vec();
        Box::pin(async move {
            self.db
                .backup_add_deletes_any_suffix(&self.job, &bases, since_ms)
                .await
                .map_err(db_error)
        })
    }

    fn totals(&self, prefix: &str) -> futures::future::BoxFuture<'_, Result<(u64, u64), String>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            self.db
                .backup_totals(&self.job, &prefix)
                .await
                .map_err(db_error)
        })
    }

    fn add_deletes(
        &self,
        paths: &[String],
        since_ms: i64,
    ) -> futures::future::BoxFuture<'_, Result<(), String>> {
        let paths = paths.to_vec();
        Box::pin(async move {
            self.db
                .backup_add_deletes(&self.job, &paths, since_ms)
                .await
                .map_err(db_error)
        })
    }

    fn pending_deletes(
        &self,
        limit: u32,
    ) -> futures::future::BoxFuture<'_, Result<Vec<String>, String>> {
        Box::pin(async move {
            self.db
                .backup_pending_deletes(&self.job, limit)
                .await
                .map_err(db_error)
        })
    }

    fn deleted(&self, path: &str) -> futures::future::BoxFuture<'_, Result<(), String>> {
        let path = path.to_owned();
        Box::pin(async move {
            self.db
                .backup_deleted(&self.job, &path)
                .await
                .map_err(db_error)
        })
    }

    fn sample(
        &self,
        prefix: &str,
        n: u32,
    ) -> futures::future::BoxFuture<'_, Result<Vec<(String, u64)>, String>> {
        let prefix = prefix.to_owned();
        Box::pin(async move {
            self.db
                .backup_sample(&self.job, &prefix, n)
                .await
                .map_err(db_error)
        })
    }
}

/// This NVR, for the jobs.
struct AppSources {
    shared: Weak<Shared>,
    scratch: PathBuf,
    health: HealthCache,
}

/// How long the state of a destination is kept.
const HEALTH_TTL: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Health {
    checked: Option<(Instant, Option<String>)>,
    running: bool,
}

/// Whether the destinations can be read, checked at most every
/// [`HEALTH_TTL`] and one check at a time each: a hung share holds one
/// blocked thread, not one per segment.
#[derive(Clone, Default)]
struct HealthCache {
    inner: Arc<std::sync::Mutex<HashMap<String, Health>>>,
}

impl HealthCache {
    /// Why `dest` cannot be read now.
    async fn problem(&self, dest: &Destination) -> Option<String> {
        let d = dest.clone();
        self.problem_with(&dest.id, move || d.unavailable_reason())
            .await
    }

    /// Why destination `id` cannot be read, as `probe` (blocking) says.
    async fn problem_with(
        &self,
        id: &str,
        probe: impl FnOnce() -> Option<String> + Send + 'static,
    ) -> Option<String> {
        {
            let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let h = map.entry(id.to_owned()).or_default();
            match &h.checked {
                Some((at, p)) if at.elapsed() < HEALTH_TTL || h.running => return p.clone(),
                None if h.running => {
                    return Some("vérification du stockage en cours".to_owned());
                }
                _ => h.running = true,
            }
        }
        let inner = self.inner.clone();
        let key = id.to_owned();
        let check = tokio::task::spawn_blocking(move || {
            let p = probe();
            let mut map = inner.lock().unwrap_or_else(|e| e.into_inner());
            let h = map.entry(key).or_default();
            h.running = false;
            h.checked = Some((Instant::now(), p.clone()));
            p
        });
        match tokio::time::timeout(SHARE_TIMEOUT, check).await {
            Ok(Ok(problem)) => problem,
            Ok(Err(_)) => Some("vérification interrompue".to_owned()),
            Err(_) => Some(format!(
                "pas de réponse du stockage en {} s",
                SHARE_TIMEOUT.as_secs()
            )),
        }
    }
}

impl AppSources {
    /// Sources and cameras that cannot be backed up.
    async fn pick(&self) -> (Vec<(String, Destination)>, Vec<String>) {
        let Some(shared) = self.shared.upgrade() else {
            return (Vec::new(), Vec::new());
        };
        let state = shared.state.lock().await;
        let cameras: Vec<(String, Vec<String>)> = state
            .configs
            .iter()
            .filter(|c| c.record.enabled)
            .map(|c| (c.id.to_string(), c.record.destinations.clone()))
            .collect();
        let outboxes: HashSet<&str> = state
            .storage
            .destinations
            .iter()
            .filter(|d| d.remote.is_some())
            .map(|d| d.id.as_str())
            .collect();
        let (picked, unbackable) = pick_sources(&cameras, |d| outboxes.contains(d));
        let picked = picked
            .into_iter()
            .filter_map(|(c, d)| Some((c, state.storage.destination(&d)?)))
            .collect();
        (picked, unbackable)
    }
}

impl Sources for AppSources {
    fn cameras(&self) -> futures::future::BoxFuture<'_, Vec<CameraSource>> {
        Box::pin(async move {
            let (picked, _) = self.pick().await;
            let mut problems: HashMap<String, Option<String>> = HashMap::new();
            let mut out = Vec::new();
            for (camera, dest) in picked {
                let problem = match problems.get(&dest.id) {
                    Some(p) => p.clone(),
                    None => {
                        let p = self.health.problem(&dest).await;
                        problems.insert(dest.id.clone(), p.clone());
                        p
                    }
                };
                out.push(CameraSource {
                    camera,
                    destination: dest.id.clone(),
                    root: dest.root.clone(),
                    problem,
                });
            }
            out
        })
    }

    fn unbackable(&self) -> futures::future::BoxFuture<'_, Vec<String>> {
        Box::pin(async move { self.pick().await.1 })
    }

    fn config_digest(&self) -> futures::future::BoxFuture<'_, Result<[u8; 32], String>> {
        Box::pin(async move {
            let shared = self.shared.upgrade().ok_or("arrêt en cours")?;
            backups::digest(&shared).await.map_err(|e| e.to_string())
        })
    }

    fn config_backup(&self) -> futures::future::BoxFuture<'_, Result<Vec<u8>, String>> {
        Box::pin(async move {
            let shared = self.shared.upgrade().ok_or("arrêt en cours")?;
            let passphrase = shared
                .backup_jobs
                .settings()
                .passphrase
                .ok_or("pas de phrase secrète enregistrée")?;
            backups::make(&shared, passphrase)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn database_snapshot(&self, to: PathBuf) -> futures::future::BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.shared.upgrade().ok_or("arrêt en cours")?;
            let db = shared.database.as_ref().ok_or("pas de base de données")?;
            db.snapshot_to(&to).await.map_err(db_error)
        })
    }

    fn image_roots(&self) -> Vec<(String, PathBuf)> {
        let Some(shared) = self.shared.upgrade() else {
            return Vec::new();
        };
        let mut roots = vec![("thumbnails".to_owned(), shared.data_dir.join("thumbnails"))];
        for (id, root) in super::timelapse::roots(&shared) {
            roots.push((
                format!("timelapses-{id}"),
                root.join(rustnvr_api::timelapse::DIR),
            ));
        }
        roots
    }

    fn images_keep_days(&self, kind: &str) -> Option<u32> {
        let shared = self.shared.upgrade()?;
        (kind == "thumbnails").then(|| shared.general().motion.events_retention_days)
    }

    fn camera_names(&self) -> futures::future::BoxFuture<'_, Vec<(String, String)>> {
        Box::pin(async move {
            let Some(shared) = self.shared.upgrade() else {
                return Vec::new();
            };
            let state = shared.state.lock().await;
            state
                .configs
                .iter()
                .map(|c| {
                    let id = c.id.to_string();
                    let name = c.name.clone().unwrap_or_else(|| id.clone());
                    (id, name)
                })
                .collect()
        })
    }

    fn events_of_day(
        &self,
        camera: &str,
        day: &str,
    ) -> futures::future::BoxFuture<'_, Option<Vec<u8>>> {
        let camera = camera.to_owned();
        let day = day.to_owned();
        Box::pin(async move {
            let shared = self.shared.upgrade()?;
            let db = shared.database.as_ref()?;
            let id = rustnvr_core::CameraId::new(camera).ok()?;
            let start = jiff::civil::Date::strptime("%Y-%m-%d", &day)
                .ok()?
                .at(0, 0, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .ok()?
                .timestamp()
                .as_millisecond();
            let end = start + 86_400_000;
            let events = db
                .events(&rustnvr_storage::EventFilter {
                    camera: Some(id),
                    from_ms: start,
                    to_ms: end,
                    limit: rustnvr_storage::MAX_EVENTS_PER_QUERY,
                    ..Default::default()
                })
                .await
                .ok()?;
            // Those that started this day, oldest first, finished only.
            let mut out = Vec::new();
            for e in events
                .iter()
                .rev()
                .filter(|e| e.start_ms >= start && e.end_ms.is_some())
            {
                // The name of a recognized person stays here: these files
                // reach another RustNVR as they are (the copies of the
                // database, encrypted, keep it).
                let mut e = e.clone();
                e.person = None;
                e.person_score = None;
                out.extend(serde_json::to_vec(&e).ok()?);
                out.push(b'\n');
            }
            Some(out)
        })
    }

    fn events_overlap(
        &self,
        camera: &str,
        start_ms: i64,
        end_ms: i64,
    ) -> futures::future::BoxFuture<'_, bool> {
        let camera = camera.to_owned();
        Box::pin(async move {
            let Some(shared) = self.shared.upgrade() else {
                return true;
            };
            let (Some(db), Ok(id)) = (&shared.database, rustnvr_core::CameraId::new(camera)) else {
                // Without a database, every segment is kept.
                return true;
            };
            let filter = rustnvr_storage::EventFilter {
                camera: Some(id),
                from_ms: start_ms,
                to_ms: end_ms.max(start_ms + 1),
                limit: 1,
                ..Default::default()
            };
            db.events(&filter).await.map_or(true, |e| !e.is_empty())
        })
    }

    fn scratch_dir(&self) -> PathBuf {
        self.scratch.clone()
    }

    fn open_config(
        &self,
        data: Vec<u8>,
        passphrase: String,
    ) -> futures::future::BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                crate::backup::open(&data, &passphrase)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|_| "vérification interrompue".to_owned())?
        })
    }
}

/// Where `job` writes.
async fn target_of(shared: &Shared, job: &BackupJob) -> Result<Arc<dyn Target>, String> {
    let origin = shared.backup_jobs.settings().origin;
    target_for(shared, &job.target, &origin).await
}

/// The target `target`; `origin`: the installation whose files are read or
/// written on another RustNVR.
pub(super) async fn target_for(
    shared: &Shared,
    target: &BackupTargetConfig,
    origin: &str,
) -> Result<Arc<dyn Target>, String> {
    match target {
        BackupTargetConfig::Folder { destination } => {
            let state = shared.state.lock().await;
            if state
                .storage
                .destinations
                .iter()
                .any(|d| &d.id == destination && d.remote.is_some())
            {
                return Err(
                    "destination distante (S3, SFTP) : son dossier n'est qu'une file d'envoi, choisissez un disque ou un partage"
                        .to_owned(),
                );
            }
            let dest = state
                .storage
                .destination(destination)
                .ok_or_else(|| format!("aucun stockage « {destination} »"))?;
            let root = dest.root.join(FOLDER);
            let check = Arc::new(move || dest.unavailable_reason());
            Ok(Arc::new(FolderTarget::new(root, check)))
        }
        BackupTargetConfig::S3(s) => {
            let settings = S3Settings {
                endpoint: s.endpoint.clone(),
                region: s.region.clone(),
                bucket: s.bucket.clone(),
                prefix: s.prefix.clone(),
                access_key_id: s.access_key_id.clone(),
                secret_access_key: s
                    .secret_access_key
                    .clone()
                    .unwrap_or_else(|| Secret::new("")),
            };
            Ok(Arc::new(
                ObjectTarget::s3(&settings).map_err(|e| e.message)?,
            ))
        }
        BackupTargetConfig::Rclone { remote, path } => {
            // Installed by hand since the start: found here too.
            let rclone = super::rclone::found_again(shared).await?;
            Ok(Arc::new(
                RcloneTarget::new(rclone, remote, path)
                    .await
                    .map_err(|e| e.message)?,
            ))
        }
        BackupTargetConfig::Rustnvr { url, token } => {
            let code = token
                .clone()
                .ok_or_else(|| "code de l'origine manquant".to_owned())?;
            Ok(Arc::new(
                RustnvrTarget::new(url, &code, origin).map_err(|e| e.message)?,
            ))
        }
    }
}

/// (Re)starts the enabled jobs.
async fn start_jobs(shared: &Arc<Shared>, cancel: &CancellationToken) {
    shared.backup_jobs.stop_all().await;
    let settings = shared.backup_jobs.settings();
    let key = settings
        .master_key
        .as_deref()
        .and_then(|k| MasterKey::from_text(k).ok());
    let scratch = shared.data_dir.join("backup-tmp");
    // One cache for every job: one check of a share at a time.
    let health = HealthCache::default();
    let mut running = HashMap::new();
    for job in settings.jobs.iter().filter(|j| j.enabled) {
        let job_cancel = cancel.child_token();
        let mut entry = Running {
            name: job.name.clone(),
            handle: None,
            cancel: job_cancel.clone(),
            started: Instant::now(),
            failed: None,
            alert: None,
            alert_kind: None,
        };
        let Some(db) = shared.database.clone() else {
            entry.failed = Some("pas de base de données".to_owned());
            running.insert(job.id.clone(), entry);
            continue;
        };
        match target_of(shared, job).await {
            Ok(target) => {
                let spec = JobSpec {
                    id: job.id.clone(),
                    origin: settings.origin.clone(),
                    config: job.clone(),
                    key: key.clone(),
                    passphrase: settings.passphrase.clone(),
                    installation: settings.installation.clone().unwrap_or_default(),
                };
                let ledger = Arc::new(DbLedger {
                    db,
                    job: job.id.clone(),
                });
                let sources = Arc::new(AppSources {
                    shared: Arc::downgrade(shared),
                    scratch: scratch.clone(),
                    health: health.clone(),
                });
                match JobHandle::spawn(spec, target, ledger, sources, job_cancel) {
                    Ok(h) => entry.handle = Some(Arc::new(h)),
                    Err(e) => entry.failed = Some(format!("démarrage impossible : {e}")),
                }
            }
            Err(e) => entry.failed = Some(e),
        }
        if let Some(f) = &entry.failed {
            warn!(job = %job.id, error = %f, "backup job not started");
        }
        running.insert(job.id.clone(), entry);
    }
    if !running.is_empty() {
        info!(jobs = running.len(), "backup jobs started");
    }
    *shared
        .backup_jobs
        .running
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = running;
}

/// Why a job is in alert now.
fn alert_of(r: &Running, job: Option<&BackupJob>) -> Option<(AlertKind, String)> {
    if let Some(f) = &r.failed {
        return Some((AlertKind::Failed, f.clone()));
    }
    let status = r.handle.as_ref()?.status().borrow().clone();
    if let Some(b) = status.deletes_blocked {
        return Some((AlertKind::Blocked, b));
    }
    if let Some(v) = status.verify_problem {
        return Some((AlertKind::Verify, format!("vérification : {v}")));
    }
    let hours = i64::from(job.map_or(24, |j| j.alert_after_hours));
    let window_ms = hours * 3_600_000;
    let now = jiff::Timestamp::now().as_millisecond();
    let stale = match status.last_success_ms {
        Some(t) => now - t > window_ms,
        None => r.started.elapsed() > Duration::from_millis(u64::try_from(window_ms).unwrap_or(0)),
    };
    if stale {
        let why = status
            .last_error
            .map(|e| format!(" ({e})"))
            .unwrap_or_default();
        return Some((
            AlertKind::Stale,
            format!("aucune sauvegarde réussie depuis {hours} h{why}"),
        ));
    }
    late_alert(
        status.videos_late_since_ms,
        now,
        status.last_error.as_deref(),
    )
    .map(|m| (AlertKind::Late, m))
}

/// Publishes the alerts that changed.
fn check_alerts(shared: &Shared) {
    let jobs = shared.backup_jobs.settings().jobs;
    let mut changed = Vec::new();
    {
        let mut running = shared
            .backup_jobs
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for (id, r) in running.iter_mut() {
            let alert = alert_of(r, jobs.iter().find(|j| &j.id == id));
            let kind = alert.as_ref().map(|a| a.0);
            r.alert = alert.map(|a| a.1);
            if kind != r.alert_kind {
                r.alert_kind = kind;
                changed.push((id.clone(), r.name.clone(), r.alert.clone()));
            }
        }
    }
    if let Some(api) = shared.api.get() {
        api.set_backup_problems(shared.backup_jobs.alerts());
    }
    for (job, name, problem) in changed {
        match &problem {
            Some(p) => warn!(%job, problem = %p, "backup in alert"),
            None => info!(%job, "backup back to normal"),
        }
        let _ = shared
            .engine
            .events
            .send(NvrEvent::BackupState { job, name, problem });
    }
}

/// Runs the jobs: restarts them when the settings change, gives them the
/// finished and deleted segments, checks the alerts.
pub(super) async fn run(shared: Arc<Shared>, cancel: CancellationToken) {
    let mut events = shared.engine.events.subscribe();
    loop {
        start_jobs(&shared, &cancel).await;
        let mut tick = tokio::time::interval(ALERT_CHECK);
        loop {
            tokio::select! {
                () = cancel.cancelled() => {
                    shared.backup_jobs.stop_all().await;
                    return;
                }
                () = shared.backup_jobs.wake.notified() => break,
                _ = tick.tick() => check_alerts(&shared),
                e = events.recv() => match e {
                    Ok(NvrEvent::SegmentFinished(info)) => {
                        let running = shared.backup_jobs.running.lock().unwrap_or_else(|e| e.into_inner());
                        for h in running.values().filter_map(|r| r.handle.as_ref()) {
                            h.offer_segment(info.camera.as_str(), info.path.clone(), info.bytes);
                        }
                    }
                    Ok(NvrEvent::SegmentsDeleted { destination, paths }) => {
                        // Out of the event loop: reading the sources may
                        // wait for a share, and a slow loop misses events.
                        for h in shared.backup_jobs.handles() {
                            let (destination, paths) = (destination.clone(), paths.clone());
                            tokio::spawn(async move {
                                h.retention_deleted(&destination, paths).await;
                            });
                        }
                    }
                    Err(RecvError::Lagged(n)) => {
                        // Deletions of the retention may be among them: the
                        // next full pass compares the ledger with the disk.
                        warn!(missed = n, "backups: events missed, everything compared again");
                        for h in shared.backup_jobs.handles() {
                            h.missed_events();
                        }
                    }
                    Ok(_) => {}
                    Err(RecvError::Closed) => return,
                },
            }
        }
    }
}

fn config_file(shared: &Shared) -> Result<PathBuf, ControlError> {
    shared.config_file.clone().ok_or_else(|| {
        ControlError::Internal("la configuration ne vient pas d'un fichier".to_owned())
    })
}

/// Checks and stores new settings, then restarts the jobs.
async fn store(shared: &Shared, settings: BackupJobsConfig) -> Result<(), ControlError> {
    let mut problems = settings.problems(MIN_PASSPHRASE);
    for job in &settings.jobs {
        if let BackupTargetConfig::Folder { destination } = &job.target
            && !destination.is_empty()
        {
            let state = shared.state.lock().await;
            let known = state.storage.destination(destination).is_some();
            let outbox = state
                .storage
                .destinations
                .iter()
                .any(|d| &d.id == destination && d.remote.is_some());
            drop(state);
            if !known {
                problems.push(format!(
                    "sauvegarde « {} » : aucun stockage « {destination} »",
                    job.name
                ));
            } else if outbox {
                problems.push(format!(
                    "sauvegarde « {} » : « {destination} » n'est qu'une file d'envoi (S3, SFTP), choisissez un disque ou un partage",
                    job.name
                ));
            }
        }
    }
    if !problems.is_empty() {
        return Err(ControlError::Invalid(problems.join("; ")));
    }
    let path = settings_file(&config_file(shared)?);
    let to_write = settings.clone();
    tokio::task::spawn_blocking(move || write_settings(&path, &to_write))
        .await
        .map_err(|_| ControlError::Internal("enregistrement interrompu".to_owned()))?
        .map_err(ControlError::Internal)?;
    info!(
        jobs = settings.jobs.len(),
        enabled = settings.jobs.iter().filter(|j| j.enabled).count(),
        "backup settings changed"
    );
    *shared
        .backup_jobs
        .settings
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = settings;
    shared.backup_jobs.wake.notify_one();
    Ok(())
}

/// A random identifier for this installation (hex).
fn new_installation_id() -> Result<String, ControlError> {
    use ring::rand::SecureRandom as _;
    let mut b = [0u8; 12];
    ring::rand::SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| ControlError::Internal("tirage aléatoire impossible".to_owned()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Stores the name of the installation and the passphrase (kept when
/// `passphrase` is `None` or empty); the master key is made the first
/// time.
pub(super) async fn set_settings(
    shared: &Shared,
    origin: String,
    passphrase: Option<String>,
) -> Result<(), ControlError> {
    let mut settings = shared.backup_jobs.settings();
    settings.origin = origin.trim().to_owned();
    if let Some(p) = passphrase.filter(|p| !p.is_empty()) {
        if p.chars().count() < MIN_PASSPHRASE {
            return Err(ControlError::Invalid(format!(
                "phrase secrète : {MIN_PASSPHRASE} caractères au moins"
            )));
        }
        settings.passphrase = Some(p);
    }
    if settings.installation.is_none() {
        settings.installation = Some(new_installation_id()?);
    }
    if settings.master_key.is_none() && settings.passphrase.is_some() {
        let key = MasterKey::generate().map_err(|e| ControlError::Internal(e.to_string()))?;
        settings.master_key = Some(key.to_text());
    }
    store(shared, settings).await
}

/// Adds a job (`id` `None`) or replaces job `id`. A secret left out (S3
/// key, code of another RustNVR) is kept only when it would go to the same
/// place ([`keep_secret`]).
pub(super) async fn save_job(
    shared: &Shared,
    id: Option<String>,
    mut job: BackupJob,
) -> Result<(), ControlError> {
    let mut settings = shared.backup_jobs.settings();
    let mut target_changed = None;
    match id {
        Some(id) => {
            let Some(old) = settings.jobs.iter_mut().find(|j| j.id == id) else {
                return Err(ControlError::NotFound(format!(
                    "aucune sauvegarde « {id} »"
                )));
            };
            keep_secret(&mut job.target, &old.target)?;
            job.id = id;
            job.legacy = old.legacy;
            if !same_place(&old.target, &job.target) {
                // Another target: what the ledger says was sent is not
                // there. Forgotten, rebuilt by the next full pass from what
                // the new target holds.
                target_changed = Some(job.id.clone());
            }
            *old = job;
        }
        None => {
            if settings.jobs.iter().any(|j| j.id == job.id) {
                return Err(ControlError::Invalid(format!(
                    "une sauvegarde « {} » existe déjà",
                    job.id
                )));
            }
            job.legacy = false;
            settings.jobs.push(job);
        }
    }
    if let Some(id) = target_changed
        && let Some(db) = &shared.database
    {
        // Stopped, so that nothing is written in its ledger after it is
        // forgotten; `store` starts the jobs again.
        shared.backup_jobs.stop_all().await;
        if let Err(e) = db.backup_forget_job(&id).await {
            warn!(job = %id, error = %e, "backup: ledger not cleared");
        }
    }
    store(shared, settings).await
}

/// The message when the address of a target changed but its secret was not
/// given again; no address in it.
fn secret_retarget_error() -> ControlError {
    ControlError::Invalid(
        "la destination de la sauvegarde a changé : saisissez à nouveau son secret \
         (clé d'accès secrète S3, ou code de l'autre RustNVR)"
            .into(),
    )
}

/// Keeps the secret of `previous` that the interface did not send again,
/// but only when it would be sent to the same place: the same S3
/// endpoint, region, bucket and access key, or the same address of the
/// other RustNVR. When the place changed and a secret was stored but none
/// given, the change is refused, so that a job can never be pointed at
/// another host to send it the stored secret.
fn keep_secret(
    target: &mut BackupTargetConfig,
    previous: &BackupTargetConfig,
) -> Result<(), ControlError> {
    use BackupTargetConfig as T;
    let given = |s: &Option<Secret>| s.as_ref().is_some_and(|s| !s.expose().trim().is_empty());
    match (target, previous) {
        (T::S3(new), T::S3(old)) if !given(&new.secret_access_key) => {
            let same = new.endpoint == old.endpoint
                && new.region == old.region
                && new.bucket == old.bucket
                && new.access_key_id == old.access_key_id;
            if same {
                new.secret_access_key.clone_from(&old.secret_access_key);
            } else if given(&old.secret_access_key) {
                return Err(secret_retarget_error());
            }
        }
        (
            T::Rustnvr { url, token },
            T::Rustnvr {
                url: old_url,
                token: old,
            },
        ) if !given(token) => {
            if url.trim_end_matches('/') == old_url.trim_end_matches('/') {
                token.clone_from(old);
            } else if given(old) {
                return Err(secret_retarget_error());
            }
        }
        _ => {}
    }
    Ok(())
}

/// Whether two targets are the same place (their secrets left out: a new
/// key or code to the same place keeps what was sent).
fn same_place(a: &BackupTargetConfig, b: &BackupTargetConfig) -> bool {
    use BackupTargetConfig as T;
    match (a, b) {
        (T::Folder { destination: x }, T::Folder { destination: y }) => x == y,
        (T::S3(x), T::S3(y)) => {
            x.endpoint == y.endpoint
                && x.region == y.region
                && x.bucket == y.bucket
                && x.prefix == y.prefix
        }
        (T::Rustnvr { url: x, token: tx }, T::Rustnvr { url: y, token: ty }) => {
            // The code names the origin on the receiver: `rnvr1.<origin>.…`.
            let origin = |t: &Option<rustnvr_core::Secret>| {
                t.as_ref()
                    .and_then(|t| t.expose().split('.').nth(1).map(str::to_owned))
            };
            x.trim_end_matches('/') == y.trim_end_matches('/') && origin(tx) == origin(ty)
        }
        (
            T::Rclone {
                remote: x,
                path: px,
            },
            T::Rclone {
                remote: y,
                path: py,
            },
        ) => x == y && px.trim_matches('/') == py.trim_matches('/'),
        _ => false,
    }
}

/// Removes job `id`; what it sent stays on its target.
pub(super) async fn delete_job(shared: &Shared, id: &str) -> Result<(), ControlError> {
    let mut settings = shared.backup_jobs.settings();
    let before = settings.jobs.len();
    settings.jobs.retain(|j| j.id != id);
    if settings.jobs.len() == before {
        return Err(ControlError::NotFound(format!(
            "aucune sauvegarde « {id} »"
        )));
    }
    // Stopped, so that nothing is written in its ledger after it is forgotten.
    shared.backup_jobs.stop_all().await;
    store(shared, settings).await?;
    if let Some(db) = &shared.database
        && let Err(e) = db.backup_forget_job(id).await
    {
        warn!(job = %id, error = %e, "backup: ledger not cleared");
    }
    Ok(())
}

/// A full pass of job `id` now.
pub(super) fn run_job(shared: &Shared, id: &str) -> Result<(), ControlError> {
    shared.backup_jobs.with_handle(id, JobHandle::run_now)
}

/// Reads a few files of job `id` back now.
pub(super) fn verify_job(shared: &Shared, id: &str) -> Result<(), ControlError> {
    shared.backup_jobs.with_handle(id, JobHandle::verify_now)
}

/// Lets job `id` make the deletions it blocked.
pub(super) fn confirm_deletes(shared: &Shared, id: &str) -> Result<(), ControlError> {
    shared
        .backup_jobs
        .with_handle(id, JobHandle::confirm_deletes)
}

/// Writes, lists then deletes a small file on the target of job `id`;
/// returns what the target is.
pub(super) async fn test_job(shared: &Shared, id: &str) -> Result<String, ControlError> {
    let settings = shared.backup_jobs.settings();
    let job = settings
        .jobs
        .iter()
        .find(|j| j.id == id)
        .ok_or_else(|| ControlError::NotFound(format!("aucune sauvegarde « {id} »")))?;
    let target = target_of(shared, job)
        .await
        .map_err(ControlError::Invalid)?;
    // In a folder of its own: listing it is quick whatever the backup holds.
    let probe = format!("{}/.probe/rustnvr-probe", settings.origin);
    let attempt = async {
        target
            .put(
                &probe,
                rustnvr_backup::target::body_from_bytes(bytes::Bytes::from_static(b"rustnvr")),
            )
            .await?;
        let listed = target.list(&probe).await?;
        target.delete(&probe).await?;
        if listed.iter().any(|e| e.path == probe) {
            Ok(())
        } else {
            Err(rustnvr_backup::TargetError::other(
                "le fichier d'essai écrit n'apparaît pas dans la liste",
            ))
        }
    };
    match tokio::time::timeout(Duration::from_secs(60), attempt).await {
        Ok(Ok(())) => Ok(target.describe()),
        Ok(Err(e)) => Err(ControlError::Invalid(e.message)),
        Err(_) => Err(ControlError::Invalid("pas de réponse en 60 s".to_owned())),
    }
}

/// What a person needs to restore: the name of the installation, the
/// recovery code and where the backups are; with the right passphrase only.
pub(super) fn recovery(
    shared: &Shared,
    passphrase: &str,
) -> Result<(String, String, Vec<String>), ControlError> {
    let settings = shared.backup_jobs.settings();
    if settings.passphrase.as_deref() != Some(passphrase) {
        return Err(ControlError::Invalid(
            "phrase secrète incorrecte".to_owned(),
        ));
    }
    let key = settings
        .master_key
        .as_deref()
        .and_then(|k| MasterKey::from_text(k).ok())
        .ok_or_else(|| {
            ControlError::Invalid("pas encore de clé : enregistrez la phrase secrète".to_owned())
        })?;
    let targets = settings
        .jobs
        .iter()
        .map(|j| match &j.target {
            BackupTargetConfig::Folder { destination } => {
                format!(
                    "{} : stockage « {destination} », dossier {FOLDER}/{}",
                    j.name, settings.origin
                )
            }
            BackupTargetConfig::S3(s) => format!(
                "{} : S3 {}{}{} ({})",
                j.name,
                s.bucket,
                if s.prefix.is_empty() { "" } else { "/" },
                s.prefix,
                s.endpoint.as_deref().unwrap_or("Amazon S3")
            ),
            BackupTargetConfig::Rustnvr { url, .. } => {
                format!("{} : un autre RustNVR ({url})", j.name)
            }
            BackupTargetConfig::Rclone { remote, path } => format!(
                "{} : service en ligne rclone « {remote} », dossier {}{}{} (fichier {})",
                j.name,
                path,
                if path.is_empty() { "" } else { "/" },
                settings.origin,
                rustnvr_core::config::MANAGED_RCLONE_FILE
            ),
        })
        .collect();
    Ok((settings.origin, key.recovery_code(), targets))
}

/// The target of a job, for people (never a secret).
fn target_label(job: &BackupJob) -> String {
    match &job.target {
        BackupTargetConfig::Folder { destination } => format!("stockage « {destination} »"),
        BackupTargetConfig::Rustnvr { url, .. } => format!("RustNVR distant ({url})"),
        BackupTargetConfig::Rclone { remote, path } if path.is_empty() => {
            format!("service en ligne « {remote} »")
        }
        BackupTargetConfig::Rclone { remote, path } => {
            format!("service en ligne « {remote} », dossier « {path} »")
        }
        BackupTargetConfig::S3(s) => {
            let place = if s.prefix.is_empty() {
                s.bucket.clone()
            } else {
                format!("{}/{}", s.bucket, s.prefix)
            };
            let host = s
                .endpoint
                .as_deref()
                .map(|e| e.split_once("://").map_or(e, |(_, r)| r))
                .and_then(|r| r.split(['/', '?', '#']).next())
                .map(|h| h.rsplit_once('@').map_or(h, |(_, h)| h))
                .unwrap_or("Amazon S3");
            format!("S3 {place} ({host})")
        }
    }
}

/// Whether `job` writes away from the server (a provider, another RustNVR,
/// an online service: an rclone `local` or `alias` one counts too here).
fn offsite(job: &BackupJob) -> bool {
    matches!(
        job.target,
        BackupTargetConfig::S3(_)
            | BackupTargetConfig::Rustnvr { .. }
            | BackupTargetConfig::Rclone { .. }
    )
}

/// Where a copy is: `disk:<destination>`, `s3:<service>`,
/// `rustnvr:<receiver>` or `rclone:<service>`.
fn medium_of(job: &BackupJob) -> String {
    match &job.target {
        BackupTargetConfig::Folder { destination } => format!("disk:{destination}"),
        BackupTargetConfig::Rustnvr { url, .. } => format!("rustnvr:{url}"),
        BackupTargetConfig::Rclone { remote, .. } => format!("rclone:{remote}"),
        BackupTargetConfig::S3(s) => {
            format!("s3:{}", s.endpoint.as_deref().unwrap_or("aws"))
        }
    }
}

/// The 3-2-1 rule for the recordings kept on `sources` (destinations) and
/// the `jobs`.
fn rule_321(sources: &HashSet<String>, jobs: &[BackupJob]) -> rustnvr_api::Rule321 {
    let saving: Vec<&BackupJob> = jobs
        .iter()
        .filter(|j| j.enabled && j.contents.videos)
        .collect();
    let mut media: HashSet<String> = sources.iter().map(|d| format!("disk:{d}")).collect();
    if media.is_empty() {
        media.insert(format!("disk:{}", rustnvr_core::config::LOCAL_DESTINATION));
    }
    media.extend(saving.iter().map(|j| medium_of(j)));
    let copies = 1 + u32::try_from(saving.len()).unwrap_or(u32::MAX - 1);
    let media = u32::try_from(media.len()).unwrap_or(u32::MAX);
    let offsite = saving.iter().any(|j| offsite(j));
    rustnvr_api::Rule321 {
        copies,
        media,
        offsite,
        ok: copies >= 3 && media >= 2 && offsite,
    }
}

fn status_dto(s: JobStatus) -> rustnvr_api::BackupJobStatus {
    rustnvr_api::BackupJobStatus {
        running: s.running,
        passes: s.passes,
        last_pass_ms: s.last_pass_ms,
        last_success_ms: s.last_success_ms,
        last_error: s.last_error,
        pending_files: s.pending_files,
        pending_bytes: s.pending_bytes,
        oldest_pending_ms: s.oldest_pending_ms,
        videos_late_since_ms: s.videos_late_since_ms,
        sent_files: s.sent_files,
        sent_bytes: s.sent_bytes,
        rate_bps: s.rate_bps,
        free_bytes: s.free_bytes,
        deletes_blocked: s.deletes_blocked,
        unbackable: s.unbackable,
        next_pass_ms: s.next_pass_ms,
        last_verify_ms: s.last_verify_ms,
        verify_problem: s.verify_problem,
    }
}

/// What the interface shows.
use rustnvr_backup::EntryKind;

fn item_dto(i: rustnvr_backup::Item) -> rustnvr_api::BackupActivityItem {
    rustnvr_api::BackupActivityItem {
        what: i.what.to_owned(),
        camera: i.camera,
        name: i.name,
    }
}

/// What the jobs and rclone are doing (`GET /backups/activity`).
pub(super) fn activity(
    shared: &Shared,
    since: &HashMap<String, u64>,
    rclone_since: u64,
) -> rustnvr_api::BackupActivityView {
    let jobs = shared
        .backup_jobs
        .running
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(|(id, r)| {
            let h = r.handle.as_ref()?;
            let status = h.status().borrow().clone();
            let snap = h.activity().snapshot(since.get(id).copied().unwrap_or(0));
            Some(rustnvr_api::BackupJobActivity {
                id: id.clone(),
                name: r.name.clone(),
                running: status.running,
                pending_files: status.pending_files,
                pending_bytes: status.pending_bytes,
                videos_late_since_ms: status.videos_late_since_ms,
                current: snap.current.map(|c| rustnvr_api::BackupActivityCurrent {
                    item: item_dto(c.item),
                    done_bytes: c.done_bytes,
                    total_bytes: c.total_bytes,
                    rate_bps: c.rate_bps,
                    started_ms: c.started_ms,
                }),
                entries: snap
                    .entries
                    .into_iter()
                    .map(|e| rustnvr_api::BackupActivityEntry {
                        seq: e.seq,
                        at_ms: e.at_ms,
                        kind: match e.kind {
                            EntryKind::Sent => "sent",
                            EntryKind::Failed => "failed",
                            EntryKind::PassStart => "pass_start",
                            EntryKind::PassEnd => "pass_end",
                        }
                        .to_owned(),
                        item: e.item.map(item_dto),
                        bytes: e.bytes,
                        ms: e.ms,
                        rate_bps: e.rate_bps,
                        message: e.message,
                    })
                    .collect(),
                last_seq: snap.last_seq,
            })
        })
        .collect();
    let (rclone, rclone_last) = match super::rclone::current(shared) {
        Ok(r) => {
            let (lines, last) = r.log_since(rclone_since);
            let lines = lines
                .into_iter()
                .map(|l| rustnvr_api::RcloneLogLine {
                    seq: l.seq,
                    at_ms: l.at_ms,
                    level: l.level,
                    text: l.text,
                })
                .collect();
            (lines, last)
        }
        Err(_) => (Vec::new(), 0),
    };
    rustnvr_api::BackupActivityView {
        jobs,
        rclone,
        rclone_last,
    }
}

pub(super) async fn view(shared: &Shared) -> rustnvr_api::BackupsView {
    let settings = shared.backup_jobs.settings();
    let mut statuses = shared.backup_jobs.statuses();
    let (destinations, sources) = {
        let state = shared.state.lock().await;
        let outboxes: HashSet<&str> = state
            .storage
            .destinations
            .iter()
            .filter(|d| d.remote.is_some())
            .map(|d| d.id.as_str())
            .collect();
        let destinations: Vec<String> =
            std::iter::once(rustnvr_core::config::LOCAL_DESTINATION.to_owned())
                .chain(
                    state
                        .storage
                        .destinations
                        .iter()
                        .filter(|d| d.remote.is_none())
                        .map(|d| d.id.clone()),
                )
                .collect();
        let cameras: Vec<(String, Vec<String>)> = state
            .configs
            .iter()
            .filter(|c| c.record.enabled)
            .map(|c| (c.id.to_string(), c.record.destinations.clone()))
            .collect();
        let (picked, _) = pick_sources(&cameras, |d| outboxes.contains(d));
        let sources: HashSet<String> = picked.into_iter().map(|(_, d)| d).collect();
        (destinations, sources)
    };
    let jobs = settings
        .jobs
        .iter()
        .map(|j| {
            let mut job = j.clone();
            let mut has_secret = false;
            match &mut job.target {
                BackupTargetConfig::S3(s) => {
                    has_secret = s
                        .secret_access_key
                        .as_ref()
                        .is_some_and(|k| !k.expose().is_empty());
                    s.secret_access_key = None;
                }
                BackupTargetConfig::Rustnvr { token, .. } => {
                    has_secret = token.as_ref().is_some_and(|t| !t.expose().is_empty());
                    *token = None;
                }
                BackupTargetConfig::Folder { .. } | BackupTargetConfig::Rclone { .. } => {}
            }
            let (status, alert) = statuses
                .remove(&j.id)
                .map_or((None, None), |(s, a)| (Some(status_dto(s)), a));
            rustnvr_api::BackupJobView {
                target_label: target_label(j),
                offsite: offsite(j),
                job,
                has_secret,
                status,
                alert,
            }
        })
        .collect();
    rustnvr_api::BackupsView {
        origin: settings.origin.clone(),
        has_passphrase: settings.passphrase.is_some(),
        has_key: settings.master_key.is_some(),
        jobs,
        rule_321: rule_321(&sources, &settings.jobs),
        destinations,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_job(id: &str, target: BackupTargetConfig) -> BackupJob {
        let mut j = legacy_job(&AutoBackupConfig::default());
        j.id = id.to_owned();
        j.legacy = false;
        j.contents.videos = true;
        j.target = target;
        j
    }

    #[test]
    fn a_new_secret_is_the_same_place_a_new_bucket_is_not() {
        let rustnvr = |url: &str, code: &str| BackupTargetConfig::Rustnvr {
            url: url.to_owned(),
            token: Some(Secret::new(code)),
        };
        assert!(same_place(
            &rustnvr("https://a:8080", "rnvr1.maison.AAA"),
            &rustnvr("https://a:8080/", "rnvr1.maison.BBB")
        ));
        assert!(!same_place(
            &rustnvr("https://a:8080", "rnvr1.maison.AAA"),
            &rustnvr("https://a:8080", "rnvr1.chalet.AAA")
        ));
        assert!(!same_place(
            &rustnvr("https://a:8080", "rnvr1.maison.AAA"),
            &rustnvr("https://b:8080", "rnvr1.maison.AAA")
        ));
        let folder = |d: &str| BackupTargetConfig::Folder {
            destination: d.to_owned(),
        };
        assert!(same_place(&folder("nas"), &folder("nas")));
        assert!(!same_place(&folder("nas"), &folder("usb")));
        assert!(!same_place(
            &folder("nas"),
            &rustnvr("https://a", "rnvr1.x.y")
        ));
    }

    #[test]
    fn late_recordings_alert_after_half_an_hour() {
        let now = 1_800_000_000_000;
        assert_eq!(late_alert(None, now, None), None);
        assert_eq!(late_alert(Some(now - 29 * 60_000), now, None), None);
        let a = late_alert(Some(now - 31 * 60_000), now, None).expect("alert");
        assert!(a.contains("30 min"), "{a}");
        let a =
            late_alert(Some(now - 31 * 60_000), now, Some("rclone injoignable")).expect("alert");
        assert!(a.contains("rclone injoignable"), "{a}");
    }

    #[test]
    fn a_stored_secret_follows_only_its_place() {
        let s3 = |endpoint: &str, key: Option<&str>| {
            BackupTargetConfig::S3(rustnvr_core::config::BackupS3 {
                endpoint: Some(endpoint.to_owned()),
                region: "eu".to_owned(),
                bucket: "b".to_owned(),
                prefix: String::new(),
                access_key_id: "k".to_owned(),
                secret_access_key: key.map(Secret::new),
            })
        };
        let key = |t: &BackupTargetConfig| match t {
            BackupTargetConfig::S3(s) => {
                s.secret_access_key.as_ref().map(|k| k.expose().to_owned())
            }
            _ => None,
        };
        // Same place, no key given: the stored one is kept.
        let mut t = s3("https://s3.example.net", None);
        keep_secret(&mut t, &s3("https://s3.example.net", Some("K1"))).expect("same place");
        assert_eq!(key(&t).as_deref(), Some("K1"));
        // Another endpoint without a key: refused, never sent there.
        let mut t = s3("https://other.example.net", None);
        assert!(keep_secret(&mut t, &s3("https://s3.example.net", Some("K1"))).is_err());
        // Another endpoint with a new key: fine, the new key is used.
        let mut t = s3("https://other.example.net", Some("K2"));
        keep_secret(&mut t, &s3("https://s3.example.net", Some("K1"))).expect("new key");
        assert_eq!(key(&t).as_deref(), Some("K2"));

        let rustnvr = |url: &str, code: Option<&str>| BackupTargetConfig::Rustnvr {
            url: url.to_owned(),
            token: code.map(Secret::new),
        };
        let mut t = rustnvr("https://a:8080/", None);
        keep_secret(&mut t, &rustnvr("https://a:8080", Some("rnvr1.maison.AAA")))
            .expect("same address");
        assert!(matches!(
            &t,
            BackupTargetConfig::Rustnvr { token: Some(_), .. }
        ));
        let mut t = rustnvr("https://b:8080", Some(""));
        assert!(keep_secret(&mut t, &rustnvr("https://a:8080", Some("rnvr1.maison.AAA"))).is_err());
    }

    #[test]
    fn rule_321_counts_copies_media_and_offsite() {
        let sources = HashSet::from(["local".to_owned()]);
        let nas = video_job(
            "nas",
            BackupTargetConfig::Folder {
                destination: "nas".to_owned(),
            },
        );
        let s3 = video_job(
            "s3",
            BackupTargetConfig::S3(rustnvr_core::config::BackupS3 {
                endpoint: Some("https://s3.example.net".to_owned()),
                region: "eu".to_owned(),
                bucket: "b".to_owned(),
                prefix: String::new(),
                access_key_id: "k".to_owned(),
                secret_access_key: None,
            }),
        );
        let r = rule_321(&sources, std::slice::from_ref(&nas));
        assert_eq!((r.copies, r.media, r.offsite, r.ok), (2, 2, false, false));
        let r = rule_321(&sources, &[nas.clone(), s3.clone()]);
        assert_eq!((r.copies, r.media, r.offsite, r.ok), (3, 3, true, true));
        // A copy on the disk it comes from is no second medium.
        let same = video_job(
            "same",
            BackupTargetConfig::Folder {
                destination: "local".to_owned(),
            },
        );
        let r = rule_321(&sources, &[same, s3.clone()]);
        assert_eq!((r.copies, r.media), (3, 2));
        let mut off = s3;
        off.enabled = false;
        assert_eq!(rule_321(&sources, &[off]).copies, 1);
    }

    #[test]
    fn labels_never_show_secrets() {
        let j = video_job(
            "s3",
            BackupTargetConfig::S3(rustnvr_core::config::BackupS3 {
                endpoint: Some("https://user:pw@s3.example.net/path?x=1".to_owned()),
                region: "eu".to_owned(),
                bucket: "b".to_owned(),
                prefix: "nvr".to_owned(),
                access_key_id: "k".to_owned(),
                secret_access_key: Some(Secret::new("SECRET-DE-TEST")),
            }),
        );
        let label = target_label(&j);
        assert_eq!(
            label,
            "S3 b/nvr (user:pw@s3.example.net)".replace("user:pw@", ""),
            "{label}"
        );
    }

    #[tokio::test]
    async fn health_is_checked_once_at_a_time_and_cached() {
        let cache = HealthCache::default();
        let probes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let slow = {
            let probes = probes.clone();
            move || {
                probes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(300));
                None
            }
        };
        let first = {
            let cache = cache.clone();
            tokio::spawn(async move { cache.problem_with("nas", slow).await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        // While the first check runs, no second one.
        let counted = probes.clone();
        let during = cache
            .problem_with("nas", move || {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                None
            })
            .await;
        assert!(during.is_some(), "a check is running");
        assert_eq!(first.await.expect("join"), None);
        // Then cached.
        let counted = probes.clone();
        let after = cache
            .problem_with("nas", move || {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Some("non monté".to_owned())
            })
            .await;
        assert_eq!(after, None);
        assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn source_is_first_non_remote_destination() {
        let cams = vec![(
            "a".to_owned(),
            vec!["s3out".to_owned(), "nas".to_owned(), "local".to_owned()],
        )];
        let (picked, unbackable) = pick_sources(&cams, |d| d == "s3out");
        assert_eq!(picked, vec![("a".to_owned(), "nas".to_owned())]);
        assert!(unbackable.is_empty());
    }

    #[test]
    fn outbox_only_camera_is_reported() {
        let cams = vec![
            ("dehors".to_owned(), vec!["s3out".to_owned()]),
            ("a".to_owned(), vec!["local".to_owned()]),
        ];
        let (picked, unbackable) = pick_sources(&cams, |d| d == "s3out");
        assert_eq!(picked, vec![("a".to_owned(), "local".to_owned())]);
        assert_eq!(unbackable, vec!["dehors".to_owned()]);
    }

    #[test]
    fn legacy_settings_become_a_job() {
        let dir = tempfile::tempdir().expect("dir");
        let config = dir.path().join("config.toml");
        std::fs::write(&config, "").expect("write");
        let auto = AutoBackupConfig {
            enabled: true,
            destination: "nas".to_owned(),
            every_days: 7,
            keep: 4,
            passphrase: Some("phrase-de-test".to_owned()),
        };
        std::fs::write(
            config.with_file_name(MANAGED_BACKUP_FILE),
            toml::to_string(&auto).expect("ser"),
        )
        .expect("write");
        let jobs = BackupJobs::load(Some(&config)).settings();
        assert_eq!(jobs.passphrase.as_deref(), Some("phrase-de-test"));
        assert_eq!(jobs.jobs.len(), 1);
        let j = &jobs.jobs[0];
        assert!(j.legacy && j.enabled && j.contents.config && !j.contents.videos);
        assert_eq!(j.keep_configs, 4);
        assert_eq!(j.config_every_days, Some(7));
        assert_eq!(
            j.target,
            BackupTargetConfig::Folder {
                destination: "nas".to_owned()
            }
        );
        assert_eq!(jobs.problems(MIN_PASSPHRASE), Vec::<String>::new());
        // Written, and the automatic backup off.
        assert_eq!(read_settings(&settings_file(&config)), Some(jobs.clone()));
        let text =
            std::fs::read_to_string(config.with_file_name(MANAGED_BACKUP_FILE)).expect("read");
        let after: AutoBackupConfig =
            toml::from_str(text.split("\n\n").last().expect("body")).expect("parse");
        assert!(!after.enabled);
        assert_eq!(after.passphrase.as_deref(), Some("phrase-de-test"));
        // Loaded again: nothing changes.
        assert_eq!(BackupJobs::load(Some(&config)).settings(), jobs);
    }

    #[test]
    fn no_takeover_when_automatic_backup_is_off() {
        let dir = tempfile::tempdir().expect("dir");
        let config = dir.path().join("config.toml");
        let auto = AutoBackupConfig::default();
        std::fs::write(
            config.with_file_name(MANAGED_BACKUP_FILE),
            toml::to_string(&auto).expect("ser"),
        )
        .expect("write");
        assert!(BackupJobs::load(Some(&config)).settings().jobs.is_empty());
        assert!(!settings_file(&config).exists());
    }
}
