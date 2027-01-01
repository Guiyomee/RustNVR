//! Backup and restore of the configuration (administrators only): the file
//! is made and read by the NVR ([`crate::NvrControl::backup`]); the API only
//! carries it, base64 inside JSON for the uploads.

use crate::control::{
    AutoBackupInput, AutoBackupRun, AutoBackupView, BackupPreview, BackupRecovery, BackupRestored,
    BackupsView,
};
use crate::routes::{ApiError, control};
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Largest backup made and accepted. The settings weigh a few kilobytes, but
/// each reference face of the people enrolled adds about ten (embedding and
/// thumbnail): this leaves room for a few thousand of them.
pub const MAX_BACKUP_BYTES: usize = 32 * 1024 * 1024;

/// Largest request carrying a backup: base64, with the rest of the JSON.
pub(crate) const MAX_BACKUP_BODY: usize = MAX_BACKUP_BYTES / 3 * 4 + 65_536;

type Admin = Option<axum::Extension<crate::auth::Principal>>;

/// Backups hold every password: administrators only.
fn admin_only(principal: &Admin) -> Result<(), ApiError> {
    if principal.as_ref().is_some_and(|p| !p.admin()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "les sauvegardes sont réservées aux administrateurs",
        ));
    }
    Ok(())
}

/// `POST /backup` body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackupRequest {
    passphrase: String,
}

/// `POST /backup`: the encrypted backup, as a file to download.
pub(crate) async fn create(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<BackupRequest>,
) -> Result<Response, ApiError> {
    admin_only(&principal)?;
    let data = control(&state)?.backup(input.passphrase).await?;
    let day = jiff::ZonedDateTime::now()
        .strftime("%Y%m%d-%H%M")
        .to_string();
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"rustnvr-config-{day}.rnvrbak\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        data,
    )
        .into_response())
}

/// `POST /backup/inspect` body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InspectRequest {
    /// The backup file, base64.
    data: String,
    passphrase: String,
}

fn decode(data: &str) -> Result<Vec<u8>, ApiError> {
    if data.len() > MAX_BACKUP_BYTES / 3 * 4 + 8 {
        return Err(ApiError::bad_request(
            "fichier trop gros pour une sauvegarde",
        ));
    }
    base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| ApiError::bad_request("fichier illisible (base64 attendu)"))
}

/// `POST /backup/inspect`: what restoring this backup would do.
pub(crate) async fn inspect(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<InspectRequest>,
) -> Result<Json<BackupPreview>, ApiError> {
    admin_only(&principal)?;
    let data = decode(&input.data)?;
    Ok(Json(
        control(&state)?
            .backup_inspect(data, input.passphrase)
            .await?,
    ))
}

/// `POST /backup/restore` body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RestoreRequest {
    data: String,
    passphrase: String,
    /// Files to write back (names of [`BackupPreview::files`]).
    #[serde(default)]
    files: Vec<String>,
    /// Restore the detection settings of the cameras too.
    #[serde(default)]
    motion: bool,
}

/// `POST /backup/restore`: writes back the chosen parts; used from the next
/// start of the server.
pub(crate) async fn restore(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<RestoreRequest>,
) -> Result<Json<BackupRestored>, ApiError> {
    admin_only(&principal)?;
    if input.files.is_empty() && !input.motion {
        return Err(ApiError::bad_request("rien à restaurer"));
    }
    let data = decode(&input.data)?;
    let restored = control(&state)?
        .backup_restore(data, input.passphrase, input.files, input.motion)
        .await?;
    state.set_config_restored();
    Ok(Json(restored))
}

/// `GET /backup/auto`: the automatic backups.
pub(crate) async fn auto(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
) -> Result<Json<AutoBackupView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.auto_backup().await?))
}

/// `PUT /backup/auto`: stores their settings.
pub(crate) async fn set_auto(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<AutoBackupInput>,
) -> Result<Json<AutoBackupView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.set_auto_backup(input).await?))
}

/// `POST /backup/auto/run`: makes one now.
pub(crate) async fn run_auto(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
) -> Result<Json<AutoBackupRun>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.run_auto_backup().await?))
}

/// `GET /backups`: the backup jobs.
pub(crate) async fn jobs(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
) -> Result<Json<BackupsView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.backups().await?))
}

/// `GET /backups/activity` query.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ActivityQuery {
    /// `job:seq,job:seq`: the entries already read, per job.
    #[serde(default)]
    since: String,
    /// The lines of rclone already read.
    #[serde(default)]
    rclone: u64,
}

/// `job:seq,job:seq` → seq per job (malformed parts ignored).
fn parse_since(text: &str) -> std::collections::HashMap<String, u64> {
    text.split(',')
        .filter_map(|p| {
            let (id, n) = p.rsplit_once(':')?;
            Some((id.to_owned(), n.parse().ok()?))
        })
        .collect()
}

/// `GET /backups/activity`: what the jobs and rclone are doing.
pub(crate) async fn activity(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    axum::extract::Query(q): axum::extract::Query<ActivityQuery>,
) -> Result<Json<crate::control::BackupActivityView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(
        control(&state)?
            .backup_activity(parse_since(&q.since), q.rclone)
            .await?,
    ))
}

/// `PUT /backups/settings` body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackupSettingsRequest {
    origin: String,
    #[serde(default)]
    passphrase: Option<String>,
}

/// `PUT /backups/settings`: name of the installation, passphrase.
pub(crate) async fn set_settings(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<BackupSettingsRequest>,
) -> Result<Json<BackupsView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(
        control(&state)?
            .set_backup_settings(input.origin, input.passphrase)
            .await?,
    ))
}

/// `POST /backups/jobs`: a new job.
pub(crate) async fn create_job(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(job): Json<rustnvr_core::config::BackupJob>,
) -> Result<Json<BackupsView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.save_backup_job(None, job).await?))
}

/// `PUT /backups/jobs/{id}`: a job changed (an S3 secret left out is kept).
pub(crate) async fn update_job(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
    Json(job): Json<rustnvr_core::config::BackupJob>,
) -> Result<Json<BackupsView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.save_backup_job(Some(id), job).await?))
}

/// `DELETE /backups/jobs/{id}`.
pub(crate) async fn delete_job(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
) -> Result<Json<BackupsView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.delete_backup_job(id).await?))
}

/// `POST /backups/jobs/{id}/run`.
pub(crate) async fn run_job(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
) -> Result<Json<BackupsView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.run_backup_job(id).await?))
}

/// `POST /backups/jobs/{id}/confirm-deletes`.
pub(crate) async fn confirm_deletes(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
) -> Result<Json<BackupsView>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(control(&state)?.confirm_backup_deletes(id).await?))
}

/// `POST /backups/jobs/{id}/test` answer.
#[derive(Serialize)]
pub(crate) struct TestAnswer {
    ok: bool,
    target: String,
}

/// `POST /backups/jobs/{id}/test`: writes, lists and deletes a small file.
pub(crate) async fn test_job(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Path(id): Path<String>,
) -> Result<Json<TestAnswer>, ApiError> {
    admin_only(&principal)?;
    let target = control(&state)?.test_backup_job(id).await?;
    Ok(Json(TestAnswer { ok: true, target }))
}

/// `POST /backups/recovery` body.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryRequest {
    passphrase: String,
}

/// `POST /backups/recovery`: the recovery sheet.
pub(crate) async fn recovery(
    State(state): State<Arc<ApiState>>,
    principal: Admin,
    Json(input): Json<RecoveryRequest>,
) -> Result<Json<BackupRecovery>, ApiError> {
    admin_only(&principal)?;
    Ok(Json(
        control(&state)?.backup_recovery(input.passphrase).await?,
    ))
}

#[cfg(test)]
mod activity_tests {
    #[test]
    fn reads_the_entries_already_seen() {
        let m = super::parse_since("videos:12,conf:3,bad,x:y,");
        assert_eq!(m.len(), 2);
        assert_eq!(m["videos"], 12);
        assert_eq!(m["conf"], 3);
    }
}
