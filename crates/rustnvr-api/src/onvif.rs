//! What cameras detect themselves, through their ONVIF events: the list of
//! their detections, read by the NVR ([`crate::NvrControl::onvif_detections`]).

use crate::control::OnvifDetections;
use crate::routes::{ApiError, control};
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use std::sync::Arc;

/// `GET /cameras/{id}/onvif/detections` query: `refresh=1` reads the camera
/// again.
#[derive(Deserialize)]
pub(crate) struct ReadQuery {
    #[serde(default)]
    refresh: Option<String>,
}

/// `GET /cameras/{id}/onvif/detections`: what the camera detects itself
/// (person, vehicle, animal…), as last read, or read again.
pub(crate) async fn detections(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Query(q): Query<ReadQuery>,
) -> Result<Json<OnvifDetections>, ApiError> {
    let fresh = q.refresh.as_deref() == Some("1");
    Ok(Json(control(&state)?.onvif_detections(id, fresh).await?))
}
