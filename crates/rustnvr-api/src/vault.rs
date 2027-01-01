//! Receiving the backups of other RustNVR (`/api/v1/vault`).
//!
//! A sender reaches `/api/v1/vault/{origin}/list|file/{*path}|free` with
//! `Authorization: Bearer <code>`, the pairing code of its origin (only its
//! SHA-256 is kept, compared in constant time). These routes are outside the
//! usual authentication ([`sender_route`]): a code never opens anything else,
//! nor another origin.
//!
//! On disk, `<dir>/<origin>/` holds what the sender sends, except the
//! recordings: `videos/<camera>/<day>/<file>` is kept under
//! `videos/<origin>__<camera>/<day>/<file>`, so that the received camera has
//! an identifier of its own (an origin has no `_`: no local camera is named
//! so) and the folder is a recording destination the index can read. The
//! sender only ever sees its own paths.
//!
//! The administration routes (`GET`/`PUT /vault`, `…/origins…`) follow the
//! usual authentication, for administrators only.

use crate::auth::Principal;
use crate::control::{VaultCode, VaultInput, VaultOriginInput, VaultView};
use crate::routes::{ApiError, control};
use crate::state::ApiState;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use futures::StreamExt as _;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt as _;

/// Largest file accepted from a sender: written to disk as it comes (never
/// held in memory), the quota of the origin bounds the total. A 4K segment
/// or a database copy may weigh hundreds of MB.
pub const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
/// Notes of the deletions refused (kept for `min_keep_days`), at the root of
/// the folder of an origin.
pub const TOMBSTONES: &str = ".deleted.jsonl";
const PART: &str = ".part";
const DAY_MS: i64 = 86_400_000;

/// What the receiver accepts, given by the application
/// ([`ApiState::set_vault`]); `None` there: receiving is off.
#[derive(Clone)]
pub struct VaultReceiver {
    /// Folder of the received files: `<dir>/<origin>/…`.
    pub dir: PathBuf,
    /// The origins allowed to send.
    pub origins: Vec<ReceiverOrigin>,
}

/// One origin allowed to send.
#[derive(Clone)]
pub struct ReceiverOrigin {
    /// Identifier.
    pub id: String,
    /// SHA-256 (hex) of its pairing code; `None`: no code given yet.
    pub token_hash: Option<String>,
    /// Bytes it may keep here.
    pub quota_bytes: Option<u64>,
    /// Deletions of files younger than this many days are refused.
    pub min_keep_days: Option<u32>,
}

impl std::fmt::Debug for VaultReceiver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultReceiver")
            .field("dir", &self.dir)
            .field(
                "origins",
                &self.origins.iter().map(|o| &o.id).collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// What the receiver runs with: its settings and the bytes each origin uses
/// (counted once, then kept up to date).
#[derive(Default)]
pub(crate) struct VaultState {
    receiver: Option<Arc<VaultReceiver>>,
    used: HashMap<String, u64>,
}

/// The shared [`VaultState`].
pub(crate) type SharedVault = Mutex<VaultState>;

/// A new pairing code for `origin` and the SHA-256 kept of it:
/// `rnvr1.<origin>.<32 random bytes, base64url>`.
pub fn new_code(origin: &str) -> Result<(String, String), String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let code = format!(
        "rnvr1.{origin}.{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    );
    let hash = crate::auth::token_hash(&code);
    Ok((code, hash))
}

/// The identifier of camera `camera` of `origin` here: `<origin>__<camera>`
/// (`None` when it would not be a valid camera identifier).
///
/// The camera name sent by an origin is validated on its own: it must not
/// hold the `__` separator (which would collide with the origin/camera split
/// and let one origin index an arbitrary camera name under another origin's
/// id), nor `.`/`..`, and only camera characters.
pub fn received_camera_id(origin: &str, camera: &str) -> Option<String> {
    if camera.is_empty()
        || camera.contains("__")
        || camera.contains('/')
        || camera.contains('\\')
        || camera == "."
        || camera == ".."
        || !camera
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
    {
        return None;
    }
    let id = format!("{origin}__{camera}");
    rustnvr_core::CameraId::new(id.as_str()).ok()?;
    Some(id)
}

/// Whether `path` is a route of a sender (`/api/v1/vault/<origin>/list`,
/// `…/free`, `…/file/…`), checked by its own token.
pub fn sender_route(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/v1/vault/") else {
        return false;
    };
    let Some((origin, what)) = rest.split_once('/') else {
        return false;
    };
    !origin.is_empty()
        && origin != "origins"
        && (what == "list" || what == "free" || what.starts_with("file/"))
}

/// A path as the sender gives it: relative, plain.
fn plain_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains('\0')
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
        && !path.ends_with(PART)
        && path != TOMBSTONES
}

/// The path on disk (under `<dir>/<origin>`) of `path` as the sender names
/// it; `None` when refused.
fn to_disk(origin: &str, path: &str) -> Option<String> {
    if !plain_path(path) {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.first() == Some(&"videos") {
        // `videos/<camera>/<day>/<file>` only.
        let [_, camera, day, file] = parts.as_slice() else {
            return None;
        };
        let id = received_camera_id(origin, camera)?;
        return Some(format!("videos/{id}/{day}/{file}"));
    }
    Some(path.to_owned())
}

/// Whether the sender rewrites `disk` by design (its manifest, the events of
/// a day still changing): replaced at will, never protected by
/// `min_keep_days`.
fn rewritten_by_sender(disk: &str) -> bool {
    disk == MANIFEST || disk.starts_with("events/")
}

/// Name of the manifest of a sender, at the root of its folder.
const MANIFEST: &str = "rustnvr-backup.json";

/// The folder (under `<dir>/<origin>`) a listing of `prefix` walks from:
/// the deepest folder the prefix names, every part checked like a file
/// path. `None`: nothing to list.
fn list_start(origin: &str, prefix: &str) -> Option<String> {
    let start_rel = prefix.rsplit_once('/').map_or("", |(d, _)| d);
    if start_rel.is_empty() {
        return Some(String::new());
    }
    // Every part plain: no `..`, `.`, empty part, absolute path or `\`.
    if !plain_path(start_rel) {
        return None;
    }
    let parts: Vec<&str> = start_rel.split('/').collect();
    match parts.as_slice() {
        ["videos", camera, rest @ ..] => {
            let id = received_camera_id(origin, camera)?;
            Some(
                std::iter::once("videos")
                    .chain(std::iter::once(id.as_str()))
                    .chain(rest.iter().copied())
                    .collect::<Vec<_>>()
                    .join("/"),
            )
        }
        _ => Some(start_rel.to_owned()),
    }
}

/// The path as the sender names it of `disk` (under `<dir>/<origin>`).
fn from_disk(origin: &str, disk: &str) -> Option<String> {
    match disk.strip_prefix("videos/") {
        Some(rest) => {
            let (id, rest) = rest.split_once('/')?;
            let camera = id.strip_prefix(origin)?.strip_prefix("__")?;
            Some(format!("videos/{camera}/{rest}"))
        }
        None => Some(disk.to_owned()),
    }
}

/// Files under `root` (dot files of the receiver and `.part` left out), as
/// `(relative path, bytes)`. Blocking.
fn walk(root: &FsPath, start: &FsPath) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![start.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(meta) = e.metadata() else { continue };
            let path = e.path();
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            let Some(rel) = path.strip_prefix(root).ok().and_then(|r| {
                let parts: Option<Vec<&str>> = r.iter().map(|p| p.to_str()).collect();
                parts.map(|p| p.join("/"))
            }) else {
                continue;
            };
            if meta.is_file() && !rel.ends_with(PART) && rel != TOMBSTONES {
                out.push((rel, meta.len()));
            }
        }
    }
    out
}

/// Bytes kept by an origin (its folder walked). Blocking.
pub(crate) fn used_bytes(root: &FsPath) -> u64 {
    walk(root, root).iter().map(|(_, b)| b).sum()
}

/// Removes the folders left empty from `dir` up to `root` (excluded).
fn remove_empty_dirs(root: &FsPath, mut dir: Option<&FsPath>) {
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

impl ApiState {
    /// Sets what the receiver accepts (`None`: receiving off).
    pub fn set_vault(&self, receiver: Option<VaultReceiver>) {
        let mut v = self.vault.lock().unwrap_or_else(|e| e.into_inner());
        v.receiver = receiver.map(Arc::new);
        v.used.clear();
    }

    fn vault_receiver(&self) -> Option<Arc<VaultReceiver>> {
        self.vault
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .receiver
            .clone()
    }
}

/// Drops the refused-deletion notes of `disk`, if any: a file sent back is
/// no longer waiting to be deleted by the hourly cleanup.
fn drop_tombstone(root: &FsPath, disk: &str) {
    let notes = root.join(TOMBSTONES);
    let Ok(text) = std::fs::read_to_string(&notes) else {
        return;
    };
    let mut left = Vec::new();
    for line in text.lines() {
        let Ok(t) = serde_json::from_str::<Tombstone>(line) else {
            continue;
        };
        if t.path == disk {
            continue;
        }
        left.push(line.to_owned());
    }
    let rest = if left.is_empty() {
        String::new()
    } else {
        left.join("\n") + "\n"
    };
    let _ = if rest.is_empty() {
        std::fs::remove_file(&notes)
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&notes)
                .and_then(|mut f| std::io::Write::write_all(&mut f, rest.as_bytes()))
                .map(|_| ())
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&notes, rest).map(|_| ())
        }
    };
}

/// The receiver and the origin a request may act on, its token checked.
fn authorize(
    state: &ApiState,
    origin: &str,
    headers: &HeaderMap,
) -> Result<(Arc<VaultReceiver>, ReceiverOrigin), ApiError> {
    let Some(receiver) = state.vault_receiver() else {
        return Err(ApiError::not_found(
            "la réception des sauvegardes est désactivée",
        ));
    };
    let refused = || {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "code de l'origine refusé",
        )
    };
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .ok_or_else(refused)?;
    let hash = crate::auth::token_hash(token);
    let found = receiver.origins.iter().find(|o| o.id == origin);
    // Compared even for an unknown origin: the time says nothing.
    let expected = found.and_then(|o| o.token_hash.as_deref()).unwrap_or("");
    let ok = crate::auth::constant_time_eq(hash.as_bytes(), expected.as_bytes());
    match found {
        Some(o) if ok && !expected.is_empty() => Ok((receiver.clone(), o.clone())),
        _ => Err(refused()),
    }
}

/// `GET …/list` query.
#[derive(Deserialize)]
pub(crate) struct ListQuery {
    #[serde(default)]
    prefix: String,
}

/// A file listed for a sender.
#[derive(Serialize)]
pub(crate) struct ListedFile {
    path: String,
    bytes: u64,
}

/// `GET /vault/{origin}/list?prefix=`: the files of the origin, named as it
/// names them.
pub(crate) async fn list(
    State(state): State<Arc<ApiState>>,
    Path(origin): Path<String>,
    Query(q): Query<ListQuery>,
    headers: HeaderMap,
) -> Result<Json<Vec<ListedFile>>, ApiError> {
    let (receiver, o) = authorize(&state, &origin, &headers)?;
    let root = receiver.dir.join(&o.id);
    // Walk from the deepest folder the prefix names, inside the folder of
    // the origin only.
    let Some(start_disk) = list_start(&o.id, &q.prefix) else {
        return Ok(Json(Vec::new()));
    };
    let start = root.join(&start_disk);
    if !start.starts_with(&root) {
        return Ok(Json(Vec::new()));
    }
    let origin_id = o.id.clone();
    let prefix = q.prefix.clone();
    let files = tokio::task::spawn_blocking(move || {
        let mut out: Vec<ListedFile> = walk(&root, &start)
            .into_iter()
            .filter_map(|(rel, bytes)| {
                let path = from_disk(&origin_id, &rel)?;
                path.starts_with(&prefix)
                    .then_some(ListedFile { path, bytes })
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(files))
}

/// Bytes used by `origin`, counted once.
async fn used(state: &ApiState, receiver: &VaultReceiver, origin: &str) -> u64 {
    let known = state
        .vault
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .used
        .get(origin)
        .copied();
    if let Some(n) = known {
        return n;
    }
    let root = receiver.dir.join(origin);
    let n = tokio::task::spawn_blocking(move || used_bytes(&root))
        .await
        .unwrap_or(0);
    state
        .vault
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .used
        .entry(origin.to_owned())
        .or_insert(n);
    n
}

fn add_used(state: &ApiState, origin: &str, delta: i64) {
    let mut v = state.vault.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = v.used.get_mut(origin) {
        *n = n.saturating_add_signed(delta);
    }
}

fn insufficient(message: &str) -> ApiError {
    ApiError::new(
        StatusCode::INSUFFICIENT_STORAGE,
        "insufficient_storage",
        message,
    )
}

/// `PUT /vault/{origin}/file/{*path}`: written as `.part`, synced, renamed;
/// refused (507) beyond the quota of the origin, and (409) when it would
/// replace a file its deletion would not remove yet (`min_keep_days`).
pub(crate) async fn put_file(
    State(state): State<Arc<ApiState>>,
    Path((origin, path)): Path<(String, String)>,
    headers: HeaderMap,
    req: Request,
) -> Result<StatusCode, ApiError> {
    let (receiver, o) = authorize(&state, &origin, &headers)?;
    let disk = to_disk(&o.id, &path).ok_or_else(|| ApiError::bad_request("chemin refusé"))?;
    let root = receiver.dir.join(&o.id);
    let dest = root.join(&disk);
    // Replacing a received file is allowed only when deleting it would be:
    // a sender must not erase a recording younger than `min_keep_days` by
    // writing over it.
    if let Some(days) = o.min_keep_days
        && !rewritten_by_sender(&disk)
    {
        let check = dest.clone();
        let now = crate::state::unix_ms(std::time::SystemTime::now());
        let kept = tokio::task::spawn_blocking(move || kept_for(&check, days, now))
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?;
        if kept {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "conflict",
                "fichier déjà reçu, gardé encore (durée minimale de conservation)",
            ));
        }
    }
    let old = tokio::fs::metadata(&dest).await.map_or(0, |m| m.len());
    let mut room = MAX_FILE;
    if let Some(quota) = o.quota_bytes {
        let used = used(&state, &receiver, &o.id).await;
        // Replacing an existing file reuses its current bytes. Subtract them
        // before applying the quota, avoiding `quota + old` overflow and
        // leaving exactly the room available for the replacement body.
        let used_without_old = used.saturating_sub(old);
        room = room.min(quota.saturating_sub(used_without_old));
    }
    let announced = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if announced.is_some_and(|n| n > room) {
        return Err(if announced.is_some_and(|n| n > MAX_FILE) {
            ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "fichier trop gros",
            )
        } else {
            insufficient("quota de l'origine atteint")
        });
    }
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|e| ApiError::internal(format!("dossier de réception : {e}")))?;
    }
    let mut part = dest.clone().into_os_string();
    part.push(PART);
    let part = PathBuf::from(part);
    let written = async {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&part)
            .await
            .map_err(|e| ApiError::internal(format!("écriture : {e}")))?;
        let mut body = req.into_body().into_data_stream();
        let mut n = 0u64;
        while let Some(piece) = body.next().await {
            let piece = piece.map_err(|_| ApiError::bad_request("envoi interrompu"))?;
            n += piece.len() as u64;
            if n > room {
                return Err(if n > MAX_FILE {
                    ApiError::new(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "too_large",
                        "fichier trop gros",
                    )
                } else {
                    insufficient("quota de l'origine atteint")
                });
            }
            file.write_all(&piece)
                .await
                .map_err(|e| ApiError::internal(format!("écriture : {e}")))?;
        }
        file.sync_all()
            .await
            .map_err(|e| ApiError::internal(format!("écriture : {e}")))?;
        drop(file);
        tokio::fs::rename(&part, &dest)
            .await
            .map_err(|e| ApiError::internal(format!("écriture : {e}")))?;
        // A file sent back is no longer a refused deletion: drop its tombstone
        // so it is not deleted later by the hourly cleanup.
        let root = root.clone();
        let disk = disk.clone();
        tokio::task::spawn_blocking(move || drop_tombstone(&root, &disk));
        Ok(n)
    }
    .await;
    let n = match written {
        Ok(n) => n,
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
    };
    add_used(
        &state,
        &o.id,
        i64::try_from(n).unwrap_or(i64::MAX) - i64::try_from(old).unwrap_or(0),
    );
    if let Some(c) = state.control.get().cloned() {
        // Indexing, importing: after the answer, never in the way of the sender.
        tokio::spawn(async move { c.vault_received(o.id, path, dest).await });
    }
    Ok(StatusCode::CREATED)
}

/// `GET /vault/{origin}/file/{*path}`.
pub(crate) async fn get_file(
    State(state): State<Arc<ApiState>>,
    Path((origin, path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (receiver, o) = authorize(&state, &origin, &headers)?;
    let disk = to_disk(&o.id, &path).ok_or_else(|| ApiError::bad_request("chemin refusé"))?;
    let file = tokio::fs::File::open(receiver.dir.join(&o.id).join(disk))
        .await
        .map_err(|_| ApiError::not_found("absent"))?;
    Ok((
        [(header::CONTENT_TYPE, "application/octet-stream")],
        Body::from_stream(tokio_util::io::ReaderStream::new(file)),
    )
        .into_response())
}

/// A deletion refused, noted in [`TOMBSTONES`].
#[derive(Serialize, Deserialize)]
pub struct Tombstone {
    /// Path under `<dir>/<origin>`.
    pub path: String,
    /// When it was asked (milliseconds since the Unix epoch).
    pub asked_ms: i64,
}

/// Age reference of a received file: the start in its name for a segment,
/// else its modification time (milliseconds since the Unix epoch).
pub fn file_time_ms(path: &FsPath) -> Option<i64> {
    let name = path.file_name()?.to_str()?;
    if let Some(ms) = rustnvr_recorder::store::parse_segment_start_ms(name) {
        return Some(ms);
    }
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(crate::state::unix_ms(modified))
}

/// Whether `path` exists and is younger than `days` days at `now_ms`: its
/// deletion (or replacement) is refused. Blocking.
fn kept_for(path: &FsPath, days: u32, now_ms: i64) -> bool {
    path.is_file() && file_time_ms(path).is_some_and(|t| t > now_ms - i64::from(days) * DAY_MS)
}

/// `DELETE /vault/{origin}/file/{*path}`: deleted, or kept (202, noted)
/// while younger than the `min_keep_days` of the origin.
pub(crate) async fn delete_file(
    State(state): State<Arc<ApiState>>,
    Path((origin, path)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let (receiver, o) = authorize(&state, &origin, &headers)?;
    let disk = to_disk(&o.id, &path).ok_or_else(|| ApiError::bad_request("chemin refusé"))?;
    let root = receiver.dir.join(&o.id);
    let file = root.join(&disk);
    let now = crate::state::unix_ms(std::time::SystemTime::now());
    let keep = o.min_keep_days;
    let outcome = tokio::task::spawn_blocking(move || -> Result<(StatusCode, u64), String> {
        let Ok(meta) = std::fs::metadata(&file) else {
            return Ok((StatusCode::NO_CONTENT, 0));
        };
        if let Some(days) = keep
            && kept_for(&file, days, now)
        {
            let line = serde_json::to_string(&Tombstone {
                path: disk,
                asked_ms: now,
            })
            .map_err(|e| e.to_string())?;
            use std::io::Write as _;
            let mut notes = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(root.join(TOMBSTONES))
                .map_err(|e| e.to_string())?;
            writeln!(notes, "{line}").map_err(|e| e.to_string())?;
            return Ok((StatusCode::ACCEPTED, 0));
        }
        std::fs::remove_file(&file).map_err(|e| e.to_string())?;
        remove_empty_dirs(&root, file.parent());
        Ok((StatusCode::NO_CONTENT, meta.len()))
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(ApiError::internal)?;
    if outcome.1 > 0 {
        add_used(&state, &o.id, -i64::try_from(outcome.1).unwrap_or(0));
    }
    Ok(outcome.0)
}

/// `GET /vault/{origin}/free` answer.
#[derive(Serialize)]
pub(crate) struct Free {
    free_bytes: Option<u64>,
}

/// `GET /vault/{origin}/free`: what is left of the quota, or of the disk.
pub(crate) async fn free(
    State(state): State<Arc<ApiState>>,
    Path(origin): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Free>, ApiError> {
    let (receiver, o) = authorize(&state, &origin, &headers)?;
    let dir = receiver.dir.clone();
    let disk = tokio::task::spawn_blocking(move || {
        let _ = std::fs::create_dir_all(&dir);
        rustix::fs::statvfs(&dir)
            .ok()
            .map(|s| s.f_bavail.saturating_mul(s.f_frsize))
    })
    .await
    .ok()
    .flatten();
    let free_bytes = match o.quota_bytes {
        Some(q) => {
            let left = q.saturating_sub(used(&state, &receiver, &o.id).await);
            Some(disk.map_or(left, |d| d.min(left)))
        }
        None => disk,
    };
    Ok(Json(Free { free_bytes }))
}

type Admin = Option<axum::Extension<Principal>>;

fn admin_only(principal: &Admin) -> Result<(), ApiError> {
    if principal.as_ref().is_some_and(|p| !p.admin()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "la réception des sauvegardes est réservée aux administrateurs",
        ));
    }
    Ok(())
}

/// `GET /vault`.
pub(crate) async fn view(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
) -> Result<Json<VaultView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.vault().await?))
}

/// `PUT /vault`.
pub(crate) async fn set(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<VaultInput>,
) -> Result<Json<VaultView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.set_vault(input).await?))
}

/// `POST /vault/origins` answer: the view and the code, given once.
#[derive(Serialize)]
pub(crate) struct Created {
    #[serde(flatten)]
    view: VaultView,
    origin: String,
    code: String,
}

/// `POST /vault/origins`.
pub(crate) async fn create_origin(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<VaultOriginInput>,
) -> Result<Response, ApiError> {
    admin_only(&principal)?;
    let (view, code) = control(&state)?.save_vault_origin(None, input).await?;
    let code = code.ok_or_else(|| ApiError::internal("pas de code"))?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Created {
            view,
            origin: code.origin,
            code: code.code,
        }),
    )
        .into_response())
}

/// `PUT /vault/origins/{id}`.
pub(crate) async fn update_origin(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
    Json(input): Json<VaultOriginInput>,
) -> Result<Json<VaultView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(
        control(&state)?.save_vault_origin(Some(id), input).await?.0,
    ))
}

/// `POST /vault/origins/{id}/code`.
pub(crate) async fn origin_code(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    admin_only(&principal)?;
    let code: VaultCode = control(&state)?.vault_origin_code(id).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(code)).into_response())
}

/// `DELETE /vault/origins/{id}` query.
#[derive(Deserialize)]
pub(crate) struct DeleteQuery {
    #[serde(default)]
    files: bool,
}

/// `DELETE /vault/origins/{id}?files=true|false`.
pub(crate) async fn delete_origin(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> Result<Json<VaultView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(
        control(&state)?.delete_vault_origin(id, q.files).await?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sender_routes_only() {
        assert!(sender_route("/api/v1/vault/maison/list"));
        assert!(sender_route("/api/v1/vault/maison/free"));
        assert!(sender_route("/api/v1/vault/maison/file/videos/a/b/c.mp4"));
        assert!(!sender_route("/api/v1/vault"));
        assert!(!sender_route("/api/v1/vault/origins"));
        assert!(!sender_route("/api/v1/vault/origins/list"));
        assert!(!sender_route("/api/v1/vault/maison/code"));
        assert!(!sender_route("/api/v1/cameras"));
    }

    #[test]
    fn video_paths_are_translated_both_ways() {
        let p = "videos/jardin/2026-12-31/20261231T101500.000Z.mp4";
        let d = to_disk("maison", p).expect("disk");
        assert_eq!(
            d,
            "videos/maison__jardin/2026-12-31/20261231T101500.000Z.mp4"
        );
        assert_eq!(from_disk("maison", &d).as_deref(), Some(p));
        assert_eq!(
            to_disk("maison", "config/x.rnvrbak").as_deref(),
            Some("config/x.rnvrbak")
        );
        for bad in [
            "../x",
            "a/../b",
            "/x",
            "a//b",
            "videos/a/b",
            "videos/a/b/c/d",
            "x.part",
            TOMBSTONES,
            "a\\b",
        ] {
            assert!(to_disk("maison", bad).is_none(), "{bad}");
        }
        // Another origin's cameras are not ours.
        assert!(from_disk("maison", "videos/autre__jardin/d/f.mp4").is_none());
    }

    #[test]
    fn codes_are_hashed() {
        let (code, hash) = new_code("maison").expect("code");
        assert!(code.starts_with("rnvr1.maison."));
        assert_eq!(code.len(), "rnvr1.maison.".len() + 43);
        assert_eq!(hash, crate::auth::token_hash(&code));
        assert_ne!(new_code("maison").expect("code").0, code);
    }

    #[test]
    fn listing_stays_in_the_folder_of_the_origin() {
        assert_eq!(list_start("maison", "").as_deref(), Some(""));
        assert_eq!(list_start("maison", "videos/").as_deref(), Some("videos"));
        assert_eq!(
            list_start("maison", "videos/jardin/2026-12-31/").as_deref(),
            Some("videos/maison__jardin/2026-12-31")
        );
        for bad in [
            "videos/jardin/../../../x/",
            "videos/jardin/../",
            "videos/jardin//x/",
            "videos/jardin/./",
            "../x/",
            "/etc/",
            "videos/../../x/",
        ] {
            assert_eq!(list_start("maison", bad), None, "{bad}");
        }
    }

    #[test]
    fn only_sender_files_are_rewritable_while_kept() {
        assert!(rewritten_by_sender("rustnvr-backup.json"));
        assert!(rewritten_by_sender("events/jardin/2026-12-31.jsonl"));
        assert!(!rewritten_by_sender(
            "videos/maison__jardin/2026-12-31/x.mp4"
        ));
        assert!(!rewritten_by_sender("db/rustnvr-db-1.sqlite.rnvr"));
        let dir = tempfile::tempdir().expect("dir");
        let seg = dir.path().join("20261231T101500.250Z.mp4");
        std::fs::write(&seg, b"x").expect("write");
        let start = rustnvr_recorder::store::parse_segment_start_ms("20261231T101500.250Z.mp4")
            .expect("start");
        assert!(kept_for(&seg, 7, start + DAY_MS));
        assert!(!kept_for(&seg, 7, start + 8 * DAY_MS));
        assert!(!kept_for(&dir.path().join("absent.mp4"), 7, start));
    }

    #[test]
    fn received_camera_rejects_bad_names() {
        assert_eq!(
            received_camera_id("maison", "jardin"),
            Some("maison__jardin".to_owned())
        );
        // The separator is refused: an origin cannot index `a` under `maison__a`
        // through a camera named `maison__a`.
        assert_eq!(received_camera_id("maison", "maison__a"), None);
        assert_eq!(received_camera_id("maison", "a/b"), None);
        assert_eq!(received_camera_id("maison", ".."), None);
        assert_eq!(received_camera_id("maison", "."), None);
        assert_eq!(received_camera_id("maison", ""), None);
        assert_eq!(received_camera_id("maison", "Jardin"), None);
    }
}
