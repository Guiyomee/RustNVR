//! Route table and REST handlers of `/api/v1`.

use crate::control::{CameraInput, ControlError, DestinationInput, NvrControl};
use crate::dto::{
    CameraDto, CapabilitiesDto, DestinationDto, ErrorBody, ErrorDetail, ProbeDto, ProbedStreamDto,
    ProbedVideoDto, RecordingDto, StorageDto, SystemDto,
};
use crate::recordings::{self, MAX_RANGE_MS, parse_segment_name, valid_day};
use crate::state::ApiState;
use crate::{auth, detection, ingress, live, storage, ws};
use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::handler::HandlerWithoutStateExt as _;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Router, middleware};
use rustnvr_core::config::RtspTransport;
use rustnvr_core::{CameraId, RtspTarget, Secret};
use rustnvr_stream::{SessionOptions, probe};
use serde::Deserialize;
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt as _;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

/// How long the storage figures are kept, read from the segment index.
const STORAGE_CACHE: Duration = Duration::from_secs(30);
/// Same, when they come from a walk through the files (no database).
const STORAGE_CACHE_WALKED: Duration = Duration::from_secs(300);

/// An API error rendered as `{"error": {...}}`.
pub(crate) struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }
    pub(crate) fn unavailable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message)
    }
    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }
    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }
    /// HTTP status of the error.
    pub(crate) fn status(&self) -> StatusCode {
        self.status
    }
    /// Message of the error.
    pub(crate) fn message(&self) -> &str {
        &self.message
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: ErrorDetail {
                code: self.code,
                message: self.message,
            },
        };
        (self.status, Json(body)).into_response()
    }
}

/// `GET /api/v1/health`: answers while the server runs (container
/// health check): `{"status":"ok"}`. Public and reveals nothing.
async fn health() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"status":"ok"}"#,
    )
}

async fn capabilities(State(state): State<Arc<ApiState>>) -> Json<CapabilitiesDto> {
    Json(CapabilitiesDto {
        api_version: 1,
        live_video: true,
        live_transcode: state.live_settings().transcode,
        discovery: true,
        live_webrtc: true,
        restream_port: state.restream().map(|(port, _)| port),
        restream_local_only: state.restream().is_some_and(|(_, local)| local),
        snapshots: state.ffmpeg_ok(),
        events: state.database.get().is_some(),
        motion_detection: state.database.get().is_some()
            && state.control.get().is_some()
            && state.ffmpeg_ok(),
        camera_management: state.control.get().is_some(),
        camera_probe: true,
        recordings: true,
        export: state.ffmpeg_ok(),
        protect: state.database.get().is_some(),
        bookmarks: state.database.get().is_some(),
        journeys: state.database.get().is_some(),
        retention: state.control.get().is_some(),
        settings_write: state.control.get().is_some(),
        mqtt: state.control.get().is_some(),
        ai: state
            .ai_provider
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_some(),
        users: state.database.get().is_some(),
        audit: state.database.get().is_some(),
        usage: state.database.get().is_some(),
        backup: state.control.get().is_some(),
        backup_jobs: state.control.get().is_some() && state.database.get().is_some(),
        restore: state.control.get().is_some(),
        rclone: state.control.get().is_some()
            && state.database.get().is_some()
            && state.rclone_ok(),
        vault: state.control.get().is_some() && state.database.get().is_some(),
        ptz: state.control.get().is_some(),
        talk: state.control.get().is_some(),
        usb_cameras: cfg!(target_os = "linux") && state.control.get().is_some(),
        power: true,
        mcp: state.mcp_available() && state.mcp().enabled,
        mcp_available: state.mcp_available(),
    })
}

async fn system(State(state): State<Arc<ApiState>>) -> Json<SystemDto> {
    Json(state.system_dto())
}

/// `GET /cameras`: the cameras this account sees.
async fn cameras(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<auth::Principal>>,
) -> Json<Vec<CameraDto>> {
    Json(
        state
            .cameras()
            .iter()
            .filter(|c| auth::sees(principal.as_ref(), c.id.as_str()))
            .map(|c| state.camera_dto_for(c, principal.as_deref()))
            .collect(),
    )
}

pub(crate) fn control(state: &ApiState) -> Result<Arc<dyn NvrControl>, ApiError> {
    state
        .control
        .get()
        .cloned()
        .ok_or_else(|| ApiError::unavailable("camera management is not available on this server"))
}

impl From<ControlError> for ApiError {
    fn from(e: ControlError) -> Self {
        let (status, code) = match &e {
            ControlError::Invalid(_) => (StatusCode::BAD_REQUEST, "bad_request"),
            ControlError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            ControlError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            ControlError::ReadOnly(_) => (StatusCode::CONFLICT, "read_only"),
            ControlError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        ApiError::new(status, code, e.to_string())
    }
}

fn camera_dto_or_404(state: &ApiState, id: &str) -> Result<Json<CameraDto>, ApiError> {
    let c = state
        .camera(id)
        .ok_or_else(|| ApiError::not_found(format!("no camera {id:?}")))?;
    Ok(Json(state.camera_dto(&c)))
}

/// `POST /cameras`: JSON body only, so that a page from another site cannot
/// submit it without a CORS preflight (which this server never grants).
/// With `copy_from`, the new camera takes the detection settings of that
/// camera (its zones, masks and lines only with `copy_zones`) and the
/// viewer accounts that see it.
async fn create_camera(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<CameraInput>,
) -> Result<(StatusCode, Json<CameraDto>), ApiError> {
    let id = input.id.clone().unwrap_or_default();
    let control = control(&state)?;
    // Read before creating: an unknown source creates nothing.
    let copy = match input.copy_from.as_deref() {
        Some(source) => {
            let source = state
                .camera(source)
                .ok_or_else(|| ApiError::not_found(format!("no camera {source:?}")))?
                .id;
            let mut settings = control.motion(source.as_str().to_owned()).await?;
            if !input.copy_zones {
                settings.zones.clear();
                settings.masks.clear();
                settings.lines.clear();
            }
            Some((source, settings))
        }
        None => None,
    };
    control.create(input).await?;
    if let Some((source, settings)) = copy {
        copy_camera(&state, control.as_ref(), source.as_str(), &id, settings).await;
    }
    Ok((StatusCode::CREATED, camera_dto_or_404(&state, &id)?))
}

/// Gives camera `id`, just created as a copy of `source`, the detection
/// settings `settings`, the webhooks limited to `source` and the viewer
/// accounts that see it. The camera exists already: a failure here is
/// logged, not returned.
async fn copy_camera(
    state: &ApiState,
    control: &dyn NvrControl,
    source: &str,
    id: &str,
    settings: rustnvr_core::MotionSettings,
) {
    if let Err(e) = detection::apply_motion(state, id.to_owned(), settings).await {
        tracing::warn!(camera = %id, %source, error = %e.message(), "copy: detection settings not copied");
    }
    // Webhooks for every camera (no list) already cover the copy.
    let mut hooks = control.webhooks().await;
    let mut widened = 0;
    for hook in &mut hooks {
        if hook.cameras.iter().any(|c| c == source) && !hook.cameras.iter().any(|c| c == id) {
            hook.cameras.push(id.to_owned());
            widened += 1;
        }
    }
    if widened > 0 {
        match control.set_webhooks(hooks).await {
            Ok(()) => {
                tracing::info!(camera = %id, %source, webhooks = widened, "copy: webhooks widened");
            }
            Err(e) => {
                tracing::warn!(camera = %id, %source, error = %e, "copy: webhooks not widened");
            }
        }
    }
    if let Some(db) = state.database.get() {
        match db.copy_camera_access(source, id).await {
            Ok(n) => tracing::info!(camera = %id, %source, accounts = n, "camera copied"),
            Err(e) => {
                tracing::warn!(camera = %id, %source, error = %e, "copy: viewer accounts not copied");
            }
        }
    }
}

async fn update_camera(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(input): Json<CameraInput>,
) -> Result<Json<CameraDto>, ApiError> {
    if input.copy_from.is_some() {
        return Err(ApiError::bad_request(
            "copy_from ne sert qu'à la création d'une caméra",
        ));
    }
    control(&state)?.update(id.clone(), input).await?;
    camera_dto_or_404(&state, &id)
}

async fn delete_camera(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    control(&state)?.delete(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Connection test parameters (`POST /cameras/probe`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeInput {
    url: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<Secret>,
    #[serde(default)]
    transport: RtspTransport,
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

async fn run_probe(
    state: &ApiState,
    target: RtspTarget,
    mut opts: SessionOptions,
) -> Result<Json<ProbeDto>, ApiError> {
    opts.connect_timeout = PROBE_TIMEOUT;
    opts.stall_timeout = PROBE_TIMEOUT;
    // Video only for the preview (as for the recording when sound is off).
    let preview_target = (
        target.clone(),
        SessionOptions {
            audio: false,
            ..opts.clone()
        },
    );
    let report = probe(&target, &opts, true).await.map_err(|e| {
        let message = match e.status_code() {
            Some(401) => "la caméra refuse l'identifiant ou le mot de passe (401)".to_owned(),
            Some(404) => "chemin RTSP inconnu de la caméra (404)".to_owned(),
            _ => e.summary(),
        };
        ApiError::new(StatusCode::BAD_GATEWAY, "probe_failed", message)
    })?;
    let preview = (report.video.is_some() && state.ffmpeg_ok())
        .then(|| {
            state.previews.register(crate::preview::PreviewSource::Rtsp(
                preview_target.0,
                preview_target.1,
            ))
        })
        .flatten()
        .map(|token| format!("/api/v1/cameras/preview/{token}"));
    Ok(Json(ProbeDto {
        preview,
        streams: report
            .streams
            .into_iter()
            .map(|s| ProbedStreamDto {
                media: s.media,
                encoding: s.encoding,
                clock_rate: s.clock_rate,
            })
            .collect(),
        selected: report.selected,
        video: report.video.map(|v| ProbedVideoDto {
            codec: v.codec.to_string(),
            rfc6381_codec: v.rfc6381_codec,
            width: v.width,
            height: v.height,
            time_to_key_frame_ms: u64::try_from(v.time_to_key_frame.as_millis())
                .unwrap_or(u64::MAX),
        }),
    }))
}

async fn probe_url(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<ProbeInput>,
) -> Result<Json<ProbeDto>, ApiError> {
    let target = RtspTarget::parse(&input.url, input.username.as_deref(), input.password)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let opts = SessionOptions {
        transport: input.transport,
        ..SessionOptions::default()
    };
    run_probe(&state, target, opts).await
}

async fn probe_camera(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Json<ProbeDto>, ApiError> {
    let (target, opts) = control(&state)?
        .target(id.clone())
        .await
        .ok_or_else(|| ApiError::not_found(format!("no camera {id:?}")))?;
    run_probe(&state, target, opts).await
}

/// `GET /cameras/{id}` (a camera this account does not see is refused
/// before, by `auth::require_auth`).
async fn camera(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<auth::Principal>>,
    Path(id): Path<String>,
) -> Result<Json<CameraDto>, ApiError> {
    let c = state
        .camera(&id)
        .ok_or_else(|| ApiError::not_found(format!("no camera {id:?}")))?;
    Ok(Json(state.camera_dto_for(&c, principal.as_deref())))
}

#[derive(Deserialize)]
pub(crate) struct RangeQuery {
    pub(crate) from: i64,
    pub(crate) to: i64,
}

pub(crate) async fn camera_recordings(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Query(q): Query<RangeQuery>,
) -> Result<Json<Vec<RecordingDto>>, ApiError> {
    Ok(Json(recordings_in(&state, id, q).await?))
}

/// The recordings of camera `id` over a period (at most 7 days; the caller
/// checks the account sees the camera).
pub(crate) async fn recordings_in(
    state: &Arc<ApiState>,
    id: String,
    q: RangeQuery,
) -> Result<Vec<RecordingDto>, ApiError> {
    if state.camera(&id).is_none() {
        return Err(ApiError::not_found(format!("no camera {id:?}")));
    }
    if q.to <= q.from || q.to - q.from > MAX_RANGE_MS {
        return Err(ApiError::bad_request(
            "`to` must be after `from`, at most 7 days later",
        ));
    }
    if let Some(list) = recordings::list_indexed(state, &id, q.from, q.to).await {
        return Ok(list);
    }
    let state = state.clone();
    tokio::task::spawn_blocking(move || recordings::list(&state, &id, q.from, q.to))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))
}

/// `GET /cameras/{id}/playlist.m3u8?from=&to=`: HLS playlist of the recordings
/// of the period, for gapless playback (and Safari / iPhone).
async fn camera_playlist(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Query(q): Query<RangeQuery>,
) -> Result<Response, ApiError> {
    let list = recordings_in(&state, id, q).await?;
    let roots: Vec<(String, std::path::PathBuf)> = state
        .destinations()
        .into_iter()
        .map(|d| (d.id, d.root))
        .collect();
    let segments = tokio::task::spawn_blocking(move || {
        list.into_iter()
            .filter_map(|r| {
                // `/api/v1/recordings/<dest>/<camera>/<day>/<file>`
                let rest = r.url.strip_prefix("/api/v1/recordings/")?;
                let (dest, path) = rest.split_once('/')?;
                let root = &roots.iter().find(|(d, _)| d == dest)?.1;
                let init = recordings::init_length(&root.join(path))?;
                Some((r, init))
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?;
    if segments.is_empty() {
        return Err(ApiError::not_found("no recording in this period"));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        recordings::hls_playlist(&segments),
    )
        .into_response())
}

/// `GET /storage`. An account limited to some cameras gets the totals of
/// the disks, and the detail of its cameras only.
async fn storage(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<auth::Principal>>,
) -> Result<Json<StorageDto>, ApiError> {
    Ok(Json(storage_for(&state, principal.as_deref()).await?))
}

/// Storage use: the totals of the disks, and the detail of the cameras
/// `principal` sees.
pub(crate) async fn storage_for(
    state: &Arc<ApiState>,
    principal: Option<&auth::Principal>,
) -> Result<StorageDto, ApiError> {
    let limit = |mut dto: StorageDto| {
        if principal.is_some_and(|p| p.cameras.is_some()) {
            let sees = |camera: &String| principal.is_none_or(|p| p.sees(camera));
            dto.cameras.retain(|c| sees(&c.camera));
            for d in &mut dto.destinations {
                d.used_by.retain(sees);
            }
        }
        dto
    };
    let mut cache = state.storage_cache.lock().await;
    // Without the index, the figures walk every recording (minutes on a
    // big NAS share): kept longer.
    let keep = if state.database.get().is_some() {
        STORAGE_CACHE
    } else {
        STORAGE_CACHE_WALKED
    };
    if let Some((at, dto)) = cache.as_ref()
        && at.elapsed() < keep
    {
        // The default may have changed since: not cached.
        let mut dto = dto.clone();
        dto.default_destination = state.default_destination();
        return Ok(limit(dto));
    }
    // The segment index, summed: no walk through the files (≈ 5 s for
    // 90 000 segments on a NAS share, every minute the top bar asks).
    let totals = match state.database.get() {
        Some(db) => match db.segment_totals().await {
            // Empty until the first reconciliation after the start.
            Ok(t) if !t.is_empty() => Some(t),
            Ok(_) => None,
            Err(e) => {
                tracing::warn!(error = %e, "storage: segment index unreadable, walking the files");
                None
            }
        },
        None => None,
    };
    let s = state.clone();
    let dto = tokio::task::spawn_blocking(move || storage::compute(&s, totals.as_deref()))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    *cache = Some((Instant::now(), dto.clone()));
    Ok(limit(dto))
}

/// `GET /storage/destinations`; a viewer gets no account of a remote
/// destination (S3 access key, SFTP user).
async fn list_destinations(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
) -> Result<Json<Vec<DestinationDto>>, ApiError> {
    let Json(mut list) = destinations_list(State(state)).await?;
    if crate::auth::is_viewer(principal.as_ref()) {
        for remote in list.iter_mut().filter_map(|d| d.remote.as_mut()) {
            if let Some(fields) = remote.as_object_mut() {
                fields.remove("access_key_id");
                fields.remove("username");
            }
        }
    }
    Ok(Json(list))
}

async fn destinations_list(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<Vec<DestinationDto>>, ApiError> {
    // Availability checks touch the filesystems (possibly network ones).
    let s = state.clone();
    let list = tokio::task::spawn_blocking(move || storage::destinations(&s))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(list))
}

async fn after_storage_change(
    state: &Arc<ApiState>,
) -> Result<Json<Vec<DestinationDto>>, ApiError> {
    *state.storage_cache.lock().await = None;
    destinations_list(State(state.clone())).await
}

async fn create_destination(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<DestinationInput>,
) -> Result<(StatusCode, Json<Vec<DestinationDto>>), ApiError> {
    control(&state)?.create_destination(input).await?;
    Ok((StatusCode::CREATED, after_storage_change(&state).await?))
}

async fn update_destination(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(input): Json<DestinationInput>,
) -> Result<Json<Vec<DestinationDto>>, ApiError> {
    control(&state)?.update_destination(id, input).await?;
    after_storage_change(&state).await
}

async fn delete_destination(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Json<Vec<DestinationDto>>, ApiError> {
    control(&state)?.delete_destination(id).await?;
    after_storage_change(&state).await
}

/// Serves a segment file, with Range support for seeking in `<video>`.
async fn recording_file(
    State(state): State<Arc<ApiState>>,
    Path((dest, camera, day, file)): Path<(String, String, String, String)>,
    req: Request,
) -> Result<Response, ApiError> {
    // Every component is validated, so the path cannot leave the recordings tree.
    if CameraId::new(dest.as_str()).is_err()
        || CameraId::new(camera.as_str()).is_err()
        || !valid_day(&day)
        || parse_segment_name(&file).is_none()
    {
        return Err(ApiError::bad_request("invalid recording path"));
    }
    if state.camera(&camera).is_none() {
        return Err(ApiError::not_found(format!("no camera {camera:?}")));
    }
    let root = state
        .destinations()
        .into_iter()
        .find(|d| d.id == dest)
        .map(|d| d.root)
        .ok_or_else(|| ApiError::not_found(format!("no storage destination {dest:?}")))?;
    let mut path = root.join(&camera).join(&day).join(&file);
    if !path.is_file() {
        return Err(ApiError::not_found("no such recording"));
    }
    // `?transcode=h264`: an H.264 copy, for browsers without H.265.
    let transcode = req
        .uri()
        .query()
        .is_some_and(|q| q.split('&').any(|p| p == "transcode=h264"));
    // `?thumbnail=1`: its first picture (page Vidéos); with `&at=<seconds>`,
    // the picture at that second (timeline preview, page Lecture).
    let thumbnail = req
        .uri()
        .query()
        .is_some_and(|q| q.split('&').any(|p| p == "thumbnail=1"));
    let at = picture_second(req.uri().query())?;
    let key = format!("{dest}_{camera}_{}", file.trim_end_matches(".mp4"));
    if thumbnail {
        path = state.playback.thumbnail(&state, &path, &key, at).await?;
    } else if transcode {
        path = state.playback.get(&state, &path, &key).await?;
    }
    // Serving a file never fails (`Infallible`): a missing file is a 404.
    let Ok(response) = ServeFile::new(path).oneshot(req).await;
    let mut response = response.into_response();
    if thumbnail && response.status().is_success() {
        // A recording never changes once written: its picture neither, so
        // the browser keeps it a day instead of asking again.
        response.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, max-age=86400"),
        );
    }
    Ok(response)
}

/// The `at=<seconds>` of a recording picture: 0 when absent, at most a day.
fn picture_second(query: Option<&str>) -> Result<u32, ApiError> {
    let Some(value) = query
        .into_iter()
        .flat_map(|q| q.split('&'))
        .find_map(|p| p.strip_prefix("at="))
    else {
        return Ok(0);
    };
    value
        .parse::<u32>()
        .ok()
        .filter(|s| *s <= 86_400)
        .ok_or_else(|| ApiError::bad_request("at: whole seconds, at most 86400"))
}

async fn api_not_found(req: Request) -> ApiError {
    ApiError::not_found(format!("no API route {}", req.uri().path()))
}

async fn frontend_missing() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "RustNVR is running, but the web interface has not been built.\n\
         Build it with: cd web && npm ci && npm run build\n\
         The API is available under /api/v1/.\n",
    )
        .into_response()
}

/// Caching of the interface: built files (`/assets/`, names containing a
/// hash) never change; everything else (`index.html`) is revalidated, so a
/// rebuilt interface is used at once instead of pointing to deleted files.
async fn interface_cache(req: Request, next: middleware::Next) -> Response {
    let assets = req.uri().path().starts_with("/assets/");
    let mut res = next.run(req).await;
    let html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"text/html"));
    if assets && html {
        // A missing built file: a 404, not the interface page (which the
        // browser would fail to run as a script, and cache).
        return (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-cache")]).into_response();
    }
    if assets && res.status().is_success() {
        res.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    } else {
        // A route that chose its own caching (pictures of recordings…)
        // keeps it.
        res.headers_mut()
            .entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static("no-cache"));
    }
    res
}

/// What the interface may load: only this server (a script injected some
/// day could neither load code nor send data elsewhere). Video uses `blob:`
/// URLs (media sources, the HLS worker); React sets style attributes.
macro_rules! content_security_policy {
    ($frame_ancestors:literal) => {
        concat!(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; ",
            "img-src 'self' data: blob:; media-src 'self' blob:; worker-src 'self' blob:; ",
            "connect-src 'self'; font-src 'self' data:; object-src 'none'; base-uri 'none'; ",
            "form-action 'self'; frame-ancestors ",
            $frame_ancestors
        )
    };
}
const CONTENT_SECURITY_POLICY: &str = content_security_policy!("'none'");
/// The same for what may be shown in a frame of its own origin: the interface
/// page (windows of the desktop mode), and everything under Home Assistant
/// ingress.
pub(crate) const CONTENT_SECURITY_POLICY_SAME_ORIGIN: &str = content_security_policy!("'self'");

/// Builds the application: `/api/v1/*`, then the static interface with a
/// fallback to `index.html` for client-side routes. Everything requires
/// authentication when it is configured.
pub fn router(state: Arc<ApiState>, static_dir: &FsPath) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/capabilities", get(capabilities))
        .route("/languages", get(crate::languages::list))
        .route("/languages/{code}", get(crate::languages::file))
        .route("/system", get(system))
        .route("/system/power", get(crate::power::power))
        .route("/system/restart", post(crate::power::restart))
        .route("/system/stop", post(crate::power::stop))
        .route("/usage", get(crate::usage::usage))
        .route("/cameras", get(cameras).post(create_camera))
        .route("/cameras/probe", post(probe_url))
        .route("/cameras/preview/{token}", get(crate::preview::preview))
        .route("/cameras/usb/preview", post(crate::preview::usb_token))
        .route("/discovery/scan", post(crate::discovery::scan_network))
        .route("/discovery/streams", post(crate::discovery::streams))
        .route(
            "/cameras/{id}",
            get(camera).put(update_camera).delete(delete_camera),
        )
        .route("/cameras/{id}/probe", post(probe_camera))
        .route("/cameras/{id}/recordings", get(camera_recordings))
        .route("/cameras/{id}/export", post(crate::export::prepare))
        .route("/exports/{file}", get(crate::export::download))
        .route("/clips/{file}", get(crate::event_clips::clip))
        .route("/cameras/{id}/playlist.m3u8", get(camera_playlist))
        .route("/cameras/{id}/live", get(live::handler))
        .route("/cameras/{id}/live/webrtc", post(live::webrtc))
        .route("/cameras/{id}/talk", get(crate::talk::check))
        .route("/cameras/{id}/talk/ws", get(crate::talk::socket))
        .route(
            "/cameras/{id}/sounds/{sound}/play",
            post(crate::sounds::play),
        )
        .route("/cameras/{id}/sounds/stop", post(crate::sounds::stop))
        .route(
            "/sounds",
            get(crate::sounds::list).post(crate::sounds::upload).layer(
                axum::extract::DefaultBodyLimit::max(crate::sounds::MAX_UPLOAD_BYTES + 65_536),
            ),
        )
        .route(
            "/sounds/{id}",
            axum::routing::put(crate::sounds::rename).delete(crate::sounds::remove),
        )
        .route("/sounds/{id}/audio", get(crate::sounds::audio))
        .route("/cameras/{id}/say", post(crate::speech::say))
        .route("/speech", get(crate::speech::status))
        .route("/speech/install", post(crate::speech::install))
        .route("/storage", get(storage))
        .route(
            "/recordings/{dest}/{camera}/{day}/{file}",
            get(recording_file).delete(crate::deletion::delete_recording),
        )
        .route(
            "/storage/destinations",
            get(list_destinations).post(create_destination),
        )
        .route(
            "/storage/destinations/{id}",
            axum::routing::put(update_destination).delete(delete_destination),
        )
        .route("/events", get(detection::events))
        .route("/events/stats", get(crate::stats::stats))
        .route(
            "/events/delete",
            axum::routing::post(crate::deletion::delete_events),
        )
        .route(
            "/events/delete/preview",
            axum::routing::post(crate::deletion::preview_events_deletion),
        )
        .route("/crossings", get(crate::stats::crossings))
        .route(
            "/events/{id}",
            get(detection::event).delete(crate::deletion::delete_event),
        )
        .route("/events/{id}/thumbnail", get(detection::thumbnail))
        .route("/events/{id}/describe", post(detection::describe_event))
        .route("/events/{id}/person", post(detection::set_event_person))
        .route("/cameras/{id}/snapshot", get(detection::snapshot))
        .route("/cameras/{id}/events", post(detection::create_manual_event))
        .route(
            "/cameras/{id}/motion",
            get(detection::motion).put(detection::set_motion),
        )
        .route(
            "/cameras/{id}/audio",
            axum::routing::put(detection::set_audio),
        )
        .route(
            "/cameras/{id}/pause",
            axum::routing::put(detection::set_camera_paused),
        )
        .route(
            "/detection/pause",
            axum::routing::put(detection::set_detection_paused),
        )
        .route(
            "/camera-order",
            get(detection::camera_order).put(detection::set_camera_order),
        )
        .route("/wall", get(detection::wall).put(detection::set_wall))
        .route(
            "/journeys/settings",
            get(crate::journeys::settings).put(crate::journeys::set_settings),
        )
        .route("/journeys/{id}", get(crate::journeys::journey))
        .route(
            "/journeys/{id}/export",
            post(crate::export::prepare_journey),
        )
        .route(
            "/cameras/{id}/presence/reset",
            post(crate::stats::reset_presence),
        )
        .route("/devices/video", get(crate::devices::list))
        .route("/cameras/{id}/ptz", get(crate::ptz::presets))
        .route("/cameras/{id}/ptz/move", post(crate::ptz::move_camera))
        .route("/cameras/{id}/ptz/stop", post(crate::ptz::stop))
        .route("/cameras/{id}/reboot", post(crate::ptz::reboot))
        .route("/cameras/{id}/device", get(crate::ptz::device))
        .route(
            "/cameras/{id}/onvif/detections",
            get(crate::onvif::detections),
        )
        .route("/cameras/{id}/photo", get(crate::ptz::photo))
        .route("/cameras/{id}/ptz/presets", post(crate::ptz::create_preset))
        .route(
            "/cameras/{id}/ptz/presets/{token}",
            axum::routing::delete(crate::ptz::delete_preset),
        )
        .route(
            "/cameras/{id}/ptz/presets/{token}/goto",
            post(crate::ptz::goto_preset),
        )
        .route("/mqtt", get(detection::mqtt).put(detection::set_mqtt))
        .route("/ai", get(detection::ai).put(detection::set_ai))
        .route("/ai/test", post(detection::ai_test))
        .route("/ai/probe", post(detection::ai_probe))
        .route("/ai/vision/models", post(detection::vision_models))
        .route("/ai/models/{id}", post(detection::ai_download_model))
        .route("/ai/captures", get(crate::replay::days))
        .route("/ai/captures/delete", post(crate::replay::delete_selection))
        .route(
            "/ai/captures/delete/preview",
            post(crate::replay::preview_delete_selection),
        )
        .route(
            "/ai/captures/{camera}/{day}",
            get(crate::replay::pictures).delete(crate::replay::delete),
        )
        .route(
            "/ai/captures/{camera}/{day}/{file}",
            get(crate::replay::picture).delete(crate::replay::delete_picture),
        )
        .route("/ai/replay", post(crate::replay::replay))
        .route("/ai/faces/scan", post(crate::replay::scan_faces))
        .route(
            "/ai/faces/people",
            get(crate::replay::people).post(crate::replay::enroll),
        )
        .route(
            "/ai/faces/people/{id}",
            get(crate::replay::person_faces)
                .put(crate::replay::rename_person)
                .delete(crate::replay::delete_person),
        )
        .route(
            "/ai/faces/faces/{id}",
            axum::routing::delete(crate::replay::delete_face),
        )
        .route("/ai/faces/thumb/{id}", get(crate::replay::face_thumbnail))
        .route(
            "/updates",
            get(detection::updates).put(detection::set_updates),
        )
        .route("/updates/check", post(detection::check_updates))
        .route("/updates/install", post(detection::install_update))
        .route(
            "/cameras/{id}/timelapses",
            get(crate::timelapse::timelapses),
        )
        .route(
            "/cameras/{id}/timelapses/{day}",
            get(crate::timelapse::timelapse)
                .post(crate::timelapse::make_timelapse)
                .delete(crate::timelapse::delete_timelapse),
        )
        .route(
            "/cameras/{id}/timelapse-rules/{rule}",
            get(crate::timelapse::rule_videos),
        )
        .route(
            "/cameras/{id}/timelapse-rules/{rule}/{name}",
            get(crate::timelapse::rule_video)
                .post(crate::timelapse::make_rule_video)
                .delete(crate::timelapse::delete_rule_video),
        )
        .route(
            "/cameras/{id}/timelapse-once/{name}",
            post(crate::timelapse::make_once_video),
        )
        .route(
            "/webhooks",
            get(detection::webhooks).put(detection::set_webhooks),
        )
        .route("/webhooks/test", post(detection::test_webhook))
        .route("/backup", post(crate::backup::create))
        .route(
            "/backup/inspect",
            post(crate::backup::inspect).layer(axum::extract::DefaultBodyLimit::max(
                crate::backup::MAX_BACKUP_BODY,
            )),
        )
        .route(
            "/backup/restore",
            post(crate::backup::restore).layer(axum::extract::DefaultBodyLimit::max(
                crate::backup::MAX_BACKUP_BODY,
            )),
        )
        .route(
            "/backup/auto",
            get(crate::backup::auto).put(crate::backup::set_auto),
        )
        .route("/backup/auto/run", post(crate::backup::run_auto))
        .route("/backups", get(crate::backup::jobs))
        .route("/backups/activity", get(crate::backup::activity))
        .route(
            "/backups/settings",
            axum::routing::put(crate::backup::set_settings),
        )
        .route("/backups/jobs", post(crate::backup::create_job))
        .route(
            "/backups/jobs/{id}",
            axum::routing::put(crate::backup::update_job).delete(crate::backup::delete_job),
        )
        .route("/backups/jobs/{id}/run", post(crate::backup::run_job))
        .route(
            "/backups/jobs/{id}/confirm-deletes",
            post(crate::backup::confirm_deletes),
        )
        .route("/backups/jobs/{id}/test", post(crate::backup::test_job))
        .route("/backups/recovery", post(crate::backup::recovery))
        .route(
            "/backups/jobs/{id}/verify",
            post(crate::restore::verify_job),
        )
        .route("/restore/open", post(crate::restore::open))
        .route(
            "/restore/config/inspect",
            post(crate::restore::config_inspect),
        )
        .route("/restore/config/apply", post(crate::restore::config_apply))
        .route("/restore/run", post(crate::restore::run))
        .route("/restore/status", get(crate::restore::status))
        .route("/restore/cancel", post(crate::restore::cancel))
        .route("/restore/close", post(crate::restore::close))
        .route("/rclone", get(crate::rclone::view))
        .route("/rclone/providers", get(crate::rclone::providers))
        .route("/rclone/install", post(crate::rclone::install))
        .route("/rclone/remotes", post(crate::rclone::create))
        .route(
            "/rclone/remotes/{name}",
            axum::routing::delete(crate::rclone::delete),
        )
        .route("/rclone/remotes/{name}/answer", post(crate::rclone::answer))
        .route("/rclone/remotes/{name}/test", post(crate::rclone::test))
        .route("/rclone/remotes/{name}/edit", post(crate::rclone::edit))
        .route(
            "/rclone/remotes/{name}/authorize",
            post(crate::rclone::authorize).delete(crate::rclone::authorize_cancel),
        )
        .route(
            "/rclone/remotes/{name}/authorize/finish",
            post(crate::rclone::authorize_finish),
        )
        .route("/vault", get(crate::vault::view).put(crate::vault::set))
        .route("/vault/origins", post(crate::vault::create_origin))
        .route(
            "/vault/origins/{id}",
            axum::routing::put(crate::vault::update_origin).delete(crate::vault::delete_origin),
        )
        .route("/vault/origins/{id}/code", post(crate::vault::origin_code))
        .route("/vault/{origin}/list", get(crate::vault::list))
        .route("/vault/{origin}/free", get(crate::vault::free))
        .route(
            "/vault/{origin}/file/{*path}",
            get(crate::vault::get_file)
                .put(crate::vault::put_file)
                .delete(crate::vault::delete_file),
        )
        .route(
            "/protected",
            get(crate::protect::list).post(crate::protect::protect),
        )
        .route(
            "/protected/{id}",
            axum::routing::delete(crate::protect::unprotect),
        )
        .route(
            "/bookmarks",
            get(crate::bookmarks::list).post(crate::bookmarks::add),
        )
        .route(
            "/bookmarks/{id}",
            axum::routing::delete(crate::bookmarks::remove),
        )
        .route("/logs", get(detection::logs))
        .route(
            "/settings",
            get(detection::settings).put(detection::set_settings),
        )
        .route(
            "/settings/language",
            axum::routing::put(crate::languages::set_server),
        )
        .route("/auth/status", get(auth::status))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/setup", post(auth::setup))
        .route("/auth/password", axum::routing::put(auth::change_password))
        .route("/auth/totp", get(crate::account::totp_status))
        .route("/auth/totp/setup", post(crate::account::totp_setup))
        .route("/auth/totp/enable", post(crate::account::totp_enable))
        .route("/auth/totp/disable", post(crate::account::totp_disable))
        .route(
            "/auth/tokens",
            get(crate::account::tokens).post(crate::account::create_token),
        )
        .route(
            "/auth/tokens/{id}",
            axum::routing::delete(crate::account::delete_token),
        )
        .route(
            "/users/{name}/totp",
            axum::routing::delete(crate::account::remove_user_totp),
        )
        .route("/users", get(auth::users).post(auth::create_user))
        .route(
            "/users/{name}",
            axum::routing::put(auth::update_user).delete(auth::delete_user),
        )
        .route("/audit", get(auth::audit))
        .route("/mcp", axum::routing::any(crate::mcp::endpoint))
        .route(
            "/mcp/settings",
            get(crate::mcp::settings).put(crate::mcp::set_settings),
        )
        .route("/whats-new", get(crate::whats_new::get))
        .route("/whats-new/seen", post(crate::whats_new::seen))
        .route("/ws", get(ws::handler))
        .fallback(api_not_found);

    let index = static_dir.join("index.html");
    let app = Router::new().nest("/api/v1", api);
    let app = if index.is_file() {
        // The page itself always goes through `index_page`, which writes its
        // addresses (with the Home Assistant ingress prefix, if any).
        let page =
            move |headers: HeaderMap| async move { ingress::index_page(&index, &headers).await };
        app.route("/", get(page.clone()))
            .route("/index.html", get(page.clone()))
            .fallback_service(
                ServeDir::new(static_dir)
                    .append_index_html_on_directories(false)
                    .fallback(page.into_service()),
            )
            .layer(middleware::from_fn(interface_cache))
    } else {
        app.fallback(frontend_missing)
    };
    app.layer(middleware::from_fn_with_state(
        state.clone(),
        auth::require_auth,
    ))
    .layer(middleware::from_fn(ingress::framing))
    .layer(SetResponseHeaderLayer::if_not_present(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    ))
    .layer(SetResponseHeaderLayer::if_not_present(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("DENY"),
    ))
    .layer(SetResponseHeaderLayer::if_not_present(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    ))
    .layer(SetResponseHeaderLayer::if_not_present(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    ))
    .with_state(state)
}
