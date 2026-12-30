//! Text said through a camera's loudspeaker, by the text to speech
//! downloaded on demand ([`crate::control::NvrControl::synthesize`]).
//!
//! * `GET /speech`: whether it is installed, the voice of the language of
//!   RustNVR, what installing downloads.
//! * `POST /speech/install` (administrators): downloads it in the background.
//! * `POST /cameras/{id}/say` `{"text": "…"}`: says the text through the
//!   loudspeaker, with the rights and the « one at a time » of talking.

use crate::auth::Principal;
use crate::control::SpeechStatus;
use crate::routes::{ApiError, control};
use crate::sounds::{PlayDto, finish, send, to_mono_8k};
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use std::sync::Arc;

/// Longest text said, in characters.
pub(crate) const MAX_TEXT: usize = 200;

/// The text to say on one line, without control characters; refused when
/// empty or longer than [`MAX_TEXT`].
fn clean_text(text: &str) -> Result<String, String> {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return Err("aucun texte à dire".to_owned());
    }
    if line.chars().count() > MAX_TEXT {
        return Err(format!("texte trop long ({MAX_TEXT} caractères au plus)"));
    }
    Ok(line)
}

/// Says `text` through the loudspeaker of `camera`: its length in
/// milliseconds once the camera accepted. Rights are checked by the caller.
async fn speak(state: &Arc<ApiState>, camera: &str, text: &str) -> Result<u64, ApiError> {
    let text = clean_text(text).map_err(ApiError::bad_request)?;
    if state.camera(camera).is_none() {
        return Err(ApiError::not_found(format!("no camera {camera:?}")));
    }
    let (rate, said) = control(state)?.synthesize(text).await?;
    let samples = finish(&to_mono_8k(rate, 1, &said)).map_err(ApiError::internal)?;
    send(state, camera, "text to speech", samples).await
}

impl ApiState {
    /// Says `text` through the loudspeaker of `camera`, by the text to
    /// speech; its length in milliseconds once the camera accepted. No
    /// account check: for Home Assistant (MQTT) and callers that checked
    /// the rights.
    pub async fn say(self: &Arc<Self>, camera: &str, text: &str) -> Result<u64, String> {
        speak(self, camera, text)
            .await
            .map_err(|e| e.message().to_owned())
    }
}

/// `GET /speech`.
pub(crate) async fn status(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<SpeechStatus>, ApiError> {
    Ok(Json(control(&state)?.speech().await))
}

/// `POST /speech/install`: started in the background (`GET /speech` tells
/// when it is done).
pub(crate) async fn install(State(state): State<Arc<ApiState>>) -> Result<StatusCode, ApiError> {
    control(&state)?.install_speech().await?;
    Ok(StatusCode::ACCEPTED)
}

/// Body of `POST /cameras/{id}/say`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SayInput {
    text: String,
}

/// `POST /cameras/{id}/say`.
pub(crate) async fn say(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
    Path(camera): Path<String>,
    Json(input): Json<SayInput>,
) -> Result<(StatusCode, Json<PlayDto>), ApiError> {
    if !crate::talk::may_talk(&state, principal.as_deref()).await {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "ce compte n'a pas le droit de parler par les caméras",
        ));
    }
    let duration_ms = speak(&state, &camera, &input.text).await?;
    Ok((StatusCode::ACCEPTED, Json(PlayDto { duration_ms })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_is_one_clean_line_of_limited_length() {
        assert_eq!(
            clean_text("  Bonjour,\n  le colis\test  devant. ").as_deref(),
            Ok("Bonjour, le colis est devant.")
        );
        assert!(clean_text(" \n ").is_err());
        assert!(clean_text(&"é".repeat(MAX_TEXT)).is_ok());
        assert!(clean_text(&"é".repeat(MAX_TEXT + 1)).is_err());
    }
}
