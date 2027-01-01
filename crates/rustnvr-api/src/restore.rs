//! Restoring from a backup (administrators only): open it, see what it
//! holds, restore the configuration, the database, recordings and pictures
//! ([`crate::NvrControl::restore_open`] and the others). Backup jobs are
//! checked from here too (`/backups/jobs/{id}/verify`).

use crate::control::{
    BackupPreview, BackupRestored, BackupsView, RestoreCatalog, RestoreOpenInput, RestoreRunInput,
    RestoreState,
};
use crate::routes::{ApiError, control};
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use std::sync::Arc;

type Admin = Option<axum::Extension<crate::auth::Principal>>;

/// Restoring replaces passwords and accounts: administrators only.
fn admin_only(principal: &Admin) -> Result<(), ApiError> {
    if principal.as_ref().is_some_and(|p| !p.admin()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "la restauration est réservée aux administrateurs",
        ));
    }
    Ok(())
}

/// `POST /restore/open`: opens a backup, says what it holds.
pub(crate) async fn open(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<RestoreOpenInput>,
) -> Result<Json<RestoreCatalog>, ApiError> {
    admin_only(&principal)?;
    if input.job.is_some() == input.target.is_some() {
        return Err(ApiError::bad_request(
            "choisissez une sauvegarde de cette installation ou décrivez où elle est",
        ));
    }
    Ok(Json(control(&state)?.restore_open(input).await?))
}

/// `POST /restore/config/inspect` body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfigPath {
    path: String,
}

/// `POST /restore/config/inspect`: what restoring this configuration does.
pub(crate) async fn config_inspect(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<ConfigPath>,
) -> Result<Json<BackupPreview>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(
        control(&state)?.restore_config_inspect(input.path).await?,
    ))
}

/// `POST /restore/config/apply` body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfigApply {
    path: String,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    motion: bool,
}

/// `POST /restore/config/apply`: writes the chosen files back; used from
/// the next start.
pub(crate) async fn config_apply(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<ConfigApply>,
) -> Result<Json<BackupRestored>, ApiError> {
    admin_only(&principal)?;
    if input.files.is_empty() && !input.motion {
        return Err(ApiError::bad_request("rien à restaurer"));
    }
    let restored = control(&state)?
        .restore_config_apply(input.path, input.files, input.motion)
        .await?;
    state.set_config_restored();
    Ok(Json(restored))
}

/// `POST /restore/run`: starts restoring (answers at once).
pub(crate) async fn run(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<RestoreRunInput>,
) -> Result<(StatusCode, Json<RestoreState>), ApiError> {
    admin_only(&principal)?;
    if input.database.is_none() && input.videos.is_empty() && !input.images {
        return Err(ApiError::bad_request("rien à restaurer"));
    }
    let database = input.database.is_some();
    let started = control(&state)?.restore_run(input).await?;
    if database {
        // The database is used from the next start.
        state.set_config_restored();
    }
    Ok((StatusCode::ACCEPTED, Json(started)))
}

/// `GET /restore/status`.
pub(crate) async fn status(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
) -> Result<Json<RestoreState>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.restore_state().await?))
}

/// `POST /restore/cancel`.
pub(crate) async fn cancel(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
) -> Result<Json<RestoreState>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.restore_cancel().await?))
}

/// `POST /restore/close`.
pub(crate) async fn close(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
) -> Result<Json<RestoreState>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.restore_close().await?))
}

/// `POST /backups/jobs/{id}/verify`: reads a few files back now.
pub(crate) async fn verify_job(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
) -> Result<Json<BackupsView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.verify_backup_job(id).await?))
}
