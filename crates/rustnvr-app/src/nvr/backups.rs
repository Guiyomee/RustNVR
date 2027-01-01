//! Backup and restore of the configuration, for the API (the format and the
//! checks are in [`crate::backup`]).

use super::Shared;
use crate::backup::{self, BackupFace, BackupPerson, FileState};
use base64::Engine as _;
use rustnvr_api::{BackupCamera, BackupFile, BackupPreview, BackupRestored, ControlError};
use rustnvr_core::{CameraId, MotionSettings};
use std::collections::BTreeMap;
use std::path::PathBuf;
use tracing::{info, warn};

/// Length of an SFace face embedding (128 floats). A restored face whose
/// embedding is not this long is refused — matches `rustnvr_ai::faces`.
const FACE_EMBEDDING_LEN: usize = 128;

/// The enrolled people with their reference faces and thumbnails, for a
/// backup; `None` when there is no database. Reads the thumbnail files, so it
/// runs off the request path (called before the blocking seal).
async fn collect_people(shared: &Shared) -> Result<Option<Vec<BackupPerson>>, ControlError> {
    let Some(db) = &shared.database else {
        return Ok(None);
    };
    let root = {
        shared
            .captures_root
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|(root, _)| root.clone())
    };
    let people = db
        .people()
        .await
        .map_err(|e| ControlError::Internal(format!("personnes : {e}")))?;
    let mut out = Vec::with_capacity(people.len());
    for p in people {
        let faces = db
            .person_faces(p.id)
            .await
            .map_err(|e| ControlError::Internal(format!("visages : {e}")))?;
        let mut backed = Vec::with_capacity(faces.len());
        for f in faces {
            // The thumbnail bytes, when the file is still there.
            let thumbnail_b64 = root
                .as_ref()
                .and_then(|r| crate::faces_store::read(r, &f.thumbnail).ok())
                .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes))
                .unwrap_or_default();
            backed.push(BackupFace {
                embedding: f.embedding,
                thumbnail_b64,
                camera: f.camera,
                day: f.day,
                file: f.file,
                at_ms: f.at_ms,
            });
        }
        out.push(BackupPerson {
            name: p.name,
            created_ms: p.created_ms,
            faces: backed,
        });
    }
    Ok(Some(out))
}

/// Decodes a backup thumbnail (base64); `None` when empty or invalid.
fn decode_thumb(b64: &str) -> Option<Vec<u8>> {
    if b64.is_empty() {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(b64).ok()
}

fn config_file(shared: &Shared) -> Result<PathBuf, ControlError> {
    shared.config_file.clone().ok_or_else(|| {
        ControlError::Internal("la configuration ne vient pas d'un fichier".to_owned())
    })
}

fn blocking_failed(_: tokio::task::JoinError) -> ControlError {
    ControlError::Internal("sauvegarde interrompue".to_owned())
}

/// What a backup of the configuration holds, not encrypted. Blocking work
/// off the runtime.
pub(super) async fn gather(shared: &Shared) -> Result<backup::Backup, ControlError> {
    let config = config_file(shared)?;
    let motion: BTreeMap<String, MotionSettings> = match &shared.database {
        Some(db) => db
            .motion_settings()
            .await
            .map_err(|e| ControlError::Internal(format!("réglages de détection : {e}")))?
            .into_iter()
            .collect(),
        None => BTreeMap::new(),
    };
    // The settings kept in the database for every device.
    let (wall, journeys) = match &shared.database {
        Some(db) => (
            db.wall_settings()
                .await
                .map_err(|e| ControlError::Internal(format!("réglages du mur : {e}")))?,
            db.journey_settings()
                .await
                .map_err(|e| ControlError::Internal(format!("trajets : {e}")))?,
        ),
        None => (None, None),
    };
    let people = collect_people(shared).await?;
    let now = jiff::Timestamp::now().as_millisecond();
    tokio::task::spawn_blocking(move || {
        let mut b = backup::collect(&config, motion, now)
            .map_err(|e| ControlError::Internal(format!("lecture de la configuration : {e}")))?;
        b.wall = wall;
        b.journeys = journeys;
        b.people = people;
        Ok(b)
    })
    .await
    .map_err(blocking_failed)?
}

/// The backup of the configuration, encrypted with `passphrase`.
pub(super) async fn make(shared: &Shared, passphrase: String) -> Result<Vec<u8>, ControlError> {
    if passphrase.chars().count() < backup::MIN_PASSPHRASE {
        return Err(ControlError::Invalid(format!(
            "phrase secrète : {} caractères au moins",
            backup::MIN_PASSPHRASE
        )));
    }
    let b = gather(shared).await?;
    let sealed = tokio::task::spawn_blocking(move || {
        let files = b.files.len();
        let cameras = b.motion.len();
        backup::seal(&b, &passphrase)
            .map(|data| (data, files, cameras))
            .map_err(|e| ControlError::Internal(e.to_string()))
    })
    .await
    .map_err(blocking_failed)??;
    // Said now, not on the day it is needed: it could not be restored.
    if sealed.0.len() > rustnvr_api::MAX_BACKUP_BYTES {
        return Err(ControlError::Invalid(format!(
            "sauvegarde trop grosse pour être restaurée ({} Mio, {} au plus) : retirez des visages de référence",
            sealed.0.len().div_ceil(1024 * 1024),
            rustnvr_api::MAX_BACKUP_BYTES / (1024 * 1024)
        )));
    }
    info!(
        files = sealed.1,
        detection_settings = sealed.2,
        "configuration backup made"
    );
    Ok(sealed.0)
}

/// A digest of the configuration as it would be backed up (the time it is
/// made left out), to know whether it changed.
pub(super) async fn digest(shared: &Shared) -> Result<[u8; 32], ControlError> {
    let mut b = gather(shared).await?;
    b.created_ms = 0;
    let json = serde_json::to_vec(&b).map_err(|e| ControlError::Internal(e.to_string()))?;
    let d = ring::digest::digest(&ring::digest::SHA256, &json);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    Ok(out)
}

fn preview_dto(p: backup::Preview) -> BackupPreview {
    BackupPreview {
        created_ms: p.created_ms,
        rustnvr: p.rustnvr,
        files: p
            .files
            .into_iter()
            .map(|(name, state, problem)| BackupFile {
                name,
                problem,
                state: match state {
                    FileState::Same => "same",
                    FileState::Changed => "changed",
                    FileState::New => "new",
                    FileState::NotInBackup => "not_in_backup",
                },
            })
            .collect(),
        cameras: p
            .cameras
            .into_iter()
            .map(|(id, name)| BackupCamera { id, name })
            .collect(),
        motion: p.motion,
        wall: p.wall,
        journeys: p.journeys,
        problems: p.problems,
    }
}

fn opened(data: &[u8], passphrase: &str) -> Result<backup::Backup, ControlError> {
    backup::open(data, passphrase).map_err(|e| ControlError::Invalid(e.to_string()))
}

/// What restoring the backup `data` would do.
pub(super) async fn inspect(
    shared: &Shared,
    data: Vec<u8>,
    passphrase: String,
) -> Result<BackupPreview, ControlError> {
    let config = config_file(shared)?;
    let models = shared.data_dir.join("models");
    tokio::task::spawn_blocking(move || {
        let b = opened(&data, &passphrase)?;
        Ok(preview_dto(backup::preview(&config, &b, &models)))
    })
    .await
    .map_err(blocking_failed)?
}

/// Writes back the files `files` of the backup `data`, and when `motion`
/// what it keeps of the database (detection settings, video wall,
/// journeys); used from the next start.
pub(super) async fn restore(
    shared: &Shared,
    data: Vec<u8>,
    passphrase: String,
    files: Vec<String>,
    motion: bool,
) -> Result<BackupRestored, ControlError> {
    let config = config_file(shared)?;
    let models = shared.data_dir.join("models");
    if motion && shared.database.is_none() {
        return Err(ControlError::Invalid(
            "pas de base de données : les réglages de détection ne peuvent pas être restaurés"
                .to_owned(),
        ));
    }
    let (written, settings) = tokio::task::spawn_blocking(move || {
        let b = opened(&data, &passphrase)?;
        let written =
            backup::restore(&config, &b, &files, &models).map_err(ControlError::Invalid)?;
        Ok::<_, ControlError>((written, b))
    })
    .await
    .map_err(blocking_failed)??;
    let backup::Backup {
        motion: settings,
        wall,
        journeys,
        people,
        ..
    } = settings;
    let mut restored = 0;
    let mut wall_restored = false;
    let mut journeys_restored = 0;
    let mut people_restored = 0;
    if motion && let Some(db) = &shared.database {
        if let Some(json) = wall.filter(|j| serde_json::from_str::<serde_json::Value>(j).is_ok()) {
            db.set_wall_settings(&json)
                .await
                .map_err(|e| ControlError::Internal(format!("réglages du mur : {e}")))?;
            wall_restored = true;
        }
        if let Some(json) = journeys {
            match serde_json::from_str::<rustnvr_core::journey::JourneySettings>(&json) {
                Ok(s) => {
                    db.set_journey_settings(&json)
                        .await
                        .map_err(|e| ControlError::Internal(format!("trajets : {e}")))?;
                    journeys_restored = s.links.len();
                }
                Err(e) => warn!(error = %e, "journeys of the backup are invalid: skipped"),
            }
        }
    }
    if motion && let Some(db) = &shared.database {
        for (camera, s) in settings {
            let Ok(id) = CameraId::new(&camera) else {
                continue;
            };
            if !s.problems().is_empty() {
                warn!(%camera, "detection settings of the backup are invalid: skipped");
                continue;
            }
            db.set_motion_settings(&id, &s)
                .await
                .map_err(|e| ControlError::Internal(format!("réglages de détection : {e}")))?;
            restored += 1;
        }
    }
    // Enrolled people: recreate those whose name is not already enrolled
    // (additive and idempotent, so restoring twice does not duplicate them).
    if motion && let (Some(people), Some(db)) = (people, &shared.database) {
        let root = {
            shared
                .captures_root
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|(root, _)| root.clone())
        };
        let existing: std::collections::HashSet<String> = db
            .people()
            .await
            .map_err(|e| ControlError::Internal(format!("personnes : {e}")))?
            .into_iter()
            .map(|p| p.name)
            .collect();
        for person in people {
            if existing.contains(&person.name) {
                continue;
            }
            let created = db
                .create_person(&person.name, person.created_ms)
                .await
                .map_err(|e| ControlError::Internal(format!("personne : {e}")))?;
            for face in person.faces {
                // An SFace embedding is 128 floats: skip anything else, so a
                // tampered or truncated backup cannot plant a bad reference.
                if face.embedding.len() != FACE_EMBEDDING_LEN {
                    warn!(
                        person = %person.name,
                        len = face.embedding.len(),
                        "backup restore: skipping a face with an unexpected embedding length"
                    );
                    continue;
                }
                // Write the thumbnail back, if we have both a root and bytes.
                let thumbnail = match (&root, decode_thumb(&face.thumbnail_b64)) {
                    (Some(r), Some(bytes)) => crate::faces_store::write(r, &bytes, face.at_ms)
                        .unwrap_or_else(|_| String::new()),
                    _ => String::new(),
                };
                let _ = db
                    .add_face(
                        created.id,
                        &face.embedding,
                        &thumbnail,
                        &face.camera,
                        &face.day,
                        &face.file,
                        face.at_ms,
                        created.created_ms,
                    )
                    .await
                    .map_err(|e| ControlError::Internal(format!("visage : {e}")))?;
            }
            people_restored += 1;
        }
    }
    warn!(
        files = ?written,
        detection_settings = restored,
        wall = wall_restored,
        journey_links = journeys_restored,
        people = people_restored,
        "configuration backup restored: restart RustNVR to use it"
    );
    Ok(BackupRestored {
        files: written,
        motion: restored,
        wall: wall_restored,
        journeys: journeys_restored,
        restart_needed: true,
    })
}
