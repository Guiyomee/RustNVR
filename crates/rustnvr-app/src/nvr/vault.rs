//! Receiving the backups of other RustNVR (Paramètres → Sauvegardes →
//! « Recevoir des sauvegardes »).
//!
//! The settings are in [`MANAGED_VAULT_FILE`] next to the configuration file
//! (owner only, sealed with the program key when there is one). The files
//! are written by the API (`rustnvr_api::vault`) under `<dir>/<origin>/`;
//! here they are made consultable: the recordings of an origin shown are a
//! hidden destination `vault-<origin>` (indexed, never under the retention
//! of the recorder), its cameras read-only cameras `<origin>__<camera>`
//! (no stream, no detection, never in MQTT), its events imported into the
//! database without being published (no notification of any kind).
//!
//! An hourly task deletes what waited too long: `.part` left by an
//! interrupted send, deletions refused while younger than `min_keep_days`,
//! and whatever is older than `max_keep_days`.

use super::Shared;
use crate::backup::write_private_bytes;
use rustnvr_api::{
    CameraSource, ControlError, DestinationInfo, ReceiverOrigin, TOMBSTONES, Tombstone, VaultCode,
    VaultInput, VaultOriginInput, VaultOriginView, VaultReceiver, VaultView, file_time_ms,
};
use rustnvr_core::config::{
    MANAGED_VAULT_FILE, RecordMode, RetentionConfig, VaultConfig, VaultOrigin, valid_origin_id,
};
use rustnvr_core::{CameraId, DetectionEvent};
use rustnvr_recorder::Destination;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// How often what waited too long is deleted.
const CLEANUP_EVERY: Duration = Duration::from_secs(3_600);
/// A `.part` older than this is an interrupted send.
const PART_AGE_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;
/// The manifest of an origin (names of its cameras).
const MANIFEST: &str = "rustnvr-backup.json";

/// A camera of an origin shown here.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ReceivedCamera {
    /// `<origin>__<camera>`.
    id: String,
    /// Name given by the sender (or its identifier).
    name: String,
    /// Name of the origin.
    origin_name: String,
    /// `vault-<origin>`.
    destination: String,
}

/// Settings, received cameras, last receptions.
pub(super) struct Vault {
    settings: std::sync::Mutex<VaultConfig>,
    file: Option<PathBuf>,
    default_dir: PathBuf,
    cameras: std::sync::Mutex<Vec<ReceivedCamera>>,
    last: std::sync::Mutex<HashMap<String, i64>>,
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn read_settings(path: &Path) -> Option<VaultConfig> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = match rustnvr_core::sealed::open_text(&text, rustnvr_core::sealed::current()) {
        Ok(t) => t,
        Err(e) => {
            warn!(path = %path.display(), error = %e, "vault: settings unreadable, receiving off");
            return None;
        }
    };
    match toml::from_str::<VaultConfig>(&text) {
        Ok(s) => Some(s),
        // The error may quote a line holding a secret: its place only.
        Err(e) => {
            let at = e
                .span()
                .map(|s| text[..s.start.min(text.len())].lines().count());
            warn!(path = %path.display(), line = ?at, "vault: settings unreadable, receiving off");
            None
        }
    }
}

fn write_settings(path: &Path, settings: &VaultConfig) -> Result<(), String> {
    let body = toml::to_string(settings).map_err(|e| e.to_string())?;
    let body = rustnvr_core::sealed::seal_current(body)?;
    let text = format!(
        "# Réception des sauvegardes, choisie dans l'interface web de RustNVR\n\
         # (fichier géré automatiquement, à garder privé).\n\n{body}"
    );
    write_private_bytes(path, text.as_bytes()).map_err(|e| format!("{MANAGED_VAULT_FILE} : {e}"))
}

/// `vault-<origin>`.
fn destination_id(origin: &str) -> String {
    format!("vault-{origin}")
}

/// Names of the cameras in the manifest of an origin. Blocking.
fn manifest_names(root: &Path) -> HashMap<String, String> {
    let Ok(data) = std::fs::read(root.join(MANIFEST)) else {
        return HashMap::new();
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&data) else {
        return HashMap::new();
    };
    v["cameras"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    Some((c["id"].as_str()?.to_owned(), c["name"].as_str()?.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The cameras received from `o` (folders `videos/<origin>__<camera>`).
/// Blocking.
fn scan_origin(dir: &Path, o: &VaultOrigin) -> Vec<ReceivedCamera> {
    let root = dir.join(&o.id);
    let names = manifest_names(&root);
    let prefix = format!("{}__", o.id);
    let Ok(entries) = std::fs::read_dir(root.join("videos")) else {
        return Vec::new();
    };
    let mut out: Vec<ReceivedCamera> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let id = e.file_name().to_str()?.to_owned();
            let camera = id.strip_prefix(&prefix)?.to_owned();
            CameraId::new(id.as_str()).ok()?;
            Some(ReceivedCamera {
                name: names.get(&camera).cloned().unwrap_or(camera),
                id,
                origin_name: o.name.clone(),
                destination: destination_id(&o.id),
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Bytes kept by an origin. Blocking.
fn used_bytes(root: &Path) -> u64 {
    let mut n = 0;
    let mut stack = vec![root.to_owned()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                stack.push(e.path());
            } else {
                n += meta.len();
            }
        }
    }
    n
}

impl Vault {
    /// With the settings next to `config_file`; `data_dir/received` by
    /// default.
    pub(super) fn load(config_file: Option<&Path>, data_dir: &Path) -> Self {
        let file = config_file.map(|f| f.with_file_name(MANAGED_VAULT_FILE));
        let settings = file.as_deref().and_then(read_settings).unwrap_or_default();
        Self {
            settings: std::sync::Mutex::new(settings),
            file,
            default_dir: data_dir.join("received"),
            cameras: std::sync::Mutex::new(Vec::new()),
            last: std::sync::Mutex::new(HashMap::new()),
        }
    }

    fn settings(&self) -> VaultConfig {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The folder of the received files.
    fn dir_of(&self, settings: &VaultConfig) -> PathBuf {
        settings
            .dir
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .map_or_else(|| self.default_dir.clone(), PathBuf::from)
    }

    /// The origins whose videos are shown, when receiving is on.
    fn shown(&self) -> (PathBuf, Vec<VaultOrigin>) {
        let s = self.settings();
        let dir = self.dir_of(&s);
        if !s.enabled {
            return (dir, Vec::new());
        }
        (dir, s.origins.into_iter().filter(|o| o.show).collect())
    }

    /// The received cameras, for the API.
    pub(super) fn camera_sources(&self) -> Vec<CameraSource> {
        self.cameras
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|c| {
                Some(CameraSource {
                    id: CameraId::new(c.id.as_str()).ok()?,
                    name: Some(c.name.clone()),
                    enabled: false,
                    paused: false,
                    night: None,
                    recording_enabled: false,
                    has_sub_stream: false,
                    endpoint: String::new(),
                    stream: None,
                    recorders: Vec::new(),
                    record_destinations: vec![c.destination.clone()],
                    received_from: Some(c.origin_name.clone()),
                    record_mode: RecordMode::default(),
                    retention: RetentionConfig::default(),
                    live: None,
                    sub_stream: None,
                    live_sub: None,
                    edit: None,
                    motion_enabled: false,
                    motion_camera_only: false,
                    motion_off_schedule: false,
                    motion: None,
                    record_audio: false,
                    privacy_masks: Vec::new(),
                    ptz: false,
                })
            })
            .collect()
    }

    /// The folders of the recordings received, as recording destinations
    /// (index, playback): never storage of this server.
    pub(super) fn destinations(&self) -> Vec<Destination> {
        let (dir, shown) = self.shown();
        shown
            .iter()
            .map(|o| Destination {
                id: destination_id(&o.id),
                name: format!("Copie de {}", o.name),
                root: dir.join(&o.id).join("videos"),
                require_mount: false,
            })
            .collect()
    }

    /// [`Self::destinations`] for the API.
    pub(super) fn destination_infos(&self) -> Vec<DestinationInfo> {
        self.destinations()
            .into_iter()
            .map(|d| DestinationInfo {
                id: d.id,
                name: d.name,
                root: d.root,
                require_mount: false,
                managed: false,
                received: true,
                retention: RetentionConfig::default(),
                remote: None,
                upload: None,
            })
            .collect()
    }

    /// What the API accepts from senders.
    pub(super) fn receiver(&self) -> Option<VaultReceiver> {
        let s = self.settings();
        if !s.enabled {
            return None;
        }
        Some(VaultReceiver {
            dir: self.dir_of(&s),
            origins: s
                .origins
                .iter()
                .map(|o| ReceiverOrigin {
                    id: o.id.clone(),
                    token_hash: o.token_hash.clone(),
                    quota_bytes: o.quota_gb.map(|g| g.saturating_mul(1_000_000_000)),
                    min_keep_days: o.min_keep_days,
                })
                .collect(),
        })
    }
}

/// The identifiers of the cameras of this server, and the roots of its
/// storage destinations.
async fn local_layout(shared: &Shared) -> (HashSet<String>, Vec<PathBuf>) {
    let state = shared.state.lock().await;
    let ids = state
        .configs
        .iter()
        .map(|c| c.id.as_str().to_owned())
        .collect();
    let roots = state
        .storage
        .all()
        .into_iter()
        .map(|(d, _)| d.root)
        .collect();
    (ids, roots)
}

/// Whether the cameras received from `origin` (`<origin>__<camera>`) could
/// take the identifier of a camera of this server.
fn origin_collides(origin: &str, local: &HashSet<String>) -> bool {
    let prefix = format!("{origin}__");
    local.contains(origin) || local.iter().any(|c| c.starts_with(&prefix))
}

/// `p` with its links resolved, as far as it exists (the rest appended).
/// Blocking.
fn resolved(p: &Path) -> PathBuf {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(mut out) = cur.canonicalize() {
            for t in tail.iter().rev() {
                out.push(t);
            }
            return out;
        }
        match (cur.file_name().map(ToOwned::to_owned), cur.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                cur = parent.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// Whether the folder `dir` is, holds or lies in one of `roots` (the
/// cleanup and the removal of an origin would delete recordings of this
/// server). Inside a dot folder of a root is fine (never a camera folder:
/// the default `<recordings_dir>/.rustnvr/received`). Blocking.
fn overlaps_storage(dir: &Path, roots: &[PathBuf]) -> bool {
    let dir = resolved(dir);
    roots.iter().any(|r| {
        let r = resolved(r);
        if r.starts_with(&dir) {
            return true;
        }
        match dir.strip_prefix(&r) {
            Ok(rel) => !rel
                .components()
                .next()
                .and_then(|c| c.as_os_str().to_str())
                .is_some_and(|c| c.starts_with('.')),
            Err(_) => false,
        }
    })
}

/// Whether the receive folder `dir` overlaps a storage destination.
async fn dir_overlaps_storage(shared: &Shared, dir: &Path) -> bool {
    let (_, roots) = local_layout(shared).await;
    let dir = dir.to_owned();
    tokio::task::spawn_blocking(move || overlaps_storage(&dir, &roots))
        .await
        .unwrap_or(true)
}

/// Why `<dir>/<id>` cannot be the folder of origin `id`: it holds files
/// that no RustNVR sent (no manifest). The sender, the cleanup and the
/// removal of the origin would delete them. Blocking.
fn foreign_folder(dir: &Path, id: &str) -> Option<String> {
    let root = dir.join(id);
    let used = match std::fs::read_dir(&root) {
        Ok(mut entries) => entries.next().is_some(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    (used && !root.join(MANIFEST).is_file()).then(|| {
        format!(
            "dossier de réception : {} existe déjà et contient autre chose que des \
             sauvegardes ; choisissez un autre dossier ou un autre identifiant",
            root.display()
        )
    })
}

/// [`foreign_folder`] for the origins `ids`.
async fn check_folders(dir: PathBuf, ids: Vec<String>) -> Result<(), ControlError> {
    let problem =
        tokio::task::spawn_blocking(move || ids.iter().find_map(|id| foreign_folder(&dir, id)))
            .await
            .map_err(|_| ControlError::Internal("vérification interrompue".to_owned()))?;
    problem.map_or(Ok(()), |p| Err(ControlError::Invalid(p)))
}

/// Reads the cameras received again; publishes them when they changed (or
/// when `force`).
async fn refresh(shared: &Arc<Shared>, force: bool) {
    let (dir, shown) = shared.vault.shown();
    let found = tokio::task::spawn_blocking(move || {
        shown
            .iter()
            .flat_map(|o| scan_origin(&dir, o))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    // A received camera never takes the identifier of a camera of this
    // server (its events and recordings would mix).
    let (local, _) = local_layout(shared).await;
    let found: Vec<ReceivedCamera> = found
        .into_iter()
        .filter(|c| {
            let clash = local.contains(&c.id);
            if clash {
                warn!(camera = %c.id, "vault: received camera skipped, a camera of this server has the same identifier");
            }
            !clash
        })
        .collect();
    let changed = {
        let mut cams = shared
            .vault
            .cameras
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let changed = *cams != found;
        *cams = found;
        changed
    };
    if changed || force {
        if let Some(api) = shared.api.get() {
            api.set_vault(shared.vault.receiver());
        }
        let state = shared.state.lock().await;
        shared.publish(&state);
    }
}

/// The receiver given to the API, the cameras published, then the hourly
/// cleanup.
pub(super) async fn run(shared: Arc<Shared>, cancel: CancellationToken) {
    refresh(&shared, true).await;
    let mut tick = tokio::time::interval(CLEANUP_EVERY);
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = tick.tick() => {
                cleanup(&shared).await;
                refresh(&shared, false).await;
            }
        }
    }
}

/// Deletes the `.part` of interrupted sends, the files whose deletion was
/// refused once old enough, and those older than `max_keep_days`.
async fn cleanup(shared: &Arc<Shared>) {
    let s = shared.vault.settings();
    if !s.enabled {
        return;
    }
    let dir = shared.vault.dir_of(&s);
    if dir_overlaps_storage(shared, &dir).await {
        warn!("vault: cleanup skipped, the receive folder overlaps a storage destination");
        return;
    }
    let now = now_ms();
    let deleted = tokio::task::spawn_blocking(move || {
        let mut n = 0u64;
        for o in &s.origins {
            n += cleanup_origin(&dir.join(&o.id), o, now);
        }
        n
    })
    .await
    .unwrap_or(0);
    if deleted > 0 {
        info!(
            files = deleted,
            "vault: received files deleted (kept long enough)"
        );
        // The bytes used are counted again.
        if let Some(api) = shared.api.get() {
            api.set_vault(shared.vault.receiver());
        }
    }
}

/// [`cleanup`] for one origin. Blocking.
fn cleanup_origin(root: &Path, o: &VaultOrigin, now: i64) -> u64 {
    let mut n = 0;
    let max = o.max_keep_days.map(|d| now - i64::from(d) * DAY_MS);
    let mut stack = vec![root.to_owned()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let old_part = name.ends_with(".part")
                && meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .is_some_and(|t| (t.as_millis() as i64) < now - PART_AGE_MS);
            // The manifest and the notes stay whatever their age.
            let kept = d == root && (name == MANIFEST || name == TOMBSTONES);
            let too_old = !kept
                && !name.ends_with(".part")
                && max.is_some_and(|m| file_time_ms(&path).is_some_and(|t| t < m));
            if (old_part || too_old) && std::fs::remove_file(&path).is_ok() {
                n += 1;
            }
        }
    }
    // Deletions refused while the files were young.
    let notes = root.join(TOMBSTONES);
    if let Ok(text) = std::fs::read_to_string(&notes) {
        let keep_from = o
            .min_keep_days
            .map_or(i64::MAX, |d| now - i64::from(d) * DAY_MS);
        let mut left = Vec::new();
        for line in text.lines() {
            let Ok(t) = serde_json::from_str::<Tombstone>(line) else {
                continue;
            };
            let file = root.join(&t.path);
            let Some(at) = file_time_ms(&file) else {
                continue; // gone already
            };
            if o.min_keep_days.is_none() || at < keep_from {
                if std::fs::remove_file(&file).is_ok() {
                    n += 1;
                }
            } else {
                left.push(line.to_owned());
            }
        }
        let rest = if left.is_empty() {
            String::new()
        } else {
            left.join("\n") + "\n"
        };
        let _ = if rest.is_empty() {
            std::fs::remove_file(&notes)
        } else {
            write_private_bytes(&notes, rest.as_bytes())
        };
    }
    n
}

/// A file was received: a recording indexed, events imported, cameras read
/// again. Nothing is published on the event bus.
pub(super) async fn received(shared: &Arc<Shared>, origin: String, path: String, file: PathBuf) {
    shared
        .vault
        .last
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(origin.clone(), now_ms());
    let (_, shown) = shared.vault.shown();
    let Some(o) = shown.iter().find(|o| o.id == origin) else {
        return;
    };
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        [MANIFEST] => refresh(shared, false).await,
        ["videos", camera, day, name] => {
            let Some(id) = rustnvr_api::received_camera_id(&o.id, camera) else {
                return;
            };
            let known = shared
                .vault
                .cameras
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|c| c.id == id);
            if !known {
                refresh(shared, false).await;
                // Still unknown: skipped (same identifier as a local camera).
                let known = shared
                    .vault
                    .cameras
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .any(|c| c.id == id);
                if !known {
                    return;
                }
            }
            if let Some(db) = &shared.database {
                super::index::index_file(db, &destination_id(&o.id), &id, day, name, file).await;
            }
        }
        ["events", camera, day] => {
            let Some(day) = day.strip_suffix(".jsonl") else {
                return;
            };
            if let (Some(db), Some(id)) = (
                &shared.database,
                rustnvr_api::received_camera_id(&o.id, camera),
            ) {
                if local_layout(shared).await.0.contains(&id) {
                    return;
                }
                let dir = shared.vault.dir_of(&shared.vault.settings());
                let pictures = dir.join(&o.id).join("images/thumbnails").join(camera);
                import_events(db, &id, day, &file, &pictures).await;
            }
        }
        _ => {}
    }
}

/// The events of `day` of the received camera `id` replaced by those of
/// `file` (JSON lines), each with its picture in `pictures`.
async fn import_events(
    db: &rustnvr_storage::Database,
    id: &str,
    day: &str,
    file: &Path,
    pictures: &Path,
) {
    let Ok(camera) = CameraId::new(id) else {
        return;
    };
    let Some(start) = jiff::civil::Date::strptime("%Y-%m-%d", day)
        .ok()
        .and_then(|d| {
            d.at(0, 0, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .ok()
        })
        .map(|z| z.timestamp().as_millisecond())
    else {
        return;
    };
    let file = file.to_owned();
    let pictures = pictures.to_owned();
    let events = tokio::task::spawn_blocking(move || {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        text.lines()
            .filter_map(|l| serde_json::from_str::<DetectionEvent>(l).ok())
            .map(|e| {
                // The picture may come after the events: named now.
                let picture = e
                    .has_thumbnail
                    .then(|| pictures.join(format!("{}.jpg", e.id)));
                (e, picture)
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    if let Err(e) = db
        .replace_received_events(&camera, start, start + DAY_MS, &events)
        .await
    {
        warn!(camera = %id, error = %e, "vault: received events not imported");
    }
}

fn config_file(shared: &Shared) -> Result<PathBuf, ControlError> {
    shared.vault.file.clone().ok_or_else(|| {
        ControlError::Internal("la configuration ne vient pas d'un fichier".to_owned())
    })
}

/// Checks and stores new settings, then gives them to the API.
async fn store(shared: &Arc<Shared>, settings: VaultConfig) -> Result<(), ControlError> {
    let problems = settings.problems();
    if !problems.is_empty() {
        return Err(ControlError::Invalid(problems.join("; ")));
    }
    let path = config_file(shared)?;
    let to_write = settings.clone();
    let dir = shared.vault.dir_of(&settings);
    let enabled = settings.enabled;
    tokio::task::spawn_blocking(move || {
        if enabled {
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("dossier de réception {} : {e}", dir.display()))?;
        }
        write_settings(&path, &to_write)
    })
    .await
    .map_err(|_| ControlError::Internal("enregistrement interrompu".to_owned()))?
    .map_err(ControlError::Internal)?;
    *shared
        .vault
        .settings
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = settings;
    refresh(shared, true).await;
    Ok(())
}

/// What the interface shows.
pub(super) async fn view(shared: &Arc<Shared>) -> VaultView {
    let s = shared.vault.settings();
    let dir = shared.vault.dir_of(&s);
    let last = shared
        .vault
        .last
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let cameras = shared
        .vault
        .cameras
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let roots: Vec<(String, PathBuf)> = s
        .origins
        .iter()
        .map(|o| (o.id.clone(), dir.join(&o.id)))
        .collect();
    let used: HashMap<String, u64> = tokio::task::spawn_blocking(move || {
        roots
            .into_iter()
            .map(|(id, root)| (id, used_bytes(&root)))
            .collect()
    })
    .await
    .unwrap_or_default();
    VaultView {
        enabled: s.enabled,
        dir: dir.display().to_string(),
        default_dir: shared.vault.default_dir.display().to_string(),
        origins: s
            .origins
            .iter()
            .map(|o| VaultOriginView {
                id: o.id.clone(),
                name: o.name.clone(),
                quota_gb: o.quota_gb,
                min_keep_days: o.min_keep_days,
                max_keep_days: o.max_keep_days,
                show: o.show,
                bytes: used.get(&o.id).copied().unwrap_or(0),
                last_received_ms: last.get(&o.id).copied(),
                cameras: cameras
                    .iter()
                    .filter(|c| c.destination == destination_id(&o.id))
                    .map(|c| c.id.clone())
                    .collect(),
            })
            .collect(),
    }
}

/// `PUT /vault`.
pub(super) async fn set(
    shared: &Arc<Shared>,
    input: VaultInput,
) -> Result<VaultView, ControlError> {
    let mut s = shared.vault.settings();
    let before = shared.vault.dir_of(&s);
    s.enabled = input.enabled;
    s.dir = input
        .dir
        .map(|d| d.trim().to_owned())
        .filter(|d| !d.is_empty());
    if let Some(d) = &s.dir
        && !Path::new(d).is_absolute()
    {
        return Err(ControlError::Invalid(
            "dossier de réception : un chemin complet (/…)".to_owned(),
        ));
    }
    if s.enabled && dir_overlaps_storage(shared, &shared.vault.dir_of(&s)).await {
        return Err(ControlError::Invalid(
            "dossier de réception : il ne peut pas être, contenir ni se trouver dans un \
             dossier d'enregistrement de ce serveur"
                .to_owned(),
        ));
    }
    // Another folder: what it holds already is never taken for received files.
    let dir = shared.vault.dir_of(&s);
    if dir != before {
        check_folders(dir, s.origins.iter().map(|o| o.id.clone()).collect()).await?;
    }
    store(shared, s).await?;
    info!(enabled = input.enabled, "vault settings changed");
    Ok(view(shared).await)
}

fn new_code(origin: &str) -> Result<(String, String), ControlError> {
    rustnvr_api::new_code(origin).map_err(ControlError::Internal)
}

/// `POST /vault/origins` (`id` `None`) and `PUT /vault/origins/{id}`.
pub(super) async fn save_origin(
    shared: &Arc<Shared>,
    id: Option<String>,
    input: VaultOriginInput,
) -> Result<(VaultView, Option<VaultCode>), ControlError> {
    let mut s = shared.vault.settings();
    let mut code = None;
    match id {
        Some(id) => {
            let Some(o) = s.origins.iter_mut().find(|o| o.id == id) else {
                return Err(ControlError::NotFound(format!("aucune origine « {id} »")));
            };
            o.name = input.name.trim().to_owned();
            o.quota_gb = input.quota_gb;
            o.min_keep_days = input.min_keep_days;
            o.max_keep_days = input.max_keep_days;
            o.show = input.show;
        }
        None => {
            let id = input.id.unwrap_or_default().trim().to_owned();
            if !valid_origin_id(&id) {
                return Err(ControlError::Invalid(
                    "identifiant de l'origine : lettres minuscules, chiffres et - seulement"
                        .to_owned(),
                ));
            }
            if s.origins.iter().any(|o| o.id == id) {
                return Err(ControlError::Invalid(format!(
                    "une origine « {id} » existe déjà"
                )));
            }
            if origin_collides(&id, &local_layout(shared).await.0) {
                return Err(ControlError::Invalid(format!(
                    "identifiant de l'origine « {id} » : une caméra de ce serveur porte ce nom \
                     ou commence par « {id}__ » ; choisissez-en un autre"
                )));
            }
            check_folders(shared.vault.dir_of(&s), vec![id.clone()]).await?;
            let (c, hash) = new_code(&id)?;
            s.origins.push(VaultOrigin {
                id: id.clone(),
                name: input.name.trim().to_owned(),
                token_hash: Some(hash),
                quota_gb: input.quota_gb,
                min_keep_days: input.min_keep_days,
                max_keep_days: input.max_keep_days,
                show: input.show,
            });
            code = Some(VaultCode {
                origin: id,
                code: c,
            });
        }
    }
    store(shared, s).await?;
    Ok((view(shared).await, code))
}

/// `POST /vault/origins/{id}/code`: the previous code stops working.
pub(super) async fn origin_code(
    shared: &Arc<Shared>,
    id: String,
) -> Result<VaultCode, ControlError> {
    let mut s = shared.vault.settings();
    let Some(o) = s.origins.iter_mut().find(|o| o.id == id) else {
        return Err(ControlError::NotFound(format!("aucune origine « {id} »")));
    };
    let (code, hash) = new_code(&id)?;
    o.token_hash = Some(hash);
    store(shared, s).await?;
    info!(origin = %id, "vault: new pairing code");
    Ok(VaultCode { origin: id, code })
}

/// `DELETE /vault/origins/{id}?files=`.
pub(super) async fn delete_origin(
    shared: &Arc<Shared>,
    id: String,
    files: bool,
) -> Result<VaultView, ControlError> {
    let mut s = shared.vault.settings();
    let before = s.origins.len();
    let dir = shared.vault.dir_of(&s);
    s.origins.retain(|o| o.id != id);
    if s.origins.len() == before {
        return Err(ControlError::NotFound(format!("aucune origine « {id} »")));
    }
    if files && dir_overlaps_storage(shared, &dir).await {
        return Err(ControlError::Invalid(
            "le dossier de réception touche un dossier d'enregistrement de ce serveur : \
             supprimez l'origine sans ses fichiers, puis ses fichiers à la main"
                .to_owned(),
        ));
    }
    let cameras: Vec<String> = shared
        .vault
        .cameras
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|c| c.destination == destination_id(&id))
        .map(|c| c.id.clone())
        .collect();
    store(shared, s).await?;
    if files {
        let root = dir.join(&id);
        if !id.is_empty() {
            let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(root)).await;
        }
        if let Some(db) = &shared.database {
            for c in cameras {
                if let Ok(camera) = CameraId::new(c) {
                    let _ = db
                        .replace_received_events(&camera, i64::MIN, i64::MAX, &[])
                        .await;
                }
            }
        }
    }
    info!(origin = %id, files, "vault: origin removed");
    Ok(view(shared).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_never_takes_a_local_camera_id() {
        let local: HashSet<String> = ["maison__jardin", "garage"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert!(origin_collides("maison", &local));
        assert!(origin_collides("garage", &local));
        assert!(!origin_collides("chalet", &local));
        assert!(!origin_collides("mais", &local));
    }

    #[test]
    fn a_folder_with_other_files_is_never_an_origin() {
        let dir = tempfile::tempdir().expect("dir");
        assert!(foreign_folder(dir.path(), "photos").is_none());
        let root = dir.path().join("photos");
        std::fs::create_dir_all(&root).expect("mkdir");
        assert!(foreign_folder(dir.path(), "photos").is_none());
        std::fs::write(root.join("vacances.jpg"), b"x").expect("write");
        assert!(foreign_folder(dir.path(), "photos").is_some());
        // Files received before (origin removed, its files kept): taken again.
        std::fs::write(root.join(MANIFEST), b"{}").expect("write");
        assert!(foreign_folder(dir.path(), "photos").is_none());
    }

    #[test]
    fn a_receive_folder_never_overlaps_a_storage_destination() {
        let dir = tempfile::tempdir().expect("dir");
        let rec = dir.path().join("recordings");
        std::fs::create_dir_all(&rec).expect("mkdir");
        let roots = vec![rec.clone()];
        assert!(overlaps_storage(&rec, &roots));
        assert!(overlaps_storage(&rec.join("received"), &roots));
        assert!(overlaps_storage(&rec.join("jardin/x"), &roots));
        assert!(!overlaps_storage(&rec.join(".rustnvr/received"), &roots));
        assert!(overlaps_storage(dir.path(), &roots));
        assert!(!overlaps_storage(&dir.path().join("received"), &roots));
        // Through a link, still the same folder.
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&rec, &link).expect("symlink");
        assert!(overlaps_storage(&link.join("x"), &roots));
    }
}
