//! Events, snapshots, motion detection settings and MQTT settings.

use crate::control::{
    AiModelView, AiProbeInput, AiProbeResult, AiTestResult, AiView, MqttInput, MqttView,
    VisionModelsInput, VisionModelsView,
};
use crate::dto::EventDto;
use crate::routes::{ApiError, control};
use crate::state::{ApiState, unix_ms};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use rustnvr_core::config::AiConfig;
use rustnvr_core::{CameraId, MotionSettings};
use rustnvr_storage::{Database, EventFilter, MAX_EVENTS_PER_QUERY};
use serde::Deserialize;
use std::sync::Arc;
use std::time::SystemTime;

/// Default period of `GET /events` without `from`.
const DEFAULT_PERIOD_MS: i64 = 24 * 3600 * 1000;
/// Widest period of one query.
const MAX_PERIOD_MS: i64 = 31 * 24 * 3600 * 1000;
/// Width of snapshots served by the API.
const SNAPSHOT_MAX_WIDTH: u32 = 1920;

fn database(state: &ApiState) -> Result<&Database, ApiError> {
    state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("events are not available on this server"))
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    tracing::warn!(error = %e, "database error");
    ApiError::new(
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        e.to_string(),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EventsQuery {
    pub(crate) camera: Option<String>,
    pub(crate) from: Option<i64>,
    pub(crate) to: Option<i64>,
    pub(crate) limit: Option<u32>,
    /// Comma-separated object labels: events where one was recognized.
    pub(crate) objects: Option<String>,
    /// Comma-separated zone names: events in one of them.
    pub(crate) zones: Option<String>,
    /// Part of a plate read (`AB-123`, `ab123`: separators and case do not
    /// matter).
    pub(crate) plate: Option<String>,
    /// Only events labelled with this recognized person (exact name).
    pub(crate) person: Option<String>,
}

/// The plate searched: letters and digits in capitals, separators
/// dropped; `None` when absent or empty.
fn plate_param(value: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(value) = value else { return Ok(None) };
    let plate: String = value
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if plate.len() > 16 || !plate.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(ApiError::bad_request(
            "plate: letters and digits only, at most 16",
        ));
    }
    Ok((!plate.is_empty()).then_some(plate))
}

/// `a,b,c` as a list (empty items dropped); `None` when absent or empty.
fn list_param(value: Option<&str>) -> Result<Option<Vec<String>>, ApiError> {
    let Some(value) = value else { return Ok(None) };
    let items: Vec<String> = value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if items.len() > 64 || items.iter().any(|s| s.len() > 64) {
        return Err(ApiError::bad_request("too many or too long filter values"));
    }
    Ok((!items.is_empty()).then_some(items))
}

/// `GET /events?camera=&from=&to=&limit=&objects=&zones=&plate=`: events
/// overlapping the period, newest first.
pub(crate) async fn events(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Query(q): Query<EventsQuery>,
) -> Result<Json<Vec<EventDto>>, ApiError> {
    Ok(Json(
        find_events(&state, crate::auth::scope(principal.as_ref()), q).await?,
    ))
}

/// The events of `q` on the cameras of `scope` (`None`: all of them), newest
/// first (`GET /events` and the MCP server).
pub(crate) async fn find_events(
    state: &ApiState,
    scope: Option<Vec<String>>,
    q: EventsQuery,
) -> Result<Vec<EventDto>, ApiError> {
    let db = database(state)?;
    let to = q.to.unwrap_or_else(|| unix_ms(SystemTime::now()));
    let from = q.from.unwrap_or(to - DEFAULT_PERIOD_MS);
    if to <= from || to - from > MAX_PERIOD_MS {
        return Err(ApiError::bad_request(
            "`to` must be after `from`, at most 31 days later",
        ));
    }
    let camera = q
        .camera
        .filter(|c| !c.is_empty())
        .map(|c| CameraId::new(c).map_err(|e| ApiError::bad_request(e.to_string())))
        .transpose()?;
    let list = db
        .events(&EventFilter {
            camera,
            cameras: scope,
            from_ms: from,
            to_ms: to,
            limit: q.limit.unwrap_or(200).min(MAX_EVENTS_PER_QUERY),
            objects: list_param(q.objects.as_deref())?,
            zones: list_param(q.zones.as_deref())?,
            plate: plate_param(q.plate.as_deref())?,
            person: q.person.filter(|p| !p.is_empty() && p.len() <= 128),
        })
        .await
        .map_err(internal)?;
    Ok(list.iter().map(EventDto::from).collect())
}

pub(crate) fn event_id(id: &str) -> Result<i64, ApiError> {
    id.parse()
        .map_err(|_| ApiError::bad_request("invalid event identifier"))
}

/// `GET /events/{id}`.
pub(crate) async fn event(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Path(id): Path<String>,
) -> Result<Json<EventDto>, ApiError> {
    Ok(Json(
        find_event(&state, principal.as_deref(), event_id(&id)?).await?,
    ))
}

/// `POST /events/{id}/describe`: the vision model describes the event now
/// (administrators: a paid service bills each picture); the event after.
pub(crate) async fn describe_event(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Path(id): Path<String>,
) -> Result<Json<EventDto>, ApiError> {
    let id = event_id(&id)?;
    find_event(&state, principal.as_deref(), id).await?;
    control(&state)?.describe_event(id).await?;
    Ok(Json(find_event(&state, principal.as_deref(), id).await?))
}

/// Body of `POST /events/{id}/person`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CorrectPerson {
    /// New recognized person's name, or `null` to clear the label.
    pub(crate) person: Option<String>,
    /// Also enrol the face on the event picture under `person` (ignored when
    /// clearing).
    #[serde(default)]
    pub(crate) enroll: bool,
}

/// `POST /events/{id}/person` (administrators): corrects or clears the
/// recognized person of an event. Returns the event after.
pub(crate) async fn set_event_person(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Path(id): Path<String>,
    Json(body): Json<CorrectPerson>,
) -> Result<Json<EventDto>, ApiError> {
    // Correcting a recognized person touches biometric data: administrators.
    if principal.as_ref().is_some_and(|p| !p.admin()) {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "forbidden",
            "la correction des visages est réservée aux administrateurs",
        ));
    }
    let id = event_id(&id)?;
    // The event must exist and be visible to the caller.
    find_event(&state, principal.as_deref(), id).await?;
    let person = body
        .person
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty());
    if person.as_ref().is_some_and(|p| p.len() > 128) {
        return Err(ApiError::bad_request("person name too long"));
    }
    control(&state)?
        .set_event_person(id, person, body.enroll)
        .await?;
    Ok(Json(find_event(&state, principal.as_deref(), id).await?))
}

/// Event `id`, if `principal` (`None`: open access) sees its camera.
pub(crate) async fn find_event(
    state: &ApiState,
    principal: Option<&crate::auth::Principal>,
    id: i64,
) -> Result<EventDto, ApiError> {
    let e = database(state)?
        .event(id)
        .await
        .map_err(internal)?
        // An event of a camera this account does not see does not exist for it.
        .filter(|e| principal.is_none_or(|p| p.sees(e.camera.as_str())))
        .ok_or_else(|| ApiError::not_found(format!("no event {id}")))?;
    Ok(EventDto::from(&e))
}

fn jpeg(body: Vec<u8>, cache: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, cache),
        ],
        body,
    )
        .into_response()
}

/// `GET /events/{id}/thumbnail`: JPEG taken when the event started.
pub(crate) async fn thumbnail(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let body = thumbnail_jpeg(&state, principal.as_deref(), event_id(&id)?).await?;
    // Thumbnails never change once written.
    Ok(jpeg(body, "private, max-age=86400, immutable"))
}

/// The JPEG thumbnail of event `id`, if `principal` sees its camera.
pub(crate) async fn thumbnail_jpeg(
    state: &ApiState,
    principal: Option<&crate::auth::Principal>,
    id: i64,
) -> Result<Vec<u8>, ApiError> {
    let db = database(state)?;
    if principal.is_some_and(|p| p.cameras.is_some()) {
        db.event(id)
            .await
            .map_err(internal)?
            .filter(|e| principal.is_none_or(|p| p.sees(e.camera.as_str())))
            .ok_or_else(|| ApiError::not_found(format!("no thumbnail for event {id}")))?;
    }
    let path = db
        .thumbnail_path(id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::not_found(format!("no thumbnail for event {id}")))?;
    tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError::not_found(format!("no thumbnail for event {id}")))
}

/// Other parameters are ignored: browsers add one to bypass their cache.
#[derive(Deserialize)]
pub(crate) struct SnapshotQuery {
    stream: Option<String>,
}

/// `GET /cameras/{id}/snapshot?stream=main|sub`: current picture as a JPEG.
pub(crate) async fn snapshot(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Query(q): Query<SnapshotQuery>,
) -> Result<Response, ApiError> {
    let picture = snapshot_jpeg(&state, &id, q.stream.as_deref(), SNAPSHOT_MAX_WIDTH).await?;
    Ok(jpeg(picture, "no-store"))
}

/// The current picture of camera `id` (stream `main` or `sub`), at most
/// `max_width` wide. The caller checks the account sees the camera.
pub(crate) async fn snapshot_jpeg(
    state: &ApiState,
    id: &str,
    stream: Option<&str>,
    max_width: u32,
) -> Result<Vec<u8>, ApiError> {
    if !state.ffmpeg_ok() {
        return Err(ApiError::unavailable(
            "snapshots need FFmpeg, which could not be started (see live.ffmpeg)",
        ));
    }
    let c = state
        .camera(id)
        .ok_or_else(|| ApiError::not_found(format!("no camera {id:?}")))?;
    let tap = match stream {
        Some("sub") => c.live_sub.or(c.live),
        Some("main") | None => c.live.or(c.live_sub),
        Some(other) => return Err(ApiError::bad_request(format!("unknown stream {other:?}"))),
    }
    .ok_or_else(|| ApiError::not_found(format!("camera {id:?} is not connected")))?;
    let picture = rustnvr_motion::snapshot_jpeg(
        &state.live_settings().ffmpeg,
        &tap,
        max_width,
        &c.privacy_masks,
    )
    .await
    .map_err(ApiError::unavailable)?;
    Ok(picture.to_vec())
}

/// `GET /cameras/{id}/motion`.
pub(crate) async fn motion(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Json<MotionSettings>, ApiError> {
    Ok(Json(control(&state)?.motion(id).await?))
}

/// `PUT /cameras/{id}/motion`: stores the settings and restarts detection.
pub(crate) async fn set_motion(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(settings): Json<MotionSettings>,
) -> Result<Json<MotionSettings>, ApiError> {
    Ok(Json(apply_motion(&state, id, settings).await?))
}

/// Checks, stores and applies the motion detection settings of camera `id`;
/// the settings in effect after.
pub(crate) async fn apply_motion(
    state: &ApiState,
    id: String,
    settings: MotionSettings,
) -> Result<MotionSettings, ApiError> {
    let problems = settings.problems();
    if !problems.is_empty() {
        return Err(ApiError::bad_request(problems.join("; ")));
    }
    if settings.motion_analysed() && !state.ffmpeg_ok() {
        return Err(ApiError::unavailable(
            "la détection de mouvement nécessite FFmpeg, qui n'a pas pu être lancé (voir live.ffmpeg)",
        ));
    }
    let control = control(state)?;
    control.set_motion(id.clone(), settings).await?;
    Ok(control.motion(id).await?)
}

/// Body of `PUT /cameras/{id}/audio`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AudioInput {
    enabled: bool,
}

/// `PUT /cameras/{id}/audio`: records the sound of the camera, or not.
pub(crate) async fn set_audio(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(input): Json<AudioInput>,
) -> Result<Json<crate::dto::CameraDto>, ApiError> {
    control(&state)?
        .set_audio(id.clone(), input.enabled)
        .await?;
    let camera = state
        .camera(&id)
        .ok_or_else(|| ApiError::not_found(format!("no camera {id:?}")))?;
    Ok(Json(state.camera_dto(&camera)))
}

/// Body of `PUT /cameras/{id}/pause`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CameraPauseInput {
    paused: bool,
}

/// `PUT /cameras/{id}/pause`: pauses a camera until RustNVR restarts, or
/// resumes it.
pub(crate) async fn set_camera_paused(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(input): Json<CameraPauseInput>,
) -> Result<Json<crate::dto::CameraDto>, ApiError> {
    control(&state)?
        .set_camera_paused(id.clone(), input.paused)
        .await?;
    let camera = state
        .camera(&id)
        .ok_or_else(|| ApiError::not_found(format!("no camera {id:?}")))?;
    Ok(Json(state.camera_dto(&camera)))
}

/// Body of `POST /cameras/{id}/events`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManualEventInput {
    /// Length of the event (1 to 3600 seconds; 30 by default).
    #[serde(default = "default_manual_seconds")]
    seconds: u32,
}

fn default_manual_seconds() -> u32 {
    30
}

/// `POST /cameras/{id}/events` (administrators): starts a manual event, as
/// the MQTT command `<prefix>/<camera>/event/create` does.
pub(crate) async fn create_manual_event(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(input): Json<ManualEventInput>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    let event = start_manual_event(&state, id, input.seconds).await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(serde_json::json!({ "id": event.to_string() })),
    ))
}

/// Starts an event of `seconds` on camera `id` (the caller checks the
/// account sees it); its identifier.
pub(crate) async fn start_manual_event(
    state: &ApiState,
    id: String,
    seconds: u32,
) -> Result<i64, ApiError> {
    if state.camera(&id).is_none() {
        return Err(ApiError::not_found(format!("no camera {id:?}")));
    }
    Ok(control(state)?.manual_event(id, seconds).await?)
}

/// Body of `PUT /detection/pause`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PauseInput {
    paused: bool,
}

/// `PUT /detection/pause`: pauses motion detection on every camera, or
/// resumes it.
pub(crate) async fn set_detection_paused(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<PauseInput>,
) -> Result<Json<serde_json::Value>, ApiError> {
    control(&state)?.set_detection_paused(input.paused).await?;
    Ok(Json(serde_json::json!({ "paused": input.paused })))
}

/// `GET /mqtt`.
pub(crate) async fn mqtt(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
) -> Result<Json<MqttView>, ApiError> {
    let mut view = control(&state)?.mqtt().await;
    // A viewer sees the settings, not the broker's account.
    if crate::auth::is_viewer(principal.as_ref()) {
        view.username = None;
    }
    Ok(Json(view))
}

/// `PUT /mqtt`: stores the settings and reconnects.
pub(crate) async fn set_mqtt(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<MqttInput>,
) -> Result<Json<MqttView>, ApiError> {
    let control = control(&state)?;
    control.set_mqtt(input).await?;
    Ok(Json(control.mqtt().await))
}

/// `GET /settings`.
pub(crate) async fn settings(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<crate::control::SettingsView>, ApiError> {
    Ok(Json(control(&state)?.settings().await))
}

/// `PUT /settings`: validates, stores and applies the general settings.
pub(crate) async fn set_settings(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<crate::control::SettingsInput>,
) -> Result<Json<crate::control::SettingsView>, ApiError> {
    let mut problems = input.recording.problems();
    problems.extend(input.motion.problems());
    if !(100..=20_000).contains(&input.live_max_bitrate_kbps) {
        problems.push("live.max_bitrate_kbps must be between 100 and 20000".to_owned());
    }
    if !(50..=99).contains(&input.low_space_percent) {
        problems.push("storage.low_space_percent must be between 50 and 99".to_owned());
    }
    if !problems.is_empty() {
        return Err(ApiError::bad_request(problems.join("; ")));
    }
    let control = control(&state)?;
    control.set_settings(input).await?;
    Ok(Json(control.settings().await))
}

/// `GET /ai`: object recognition settings and state.
pub(crate) async fn ai(State(state): State<Arc<ApiState>>) -> Result<Json<AiView>, ApiError> {
    Ok(Json(control(&state)?.ai().await))
}

/// `PUT /ai`: checks, stores and applies the settings (no restart).
pub(crate) async fn set_ai(
    State(state): State<Arc<ApiState>>,
    Json(settings): Json<AiConfig>,
) -> Result<Json<AiView>, ApiError> {
    Ok(Json(apply_ai(&state, settings).await?))
}

/// Checks, stores and applies object recognition settings; the view after.
pub(crate) async fn apply_ai(state: &ApiState, settings: AiConfig) -> Result<AiView, ApiError> {
    let problems = settings.problems(|n| std::env::var(n).ok());
    if !problems.is_empty() {
        return Err(ApiError::bad_request(problems.join("; ")));
    }
    let control = control(state)?;
    control.set_ai(settings).await?;
    Ok(control.ai().await)
}

/// Query of `POST /ai/test`.
#[derive(Deserialize)]
pub(crate) struct AiTestQuery {
    camera: String,
}

/// `POST /ai/test?camera=…`: analyses a current picture of the camera.
pub(crate) async fn ai_test(
    State(state): State<Arc<ApiState>>,
    Query(q): Query<AiTestQuery>,
) -> Result<Json<AiTestResult>, ApiError> {
    Ok(Json(control(&state)?.ai_test(q.camera).await?))
}

/// `POST /ai/vision/models`: the models a vision service offers
/// (administrators: the address and key are theirs to choose).
pub(crate) async fn vision_models(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<VisionModelsInput>,
) -> Result<Json<VisionModelsView>, ApiError> {
    let models = control(&state)?.vision_models(input).await?;
    Ok(Json(VisionModelsView { models }))
}

/// `POST /ai/probe`: checks a recognition server (not stored) with a test
/// pattern.
pub(crate) async fn ai_probe(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<AiProbeInput>,
) -> Result<Json<AiProbeResult>, ApiError> {
    if !(input.url.starts_with("http://") || input.url.starts_with("https://")) {
        return Err(ApiError::bad_request(
            "adresse http://… ou https://… attendue",
        ));
    }
    Ok(Json(control(&state)?.ai_probe(input).await))
}

/// `POST /ai/models/{id}`: downloads a model of the built-in recognition.
pub(crate) async fn ai_download_model(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Json<AiModelView>, ApiError> {
    Ok(Json(control(&state)?.ai_download_model(id).await?))
}

/// Webhook addresses may carry tokens: administrators only, even to read.
fn admin_only(principal: Option<&axum::Extension<crate::auth::Principal>>) -> Result<(), ApiError> {
    if principal.is_some_and(|p| !p.admin()) {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "forbidden",
            "les webhooks sont réservés aux administrateurs",
        ));
    }
    Ok(())
}

/// What stands for a secret in [`rustnvr_core::config::WebhookConfig::masked`].
const MASK: &str = "•••";

/// The webhooks as this account may read them: an API token, even one that
/// may change them, never gets their addresses or tokens (like the other
/// stored passwords); only the administrator signed in does.
fn readable(
    hooks: Vec<rustnvr_core::config::WebhookConfig>,
    principal: Option<&axum::Extension<crate::auth::Principal>>,
) -> Vec<rustnvr_core::config::WebhookConfig> {
    if principal.is_some_and(|p| p.token) {
        hooks.iter().map(|h| h.masked()).collect()
    } else {
        hooks
    }
}

/// Puts the stored secrets back in the webhooks sent as they were read,
/// masked. Only for the address and the form of calls they were stored
/// with: a secret never follows another address.
fn unmask(
    hooks: &mut [rustnvr_core::config::WebhookConfig],
    stored: &[rustnvr_core::config::WebhookConfig],
) -> Result<(), ApiError> {
    for hook in hooks {
        let url_masked = hook.url.contains(MASK);
        let token_masked = hook.token.as_deref().is_some_and(|t| t.contains(MASK));
        if !url_masked && !token_masked {
            continue;
        }
        let mut matching: Vec<_> = stored
            .iter()
            .filter(|s| {
                let masked = s.masked();
                hook.kind.is_none_or(|k| k == s.kind())
                    && (hook.url == masked.url || hook.url == s.url)
                    && (!token_masked || (s.token.is_some() && hook.token == masked.token))
            })
            .collect();
        // Several on the same server: the name tells them apart.
        if matching.iter().any(|s| s.name == hook.name) {
            matching.retain(|s| s.name == hook.name);
        }
        let found = matching.first().filter(|first| {
            matching
                .iter()
                .all(|s| s.url == first.url && s.token == first.token)
        });
        let Some(found) = found else {
            return Err(ApiError::bad_request(format!(
                "webhook {:?} : adresse ou jeton masqué ({MASK}) sans webhook enregistré correspondant ; donnez-les en entier",
                hook.name
            )));
        };
        hook.kind = Some(found.kind());
        hook.url.clone_from(&found.url);
        if token_masked {
            hook.token.clone_from(&found.token);
        }
    }
    Ok(())
}

/// `GET /webhooks`: webhooks in effect (administrators only; secrets masked
/// for an API token).
pub(crate) async fn webhooks(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
) -> Result<Json<Vec<rustnvr_core::config::WebhookConfig>>, ApiError> {
    admin_only(principal.as_ref())?;
    let hooks = control(&state)?.webhooks().await;
    Ok(Json(readable(hooks, principal.as_ref())))
}

/// `PUT /webhooks`: replaces every webhook.
pub(crate) async fn set_webhooks(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Json(mut hooks): Json<Vec<rustnvr_core::config::WebhookConfig>>,
) -> Result<Json<Vec<rustnvr_core::config::WebhookConfig>>, ApiError> {
    let control = control(&state)?;
    unmask(&mut hooks, &control.webhooks().await)?;
    let problems: Vec<String> = hooks.iter().flat_map(|h| h.problems()).collect();
    if !problems.is_empty() {
        return Err(ApiError::bad_request(problems.join("; ")));
    }
    if hooks.len() > 20 {
        return Err(ApiError::bad_request("20 webhooks au plus"));
    }
    control.set_webhooks(hooks).await?;
    Ok(Json(readable(control.webhooks().await, principal.as_ref())))
}

/// `POST /webhooks/test`: calls one webhook with a sample event.
pub(crate) async fn test_webhook(
    State(state): State<Arc<ApiState>>,
    Json(mut hook): Json<rustnvr_core::config::WebhookConfig>,
) -> Result<Json<crate::control::WebhookTestResult>, ApiError> {
    let control = control(&state)?;
    unmask(std::slice::from_mut(&mut hook), &control.webhooks().await)?;
    let problems = hook.problems();
    if !problems.is_empty() {
        return Err(ApiError::bad_request(problems.join("; ")));
    }
    Ok(Json(control.test_webhook(hook).await))
}

/// `GET /updates`: last check for new versions.
pub(crate) async fn updates(State(state): State<Arc<ApiState>>) -> Json<crate::dto::UpdateStatus> {
    Json(with_install(state.update_status()).await)
}

/// The status with what concerns an update asked from the interface.
async fn with_install(mut status: crate::dto::UpdateStatus) -> crate::dto::UpdateStatus {
    let (available, last) = tokio::task::spawn_blocking(|| {
        (crate::self_update::available(), crate::self_update::state())
    })
    .await
    .unwrap_or((false, None));
    status.can_install = available;
    status.install_state = last;
    status
}

/// Body of `POST /updates/install`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstallInput {
    /// Version tag to install, as given by `latest`.
    version: String,
}

/// An update started from here does not wait for another this long.
const INSTALL_RUNNING_MS: i64 = 15 * 60_000;

/// `POST /updates/install` (administrators): asks root to install a version
/// (installation made by `install.sh` only; Docker updates its image).
pub(crate) async fn install_update(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<InstallInput>,
) -> Result<(axum::http::StatusCode, Json<crate::dto::UpdateStatus>), ApiError> {
    if !crate::self_update::valid_tag(&input.version) {
        return Err(ApiError::bad_request(format!(
            "version attendue sous la forme v2026.11.10, pas {:?}",
            input.version
        )));
    }
    let current = rustnvr_core::release_version();
    if rustnvr_core::config::is_newer_version(current, &input.version) {
        return Err(ApiError::bad_request(format!(
            "{} est plus ancienne que la version installée ({current}) : un retour en arrière se fait dans un terminal, avec rustnvr-update --version",
            input.version
        )));
    }
    let version = input.version.clone();
    let asked = tokio::task::spawn_blocking(move || {
        if !crate::self_update::available() {
            return Err(ApiError::bad_request(
                "mise à jour depuis l'interface impossible ici : installation Docker ou faite sans install.sh",
            ));
        }
        let now = unix_ms(SystemTime::now());
        let running = crate::self_update::state().is_some_and(|s| {
            s.state == "running" && s.at_ms.is_some_and(|at| now - at < INSTALL_RUNNING_MS)
        });
        if crate::self_update::pending() || running {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "conflict",
                "une mise à jour est déjà en cours",
            ));
        }
        crate::self_update::request(&version).map_err(|e| {
            ApiError::unavailable(format!("demande de mise à jour impossible : {e}"))
        })
    })
    .await
    .map_err(|e| ApiError::unavailable(e.to_string()))?;
    asked?;
    tracing::info!(version = %input.version, "update asked from the interface");
    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(with_install(state.update_status()).await),
    ))
}

/// `POST /updates/check`: checks the watched repository now.
pub(crate) async fn check_updates(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<crate::dto::UpdateStatus>, ApiError> {
    Ok(Json(
        with_install(control(&state)?.check_updates().await).await,
    ))
}

/// Body of `PUT /updates`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdatesInput {
    /// Check for new versions (the repository is the official one unless
    /// `config.toml` sets another).
    check: bool,
}

/// `PUT /updates`: turns the check on or off, then checks.
pub(crate) async fn set_updates(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<UpdatesInput>,
) -> Result<Json<crate::dto::UpdateStatus>, ApiError> {
    Ok(Json(
        with_install(control(&state)?.set_updates(input.check).await?).await,
    ))
}

/// Query of `GET /logs`.
#[derive(Deserialize)]
pub(crate) struct LogsQuery {
    /// Only messages after this `seq` (incremental reading).
    pub(crate) since: Option<u64>,
    /// Least severe level shown (`info` by default).
    pub(crate) level: Option<String>,
    pub(crate) camera: Option<String>,
    pub(crate) limit: Option<usize>,
}

/// Body of `GET /logs`.
#[derive(serde::Serialize)]
pub(crate) struct LogsDto {
    pub(crate) entries: Vec<crate::logs::LogEntry>,
    /// Last message written, to pass as `since` next time.
    pub(crate) last_seq: u64,
}

/// `GET /logs`: recent log messages (administrators only).
pub(crate) async fn logs(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Query(q): Query<LogsQuery>,
) -> Result<Json<LogsDto>, ApiError> {
    if principal.is_some_and(|p| !p.admin()) {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "forbidden",
            "le journal est réservé aux administrateurs",
        ));
    }
    Ok(Json(read_logs(&state, q)?))
}

/// Recent log messages (administrators only: the caller checks).
pub(crate) fn read_logs(state: &ApiState, q: LogsQuery) -> Result<LogsDto, ApiError> {
    let buffer = state
        .logs
        .get()
        .ok_or_else(|| ApiError::unavailable("log capture is not enabled"))?;
    let level = match q.level.as_deref() {
        None => crate::logs::LogLevel::Info,
        Some(l) => crate::logs::LogLevel::parse(l)
            .ok_or_else(|| ApiError::bad_request(format!("unknown level {l:?}")))?,
    };
    let (entries, last_seq) = buffer.query(
        q.since.unwrap_or(0),
        level,
        q.camera.as_deref().filter(|c| !c.is_empty()),
        q.limit.unwrap_or(500).min(2000),
    );
    Ok(LogsDto { entries, last_seq })
}

/// `GET /wall`: the settings of the video wall, the same on every device.
pub(crate) async fn wall(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
) -> Json<crate::dto::WallSettings> {
    let mut wall = state.wall();
    wall.cameras
        .retain(|c| crate::auth::sees(principal.as_ref(), c));
    Json(wall)
}

/// What is wrong with wall settings, if anything.
fn wall_problems(wall: &crate::dto::WallSettings) -> Option<String> {
    if wall.cameras.len() > MAX_CAMERA_ORDER {
        return Some("too many cameras".to_owned());
    }
    let mut seen = std::collections::HashSet::new();
    if let Some(id) = wall
        .cameras
        .iter()
        .find(|id| CameraId::new(id.as_str()).is_err() || !seen.insert(id.as_str()))
    {
        return Some(format!("invalid or repeated camera {id:?}"));
    }
    wall.columns
        .filter(|c| !(1..=4).contains(c))
        .map(|c| format!("columns must be between 1 and 4, not {c}"))
}

/// `PUT /wall`: the settings of the video wall, kept on the server for every
/// device (administrators).
pub(crate) async fn set_wall(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<crate::dto::WallSettings>,
) -> Result<Json<crate::dto::WallSettings>, ApiError> {
    if let Some(problem) = wall_problems(&input) {
        return Err(ApiError::bad_request(problem));
    }
    let json = serde_json::to_string(&input).map_err(internal)?;
    database(&state)?
        .set_wall_settings(&json)
        .await
        .map_err(internal)?;
    state.set_wall(input);
    Ok(Json(state.wall()))
}

/// `PUT /camera-order` body, and answer of `GET /camera-order`.
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CameraOrderInput {
    /// Camera identifiers, first first; empty: the configuration's order.
    cameras: Vec<String>,
    /// Cameras left out of the overview; absent from a `PUT`: unchanged.
    #[serde(default)]
    hidden: Option<Vec<String>>,
}

/// `GET /camera-order`: the order chosen in the interface (empty: none).
/// An account limited to some cameras sees only those (the others do not
/// exist for it).
pub(crate) async fn camera_order(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
) -> Json<CameraOrderInput> {
    let seen = |list: Vec<String>| -> Vec<String> {
        list.into_iter()
            .filter(|c| crate::auth::sees(principal.as_ref(), c))
            .collect()
    };
    Json(CameraOrderInput {
        cameras: seen(state.camera_order()),
        hidden: Some(seen(state.overview_hidden())),
    })
}

/// Most cameras an order may list.
const MAX_CAMERA_ORDER: usize = 1000;

/// `PUT /camera-order`: the order of the cameras, kept on the server for
/// every device and account (administrators).
pub(crate) async fn set_camera_order(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<CameraOrderInput>,
) -> Result<axum::http::StatusCode, ApiError> {
    if input.cameras.len() > MAX_CAMERA_ORDER {
        return Err(ApiError::bad_request("too many cameras"));
    }
    for list in std::iter::once(&input.cameras).chain(input.hidden.as_ref()) {
        if list.len() > MAX_CAMERA_ORDER {
            return Err(ApiError::bad_request("too many cameras"));
        }
        let mut seen = std::collections::HashSet::new();
        for id in list {
            if rustnvr_core::CameraId::new(id).is_err() || !seen.insert(id.as_str()) {
                return Err(ApiError::bad_request(format!(
                    "invalid or repeated camera {id:?}"
                )));
            }
        }
    }
    let db = database(&state)?;
    db.set_camera_order(&input.cameras)
        .await
        .map_err(internal)?;
    if let Some(hidden) = input.hidden {
        db.set_overview_hidden(&hidden).await.map_err(internal)?;
        state.set_overview_hidden(hidden);
    }
    state.set_camera_order(input.cameras);
    let _ = state.events.send(rustnvr_core::NvrEvent::CamerasChanged);
    Ok(axum::http::StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::WallSettings;

    #[test]
    fn checks_the_wall_settings() {
        assert_eq!(wall_problems(&WallSettings::default()), None);
        let wall = |cameras: &[&str], columns| WallSettings {
            cameras: cameras.iter().map(|c| (*c).to_owned()).collect(),
            columns,
            focus: false,
        };
        assert_eq!(wall_problems(&wall(&["garage", "entree"], Some(4))), None);
        assert!(wall_problems(&wall(&["garage", "garage"], None)).is_some());
        assert!(wall_problems(&wall(&["../x"], None)).is_some());
        assert!(wall_problems(&wall(&[], Some(0))).is_some());
        assert!(wall_problems(&wall(&[], Some(5))).is_some());
        // Absent fields: every camera, automatic layout, enlarged motion.
        let parsed: WallSettings = serde_json::from_str("{}").expect("json");
        assert_eq!(parsed, WallSettings::default());
        assert!(serde_json::from_str::<WallSettings>(r#"{"other":1}"#).is_err());
    }
}
