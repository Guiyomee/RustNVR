//! `GET /api/v1/clips/{file}`: the video clip of an ended event, made for
//! Home Assistant and the JSON webhooks (`[mqtt.clips]`). Reachable without
//! an account: the name holds 128 random bits, given only on MQTT and to
//! the webhooks (like the pictures published on MQTT).

use crate::routes::ApiError;
use crate::state::ApiState;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;
use tower::ServiceExt as _;
use tower_http::services::ServeFile;

/// Folder of the event clips, under the data folder.
pub const EVENT_CLIPS_DIR: &str = "event-clips";

/// The clip name of `file`: 32 hexadecimal digits then `.mp4`.
fn valid_name(file: &str) -> bool {
    file.strip_suffix(".mp4").is_some_and(|key| {
        key.len() == 32
            && key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// `GET /clips/{file}`.
pub(crate) async fn clip(
    State(state): State<Arc<ApiState>>,
    Path(file): Path<String>,
    req: Request,
) -> Result<Response, ApiError> {
    let gone = || ApiError::not_found("clip introuvable ou expiré");
    if !valid_name(&file) {
        return Err(gone());
    }
    let path = state.event_clip_dir().join(&file);
    if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
        return Err(gone());
    }
    // Serving a file never fails (`Infallible`): a missing file is a 404.
    let Ok(response) = ServeFile::new(&path).oneshot(req).await;
    let mut response = response.into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clip_names_are_served() {
        assert!(valid_name("0123456789abcdef0123456789abcdef.mp4"));
        assert!(!valid_name("0123456789ABCDEF0123456789abcdef.mp4"));
        assert!(!valid_name("0123456789abcdef.mp4"));
        assert!(!valid_name("../0123456789abcdef0123456789abcd.mp4"));
        assert!(!valid_name("0123456789abcdef0123456789abcdef.txt"));
    }
}
