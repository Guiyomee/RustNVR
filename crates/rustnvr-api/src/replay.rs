//! Kept pictures of the object recognition and its replay on them
//! (`ai.keep_pictures`): listed and shown to every account, deleted and
//! replayed by administrators (POST / DELETE).

use crate::control::{
    CaptureDay, CapturePicture, CaptureSelection, CapturesSelected, EnrollRequest, Enrolled,
    FaceRemoval, FaceScanRequest, FaceScanResult, Person, PersonFace, RenamePerson, ReplayResult,
};
use crate::routes::{ApiError, control};
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// `GET /ai/captures`: days with kept pictures, the most recent first.
pub(crate) async fn days(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
) -> Result<Json<Vec<CaptureDay>>, ApiError> {
    let mut days = control(&state)?.captures().await?;
    days.retain(|d| crate::auth::sees(principal.as_ref(), &d.camera));
    Ok(Json(days))
}

/// `GET /ai/captures/{camera}/{day}`: the kept pictures of a day.
pub(crate) async fn pictures(
    State(state): State<Arc<ApiState>>,
    Path((camera, day)): Path<(String, String)>,
) -> Result<Json<Vec<CapturePicture>>, ApiError> {
    Ok(Json(control(&state)?.capture_pictures(camera, day).await?))
}

/// `GET /ai/captures/{camera}/{day}/{file}`: one kept picture (JPEG).
pub(crate) async fn picture(
    State(state): State<Arc<ApiState>>,
    Path((camera, day, file)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    let jpeg = control(&state)?.capture_picture(camera, day, file).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=3600"),
        ],
        jpeg,
    )
        .into_response())
}

/// Answer of `DELETE /ai/captures/{camera}/{day}`.
#[derive(Serialize)]
pub(crate) struct Deleted {
    deleted: usize,
}

/// `DELETE /ai/captures/{camera}/{day}`: deletes the kept pictures of a day.
pub(crate) async fn delete(
    State(state): State<Arc<ApiState>>,
    Path((camera, day)): Path<(String, String)>,
) -> Result<Json<Deleted>, ApiError> {
    let deleted = control(&state)?.delete_captures(camera, day, None).await?;
    Ok(Json(Deleted { deleted }))
}

/// `DELETE /ai/captures/{camera}/{day}/{file}`: deletes one kept picture.
pub(crate) async fn delete_picture(
    State(state): State<Arc<ApiState>>,
    Path((camera, day, file)): Path<(String, String, String)>,
) -> Result<Json<Deleted>, ApiError> {
    let deleted = control(&state)?
        .delete_captures(camera, day, Some(file))
        .await?;
    Ok(Json(Deleted { deleted }))
}

/// `POST /ai/captures/delete/preview`: how many kept pictures the selection
/// takes, deleting nothing.
pub(crate) async fn preview_delete_selection(
    State(state): State<Arc<ApiState>>,
    Json(selection): Json<CaptureSelection>,
) -> Result<Json<CapturesSelected>, ApiError> {
    Ok(Json(
        control(&state)?.select_captures(selection, false).await?,
    ))
}

/// `POST /ai/captures/delete`: deletes the kept pictures of the selection.
pub(crate) async fn delete_selection(
    State(state): State<Arc<ApiState>>,
    Json(selection): Json<CaptureSelection>,
) -> Result<Json<CapturesSelected>, ApiError> {
    Ok(Json(
        control(&state)?.select_captures(selection, true).await?,
    ))
}

/// `POST /ai/replay` body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReplayRequest {
    camera: String,
    day: String,
    /// Only this picture (absent: the whole day).
    #[serde(default)]
    file: Option<String>,
}

/// `POST /ai/replay`: analyses the kept pictures of a day (or one of them)
/// again, with the recognition settings in use now.
pub(crate) async fn replay(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<ReplayRequest>,
) -> Result<Json<ReplayResult>, ApiError> {
    Ok(Json(
        control(&state)?
            .replay(input.camera, input.day, input.file)
            .await?,
    ))
}

/// `POST /ai/faces/scan`: scans the kept pictures of a period for faces and
/// groups the ones that look alike (built-in face recognition; administrators).
pub(crate) async fn scan_faces(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<FaceScanRequest>,
) -> Result<Json<FaceScanResult>, ApiError> {
    Ok(Json(control(&state)?.scan_faces(input).await?))
}

/// `GET /ai/faces/people`: the enrolled people (administrators).
pub(crate) async fn people(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<Vec<Person>>, ApiError> {
    Ok(Json(control(&state)?.people().await?))
}

/// `GET /ai/faces/people/{id}`: the reference faces of a person.
pub(crate) async fn person_faces(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<PersonFace>>, ApiError> {
    Ok(Json(control(&state)?.person_faces(id).await?))
}

/// `POST /ai/faces/people`: enrols faces from a scan under a new or existing
/// person.
pub(crate) async fn enroll(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<EnrollRequest>,
) -> Result<Json<Enrolled>, ApiError> {
    Ok(Json(control(&state)?.enroll(input).await?))
}

/// `PUT /ai/faces/people/{id}`: renames a person.
pub(crate) async fn rename_person(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<i64>,
    Json(input): Json<RenamePerson>,
) -> Result<Json<()>, ApiError> {
    control(&state)?.rename_person(id, input.name).await?;
    Ok(Json(()))
}

/// `DELETE /ai/faces/people/{id}`: deletes a person and all their faces.
pub(crate) async fn delete_person(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<i64>,
    Query(q): Query<DeletePersonQuery>,
) -> Result<Json<FaceRemoval>, ApiError> {
    Ok(Json(
        control(&state)?.delete_person(id, q.forget_events).await?,
    ))
}

/// Query of `DELETE /ai/faces/people/{id}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeletePersonQuery {
    /// Erase the name from the past events too.
    #[serde(default)]
    forget_events: bool,
}

/// `DELETE /ai/faces/faces/{id}`: removes one reference face.
pub(crate) async fn delete_face(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<i64>,
) -> Result<Json<FaceRemoval>, ApiError> {
    Ok(Json(control(&state)?.delete_face(id).await?))
}

/// `GET /ai/faces/thumb/{id}`: the JPEG thumbnail of a reference face.
pub(crate) async fn face_thumbnail(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let bytes = control(&state)?.face_thumbnail(id).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=86400"),
        ],
        bytes,
    )
        .into_response())
}
