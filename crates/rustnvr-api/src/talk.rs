//! Speaking through a camera's loudspeaker (ONVIF backchannel, else the
//! protocol of Reolink: see [`rustnvr_stream::loudspeaker`]).
//!
//! * `GET /cameras/{id}/talk`: whether the camera has a loudspeaker
//!   RustNVR can use, and whether this account may talk. The camera is asked
//!   once (one DESCRIBE), then the answer is kept [`CHECK_KEPT`].
//! * `GET /cameras/{id}/talk/ws` (WebSocket): the browser sends binary
//!   messages of 16-bit little-endian mono samples at 8 kHz; they reach the
//!   camera in the form it takes, on a connection of their own (recording
//!   never depends on it). The server sends the text
//!   `{"type":"ready","codec":"G.711 µ-law"}` once the camera accepted, and
//!   closes with a reason on failure. One person at a time per camera.

use crate::auth::{Principal, RightsWatch};
use crate::routes::{ApiError, control};
use crate::state::ApiState;
use axum::Json;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use rustnvr_stream::loudspeaker::{self, Loudspeaker};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the answer of a camera is kept.
const CHECK_KEPT: Duration = Duration::from_secs(10 * 60);
/// Each RTSP step with the camera waits this long at most.
const CAMERA_TIMEOUT: Duration = Duration::from_secs(8);
/// Without sound from the browser for this long, the talk ends.
const IDLE: Duration = Duration::from_secs(30);
/// Largest message taken from the browser: 4 s of sound, when the interface
/// sends 20 ms at a time. Without it, one message could take 64 MiB.
const MAX_MESSAGE_BYTES: usize = 64 * 1024;

/// Answers of the cameras, and who is talking.
#[derive(Default)]
pub(crate) struct Talk {
    checks: Mutex<HashMap<String, (Instant, Check)>>,
    /// Last answer of each camera (has a loudspeaker RustNVR can use), kept
    /// for good: Home Assistant offers the sounds of those that do.
    known: Mutex<HashMap<String, bool>>,
    talking: Mutex<HashSet<String>>,
}

/// What a camera said about its loudspeaker.
#[derive(Clone, Debug)]
struct Check {
    codec: Option<&'static str>,
    reason: Option<String>,
}

impl Talk {
    fn kept(&self, camera: &str) -> Option<Check> {
        let checks = self.checks.lock().unwrap_or_else(|e| e.into_inner());
        checks
            .get(camera)
            .filter(|(at, _)| at.elapsed() < CHECK_KEPT)
            .map(|(_, c)| c.clone())
    }

    /// Keeps the answer of `camera`; whether it changed whether the camera
    /// has a loudspeaker.
    fn keep(&self, camera: &str, check: Check) -> bool {
        let available = check.codec.is_some();
        self.checks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(camera.to_owned(), (Instant::now(), check));
        self.known
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(camera.to_owned(), available)
            != Some(available)
    }

    /// Reserves the camera's loudspeaker; `None` when someone talks already.
    pub(crate) fn reserve(self: &Arc<Self>, camera: &str) -> Option<Speaking> {
        let fresh = self
            .talking
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(camera.to_owned());
        fresh.then(|| Speaking {
            talk: self.clone(),
            camera: camera.to_owned(),
        })
    }
}

/// Keeps the answer of `camera`, and tells Home Assistant (through the
/// event bus) when it changed whether the camera has a loudspeaker.
fn note(state: &ApiState, camera: &str, check: Check) {
    if state.talk.keep(camera, check) {
        let _ = state.events.send(rustnvr_core::NvrEvent::CamerasChanged);
    }
}

/// Keeps that the camera refused to open its loudspeaker.
pub(crate) fn refused(state: &ApiState, camera: &str, reason: String) {
    tracing::warn!(%camera, error = %reason, "cannot talk through the camera");
    note(
        state,
        camera,
        Check {
            codec: None,
            reason: Some(reason),
        },
    );
}

/// What `camera` says of its loudspeaker: asked once (without sound), then
/// kept [`CHECK_KEPT`].
async fn probe(state: &ApiState, id: &str) -> Result<Check, ApiError> {
    if let Some(c) = state.talk.kept(id) {
        return Ok(c);
    }
    let check = match control(state)?.target(id.to_owned()).await {
        None => Check {
            codec: None,
            reason: Some("pas de flux RTSP pour cette caméra".to_owned()),
        },
        Some((target, _)) => match loudspeaker::check(&target, CAMERA_TIMEOUT).await {
            Ok(codec) => Check {
                codec: Some(codec),
                reason: None,
            },
            Err(e) => {
                tracing::debug!(camera = %id, error = %e, "no loudspeaker to talk through");
                Check {
                    codec: None,
                    reason: Some(e.to_string()),
                }
            }
        },
    };
    note(state, id, check.clone());
    Ok(check)
}

impl ApiState {
    /// Whether `camera` was last seen with a loudspeaker RustNVR can use
    /// (never asked: `false`). Does not ask the camera.
    pub fn has_loudspeaker(&self, camera: &str) -> bool {
        self.talk
            .known
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(camera)
            .copied()
            .unwrap_or(false)
    }

    /// Asks `camera` whether it has a loudspeaker RustNVR can use (the
    /// answer of the last 10 minutes, if any). A change is announced on the
    /// event bus (`CamerasChanged`).
    pub async fn check_loudspeaker(&self, camera: &str) -> bool {
        if self.camera(camera).is_none() {
            return false;
        }
        probe(self, camera)
            .await
            .is_ok_and(|check| check.codec.is_some())
    }
}

/// The loudspeaker of a camera, reserved until dropped.
pub(crate) struct Speaking {
    talk: Arc<Talk>,
    camera: String,
}

impl Drop for Speaking {
    fn drop(&mut self) {
        self.talk
            .talking
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.camera);
    }
}

/// Answer of `GET /cameras/{id}/talk`.
#[derive(Serialize)]
pub(crate) struct TalkDto {
    /// The camera has a loudspeaker RustNVR can use.
    available: bool,
    /// What the camera takes (`G.711 µ-law`), when available.
    codec: Option<&'static str>,
    /// Why not, when not available.
    reason: Option<String>,
    /// This account may talk (administrator, or the « parler » right).
    allowed: bool,
    /// Someone is talking through this camera right now.
    busy: bool,
}

/// Whether `principal` may talk through the cameras it sees: open access,
/// administrators and the viewers given the right, never a read-only token.
pub(crate) async fn may_talk(state: &ApiState, principal: Option<&Principal>) -> bool {
    let Some(p) = principal else {
        return true;
    };
    if p.read_only {
        return false;
    }
    if p.admin() {
        return true;
    }
    match (state.database.get(), p.username.as_deref()) {
        (Some(db), Some(name)) => db.user_talk(name).await.unwrap_or(false),
        _ => false,
    }
}

/// `GET /cameras/{id}/talk`.
pub(crate) async fn check(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
    Path(id): Path<String>,
) -> Result<Json<TalkDto>, ApiError> {
    if state.camera(&id).is_none() {
        return Err(ApiError::not_found(format!("no camera {id:?}")));
    }
    let check = probe(&state, &id).await?;
    let busy = state
        .talk
        .talking
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&id);
    Ok(Json(TalkDto {
        available: check.codec.is_some(),
        codec: check.codec,
        reason: check.reason,
        allowed: may_talk(&state, principal.as_deref()).await,
        busy,
    }))
}

/// `GET /cameras/{id}/talk/ws`.
pub(crate) async fn socket(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
    Path(id): Path<String>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    if state.camera(&id).is_none() {
        return Err(ApiError::not_found(format!("no camera {id:?}")));
    }
    let who = principal.map(|p| p.0);
    if !may_talk(&state, who.as_ref()).await {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "ce compte n'a pas le droit de parler par les caméras",
        ));
    }
    let (target, _) = control(&state)?
        .target(id.clone())
        .await
        .ok_or_else(|| ApiError::not_found("pas de flux RTSP pour cette caméra"))?;
    let speaking = state.talk.reserve(&id).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "conflict",
            "quelqu'un parle déjà par cette caméra",
        )
    })?;
    let user = who.as_ref().and_then(|p| p.username.clone());
    Ok(bounded(ws).on_upgrade(move |socket| {
        let rights = RightsWatch::start(state.clone(), who, id, true);
        run(state, socket, target, speaking, user, rights)
    }))
}

/// The connection, refusing (and closing on) a message that is too large.
fn bounded(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
}

async fn run(
    state: Arc<ApiState>,
    mut socket: WebSocket,
    target: rustnvr_core::RtspTarget,
    speaking: Speaking,
    user: Option<String>,
    rights: RightsWatch,
) {
    let camera = speaking.camera.clone();
    let mut back = match Loudspeaker::open(&target, CAMERA_TIMEOUT).await {
        Ok(b) => b,
        Err(e) => {
            refused(&state, &camera, e.to_string());
            close(socket, &e.to_string()).await;
            return;
        }
    };
    let codec = back.codec();
    tracing::info!(%camera, user = user.as_deref().unwrap_or("-"), codec, "talking through the camera");
    let ready = serde_json::json!({ "type": "ready", "codec": codec });
    if socket
        .send(Message::Text(ready.to_string().into()))
        .await
        .is_err()
    {
        back.close().await;
        return;
    }
    let mut samples = Vec::new();
    let reason = loop {
        let next = tokio::select! {
            next = tokio::time::timeout(IDLE, socket.recv()) => next,
            () = state.shutdown.cancelled() => break Some("RustNVR s'arrête".to_owned()),
            () = rights.withdrawn() => break Some("le droit de parler a été retiré".to_owned()),
        };
        match next {
            Err(_) => break Some("aucun son reçu depuis 30 s".to_owned()),
            Ok(None | Some(Err(_)) | Some(Ok(Message::Close(_)))) => break None,
            Ok(Some(Ok(Message::Binary(bytes)))) => {
                samples.clear();
                samples.extend(
                    bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| i16::from_le_bytes(*b)),
                );
                if let Err(e) = back.send(&samples).await {
                    tracing::warn!(%camera, error = %e, "talking through the camera stopped");
                    break Some(e.to_string());
                }
            }
            Ok(Some(Ok(_))) => {}
        }
    };
    back.close().await;
    tracing::info!(%camera, "stopped talking through the camera");
    if let Some(reason) = reason {
        close(socket, &reason).await;
    }
    drop(speaking);
}

async fn close(mut socket: WebSocket, reason: &str) {
    // WebSocket close reasons are limited to 123 bytes.
    let mut end = reason.len().min(120);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    let frame = CloseFrame {
        code: 1000,
        reason: reason[..end].to_owned().into(),
    };
    let _ = socket.send(Message::Close(Some(frame))).await;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn one_person_at_a_time_per_camera() {
        let talk = Arc::new(Talk::default());
        let first = talk.reserve("sonnette").unwrap();
        assert!(talk.reserve("sonnette").is_none());
        assert!(talk.reserve("jardin").is_some(), "another camera is free");
        drop(first);
        assert!(talk.reserve("sonnette").is_some(), "free again");
    }

    #[tokio::test]
    async fn a_message_too_large_ends_the_connection() {
        use futures::{SinkExt as _, StreamExt as _};
        use tokio_tungstenite::tungstenite::Message as Sent;
        // Answers each message with its length, behind the limit of `socket`.
        let app = axum::Router::new().route(
            "/",
            axum::routing::get(|ws: WebSocketUpgrade| async {
                bounded(ws).on_upgrade(|mut socket: WebSocket| async move {
                    while let Some(Ok(Message::Binary(b))) = socket.recv().await {
                        let _ = socket.send(Message::Text(b.len().to_string().into())).await;
                    }
                })
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/"))
            .await
            .unwrap();
        for size in [320, MAX_MESSAGE_BYTES] {
            ws.send(Sent::Binary(vec![0; size].into())).await.unwrap();
            let answer = ws.next().await.unwrap().unwrap();
            assert_eq!(answer.into_text().unwrap().as_str(), size.to_string());
        }
        let _ = ws
            .send(Sent::Binary(vec![0; MAX_MESSAGE_BYTES + 2].into()))
            .await;
        let answer = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("the connection ends");
        assert!(!matches!(answer, Some(Ok(Sent::Text(_)))), "{answer:?}");
    }

    #[tokio::test]
    async fn administrators_and_viewers_given_the_right_talk() {
        let dir = tempfile::tempdir().unwrap();
        let state = ApiState::new(
            Vec::new(),
            dir.path().to_path_buf(),
            rustnvr_core::events::event_bus(4),
            None,
            crate::transcode::LiveSettings::default(),
        );
        let db = rustnvr_storage::Database::open(dir.path()).await.unwrap();
        db.create_user("bob", "h", "viewer", 1).await.unwrap();
        state.set_database(db.clone());
        let admin = Principal {
            username: Some("a".into()),
            role: "admin",
            cameras: None,
            read_only: false,
            token: false,
            credential: crate::auth::Credential::default(),
        };
        assert!(may_talk(&state, Some(&admin)).await);
        assert!(may_talk(&state, None).await, "open access");
        let token = Principal {
            read_only: true,
            ..admin.clone()
        };
        assert!(!may_talk(&state, Some(&token)).await);
        let bob = Principal {
            username: Some("bob".into()),
            role: "viewer",
            ..admin
        };
        assert!(!may_talk(&state, Some(&bob)).await, "no right at first");
        db.set_user_talk("bob", true).await.unwrap();
        assert!(may_talk(&state, Some(&bob)).await, "right given");
        let bob_token = Principal {
            read_only: true,
            ..bob
        };
        assert!(!may_talk(&state, Some(&bob_token)).await);
    }
}
