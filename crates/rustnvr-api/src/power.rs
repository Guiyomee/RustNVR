//! Stopping or restarting RustNVR from the interface (Paramètres → Système).
//!
//! RustNVR cannot start itself again: a restart ends the program cleanly
//! with [`RESTART_EXIT_CODE`] and counts on what runs it (systemd with
//! `Restart=on-failure`, Docker with a restart policy) to start it again. A
//! stop ends it with success: systemd then leaves it stopped, but Docker
//! would start it again, so a stop is only offered under systemd or by hand.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;

use crate::routes::ApiError;
use crate::state::ApiState;

/// Exit code of a restart asked from the interface (`EX_TEMPFAIL`): not 0,
/// so that `Restart=on-failure` and Docker's policies start RustNVR again.
pub const RESTART_EXIT_CODE: u8 = 75;

/// What the interface asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    /// End the program; what runs it starts it again.
    Restart,
    /// End the program and stay stopped.
    Stop,
}

/// What runs RustNVR, as far as it can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Manager {
    /// A systemd service (`INVOCATION_ID` is set by systemd).
    Systemd,
    /// The Home Assistant app (the Supervisor gives it a token).
    HomeAssistant,
    /// A Docker container.
    Docker,
    /// Started by hand: nothing would start it again.
    None,
}

/// `GET /system/power`: what the two buttons can do here.
#[derive(Debug, Serialize)]
pub(crate) struct PowerDto {
    manager: Manager,
    /// Why « Redémarrer » cannot be used here (`None`: it can).
    restart_unavailable: Option<String>,
    /// Why « Arrêter » cannot be used here (`None`: it can).
    stop_unavailable: Option<String>,
}

fn manager() -> Manager {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if set("SUPERVISOR_TOKEN") {
        Manager::HomeAssistant
    } else if std::path::Path::new("/.dockerenv").exists() {
        Manager::Docker
    } else if set("INVOCATION_ID") {
        Manager::Systemd
    } else {
        Manager::None
    }
}

fn view(manager: Manager) -> PowerDto {
    let ha = "dans Home Assistant : Paramètres → Apps → RustNVR";
    let (restart, stop) = match manager {
        Manager::Systemd => (None, None),
        Manager::Docker => (
            None,
            Some("sous Docker, le conteneur repartirait aussitôt : docker stop rustnvr".to_owned()),
        ),
        Manager::HomeAssistant => (Some(ha.to_owned()), Some(ha.to_owned())),
        Manager::None => (
            Some("RustNVR a été lancé à la main : rien ne le relancerait".to_owned()),
            None,
        ),
    };
    PowerDto {
        manager,
        restart_unavailable: restart,
        stop_unavailable: stop,
    }
}

/// `GET /system/power`.
pub(crate) async fn power() -> Json<PowerDto> {
    Json(view(manager()))
}

async fn ask(state: &ApiState, action: PowerAction) -> Result<StatusCode, ApiError> {
    let v = view(manager());
    let refused = match action {
        PowerAction::Restart => v.restart_unavailable,
        PowerAction::Stop => v.stop_unavailable,
    };
    if let Some(why) = refused {
        return Err(ApiError::bad_request(why));
    }
    tracing::warn!(?action, "asked from the interface");
    // The answer leaves before the server stops.
    let _ = state.power.send(Some(action));
    Ok(StatusCode::ACCEPTED)
}

/// `POST /system/restart` (administrators).
pub(crate) async fn restart(State(state): State<Arc<ApiState>>) -> Result<StatusCode, ApiError> {
    ask(&state, PowerAction::Restart).await
}

/// `POST /system/stop` (administrators).
pub(crate) async fn stop(State(state): State<Arc<ApiState>>) -> Result<StatusCode, ApiError> {
    ask(&state, PowerAction::Stop).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_manager_offers_what_it_can_undo() {
        let s = view(Manager::Systemd);
        assert!(s.restart_unavailable.is_none() && s.stop_unavailable.is_none());
        let d = view(Manager::Docker);
        assert!(d.restart_unavailable.is_none() && d.stop_unavailable.is_some());
        let h = view(Manager::HomeAssistant);
        assert!(h.restart_unavailable.is_some() && h.stop_unavailable.is_some());
        let n = view(Manager::None);
        assert!(n.restart_unavailable.is_some() && n.stop_unavailable.is_none());
    }
}
