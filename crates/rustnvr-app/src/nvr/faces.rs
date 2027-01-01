//! Scan of kept pictures for faces, over a period, to try the face
//! recognition on real cameras (issue #47, see docs/CONCEPTION_VISAGES.md).
//!
//! It reads the pictures already kept under [`crate::captures`] for a camera
//! and a time range, finds every face (YuNet) and its embedding (SFace), and
//! **groups** the faces that look alike (greedy by cosine similarity). The
//! interface then shows each group so the maintainer can name it. This never
//! touches recording and runs off the async runtime (`spawn_blocking`).

use super::Shared;
use crate::captures::{self, Capture};
use rustnvr_ai::faces::{self, FaceEngine};
use rustnvr_api::{ControlError, FaceScanRequest, FaceScanResult};
use rustnvr_core::{CameraId, NvrEvent};
use std::path::{Path, PathBuf};

/// Model file names in the models directory, as the catalogue names them
/// (`rustnvr_ai::models::FACE_MODELS`): downloaded from Paramètres → IA like
/// YOLOX. Kept in step with the catalogue by `models_exist`.
const DETECTOR_FILE: &str = "yunet.onnx";
const RECOGNIZER_FILE: &str = "sface.onnx";

/// Most pictures read in one scan, so it cannot run away.
pub const MAX_PICTURES: usize = 2000;
/// Most faces kept in one scan.
pub const MAX_FACES: usize = 5000;

/// One face found during a scan: where its picture is (to show it) and its
/// embedding (to group and later recognize it).
#[derive(Clone, Debug)]
pub struct ScannedFace {
    /// Camera the picture is from.
    pub camera: String,
    /// `YYYY-MM-DD` (UTC) folder of the picture.
    pub day: String,
    /// File name of the kept picture (served by `/ai/captures/{camera}/{day}/{file}`).
    pub file: String,
    /// When the picture was taken, ms since the Unix epoch.
    pub at_ms: i64,
    /// Face box as fractions of the picture, `[x0, y0, x1, y1]`.
    pub bbox: [f32; 4],
    /// Detection confidence, 0..=1.
    pub score: f32,
    /// L2-normalized embedding (128-D).
    pub embedding: Vec<f32>,
}

/// A group of faces that look like the same person.
#[derive(Clone, Debug)]
pub struct FaceGroup {
    /// The faces in the group, the most confident first.
    pub faces: Vec<ScannedFace>,
}

impl FaceGroup {
    /// The face to show for the group: the biggest, most confident one.
    #[must_use]
    pub fn representative(&self) -> &ScannedFace {
        self.faces
            .iter()
            .max_by(|a, b| {
                let area = |f: &ScannedFace| (f.bbox[2] - f.bbox[0]) * (f.bbox[3] - f.bbox[1]);
                (area(a) * a.score).total_cmp(&(area(b) * b.score))
            })
            .unwrap_or(&self.faces[0])
    }
}

/// What a face scan found.
#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    /// Pictures looked at.
    pub pictures: usize,
    /// Faces found in all.
    pub faces: usize,
    /// The groups, the largest first.
    pub groups: Vec<FaceGroup>,
    /// True when the scan stopped at [`MAX_PICTURES`] or [`MAX_FACES`].
    pub truncated: bool,
}

/// How a scan filters and groups the faces it finds. `None` fields fall back
/// to the library defaults.
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    /// Cosine similarity at or above which two faces are the same person.
    pub similarity: f32,
    /// Minimum detection confidence to keep a face.
    pub min_score: f32,
    /// Minimum face side as a fraction of the picture's shorter side.
    pub min_face: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            similarity: faces::SAME_PERSON_COSINE,
            min_score: faces::SCORE_THRESHOLD,
            min_face: faces::MIN_FACE_FRACTION,
        }
    }
}

/// Finds and groups the faces in the kept pictures of `camera` (all cameras
/// when `None`) between `from_ms` and `to_ms`, using the models at
/// `detector`/`recognizer` and the filters in `tuning`. Blocking: call it with
/// `spawn_blocking`.
///
/// Faces are grouped by **single link** (connected components of the graph
/// whose edges join faces whose direct cosine similarity reaches the
/// threshold): there is no drifting centroid, so a varied face no longer pulls
/// everything into one bucket, and one person seen from several angles stays
/// together through the in-between views.
pub fn scan(
    root: &Path,
    camera: Option<&str>,
    from_ms: i64,
    to_ms: i64,
    detector: &Path,
    recognizer: &Path,
    tuning: Tuning,
) -> Result<ScanResult, ControlError> {
    if to_ms <= from_ms {
        return Err(ControlError::Invalid(
            "`to_ms` must be after `from_ms`".to_owned(),
        ));
    }
    if let Some(c) = camera {
        CameraId::new(c).map_err(|e| ControlError::Invalid(e.to_string()))?;
    }
    let engine = FaceEngine::load(detector, recognizer)
        .map_err(|e| ControlError::Internal(format!("face models: {e}")))?;

    let mut result = ScanResult::default();
    let mut faces_found: Vec<ScannedFace> = Vec::new();

    // Days are returned most recent first; a day is `camera` + `YYYY-MM-DD`.
    for day in captures::days(root) {
        if let Some(c) = camera
            && day.camera != c
        {
            continue;
        }
        let Ok(list) = captures::list(root, &day.camera, &day.day) else {
            continue;
        };
        for (file, capture) in list {
            if !in_range(&capture, from_ms, to_ms) {
                continue;
            }
            if result.pictures >= MAX_PICTURES || faces_found.len() >= MAX_FACES {
                result.truncated = true;
                finish(&mut result, faces_found, tuning.similarity);
                return Ok(result);
            }
            let Ok(jpeg) = captures::read(root, &day.camera, &day.day, &file) else {
                continue;
            };
            result.pictures += 1;
            let found = match engine.faces_blocking_tuned(&jpeg, tuning.min_score, tuning.min_face)
            {
                Ok(f) => f,
                Err(_) => continue, // an unreadable picture must not stop the scan
            };
            for face in found {
                if faces_found.len() >= MAX_FACES {
                    result.truncated = true;
                    break;
                }
                faces_found.push(ScannedFace {
                    camera: day.camera.clone(),
                    day: day.day.clone(),
                    file: file.clone(),
                    at_ms: capture.at_ms,
                    bbox: face.bbox,
                    score: face.score,
                    embedding: face.embedding,
                });
            }
        }
    }
    finish(&mut result, faces_found, tuning.similarity);
    Ok(result)
}

/// Whether a kept picture falls in `[from_ms, to_ms)`.
fn in_range(capture: &Capture, from_ms: i64, to_ms: i64) -> bool {
    capture.at_ms >= from_ms && capture.at_ms < to_ms
}

/// Groups `faces` by single link at `threshold` and fills `result`: each group
/// is a connected component of the graph that joins two faces when their cosine
/// similarity reaches the threshold. Faces inside a group are sorted most
/// confident first, and the groups largest first.
fn finish(result: &mut ScanResult, faces_found: Vec<ScannedFace>, threshold: f32) {
    result.faces = faces_found.len();
    let parent = link_components(&faces_found, threshold);

    // Gather the faces of each component, keyed by its root.
    let mut by_root: std::collections::HashMap<usize, Vec<ScannedFace>> =
        std::collections::HashMap::new();
    for (i, face) in faces_found.into_iter().enumerate() {
        by_root.entry(find_root(&parent, i)).or_default().push(face);
    }

    let mut groups: Vec<FaceGroup> = by_root
        .into_values()
        .map(|mut faces| {
            faces.sort_by(|a, b| b.score.total_cmp(&a.score));
            FaceGroup { faces }
        })
        .collect();
    groups.sort_by_key(|g| std::cmp::Reverse(g.faces.len()));
    result.groups = groups;
}

/// Union-find parents after joining every pair of faces whose cosine
/// similarity reaches `threshold` (single-link clustering). O(n²) in the
/// number of faces, bounded by [`MAX_FACES`].
fn link_components(faces: &[ScannedFace], threshold: f32) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..faces.len()).collect();
    for i in 0..faces.len() {
        for j in (i + 1)..faces.len() {
            if faces::cosine(&faces[i].embedding, &faces[j].embedding) >= threshold {
                union(&mut parent, i, j);
            }
        }
    }
    parent
}

/// The representative of `i` in the union-find (no compression; the cost is
/// dominated by the O(n²) similarity comparisons, not the chain walk).
fn find_root(parent: &[usize], mut i: usize) -> usize {
    while parent[i] != i {
        i = parent[i];
    }
    i
}

/// Joins the sets of `a` and `b`.
fn union(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (find_root(parent, a), find_root(parent, b));
    if ra != rb {
        parent[rb] = ra;
    }
}

/// The root of the kept pictures, once the storage has been checked.
fn captures_root(shared: &Shared) -> Result<PathBuf, ControlError> {
    shared
        .captures_root
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|(root, _)| root.clone())
        .ok_or_else(|| {
            ControlError::Invalid(
                "stockage pas encore vérifié : réessayez dans quelques secondes".to_owned(),
            )
        })
}

/// Current time in milliseconds since the Unix epoch, for the default `to_ms`.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(i64::MAX, |d| {
            i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Runs a face scan from an API request: resolves the period and the model
/// files, scans off the async runtime, and builds the API result.
pub(super) async fn scan_request(
    shared: &Shared,
    request: FaceScanRequest,
) -> Result<FaceScanResult, ControlError> {
    let root = captures_root(shared)?;
    let (detector, recognizer) = model_paths(shared)?;
    let from_ms = request.from_ms.unwrap_or(0);
    let to_ms = request.to_ms.unwrap_or_else(now_ms);
    let camera = request.camera.filter(|c| !c.is_empty());
    let default = Tuning::default();
    let tuning = Tuning {
        similarity: request
            .similarity
            .map_or(default.similarity, |v| v.clamp(0.1, 0.95)),
        min_score: request
            .min_score
            .map_or(default.min_score, |v| v.clamp(0.3, 0.95)),
        min_face: request
            .min_face
            .map_or(default.min_face, |v| v.clamp(0.0, 0.5)),
    };

    let result = tokio::task::spawn_blocking(move || {
        scan(
            &root,
            camera.as_deref(),
            from_ms,
            to_ms,
            &detector,
            &recognizer,
            tuning,
        )
    })
    .await
    .map_err(|_| ControlError::Internal("scan interrompu".to_owned()))??;

    Ok(to_dto(result))
}

/// The two model paths in the data directory, checked to be present.
fn model_paths(shared: &Shared) -> Result<(PathBuf, PathBuf), ControlError> {
    let models = shared.data_dir.join("models");
    let detector = models.join(DETECTOR_FILE);
    let recognizer = models.join(RECOGNIZER_FILE);
    if !detector.is_file() || !recognizer.is_file() {
        return Err(ControlError::Invalid(
            "modèles de visages absents : téléchargez-les dans Paramètres → Intelligence artificielle"
                .to_owned(),
        ));
    }
    Ok((detector, recognizer))
}

/// The database, or an error the API turns into 503.
fn database(shared: &Shared) -> Result<&rustnvr_storage::Database, ControlError> {
    shared
        .database
        .as_ref()
        .ok_or_else(|| ControlError::Invalid("base de données indisponible".to_owned()))
}

/// Milliseconds since the Unix epoch as an API person.
fn person_dto(p: rustnvr_storage::FacePerson) -> rustnvr_api::Person {
    rustnvr_api::Person {
        id: p.id,
        name: p.name,
        created_ms: p.created_ms,
        faces: p.faces,
        // The thumbnail is served by face id. `people()` gives the id of one of
        // the person's own faces (their most recent); use it so each person
        // shows their own picture, not whatever face happens to share the
        // person's id.
        thumbnail: p.thumbnail_face.map(|id| format!("{id}")),
    }
}

/// The enrolled people, newest first.
pub(super) async fn people(shared: &Shared) -> Result<Vec<rustnvr_api::Person>, ControlError> {
    let db = database(shared)?;
    let people = db
        .people()
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    Ok(people.into_iter().map(person_dto).collect())
}

/// The reference faces of a person.
pub(super) async fn person_faces(
    shared: &Shared,
    id: i64,
) -> Result<Vec<rustnvr_api::PersonFace>, ControlError> {
    let db = database(shared)?;
    let faces = db
        .person_faces(id)
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    Ok(faces
        .into_iter()
        .map(|f| rustnvr_api::PersonFace {
            id: f.id,
            thumbnail: format!("{}", f.id),
            camera: f.camera,
            day: f.day,
            file: f.file,
            at_ms: f.at_ms,
        })
        .collect())
}

/// Corrects the recognized person of event `id`: clears the label
/// (`person` `None`) or sets it to an existing person (`Some(name)`). When
/// `enroll`, the face would also be learned under the person — not yet
/// supported from an event (the Faces page does the enrolment, with the face
/// cut from its picture), so it is refused with a clear message.
pub(super) async fn set_event_person(
    shared: &Shared,
    id: i64,
    person: Option<String>,
    enroll: bool,
) -> Result<(), ControlError> {
    let db = database(shared)?;
    // Setting a name: the person must exist (so filters and sensors stay
    // consistent with the enrolled people).
    if let Some(name) = person.as_deref() {
        let known = db
            .people()
            .await
            .map_err(|e| ControlError::Internal(e.to_string()))?
            .into_iter()
            .any(|p| p.name == name);
        if !known {
            return Err(ControlError::NotFound(format!(
                "personne « {name} » inconnue"
            )));
        }
        if enroll {
            return Err(ControlError::Invalid(
                "pour apprendre ce visage, passez par la page Visages".to_owned(),
            ));
        }
    }
    // `None` score when clearing; keep a neutral score for a manual label.
    let score = person.as_ref().map(|_| 1.0_f32);
    db.set_person(id, person.as_deref(), score)
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    Ok(())
}

/// Renames a person (404 if none).
pub(super) async fn rename_person(
    shared: &Shared,
    id: i64,
    name: String,
) -> Result<(), ControlError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ControlError::Invalid("nom vide".to_owned()));
    }
    let db = database(shared)?;
    let ok = db
        .rename_person(id, name)
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    ok.then_some(())
        .ok_or_else(|| ControlError::NotFound("personne inconnue".to_owned()))?;
    // The sensor's name follows the person's name.
    announce_faces_changed(shared);
    Ok(())
}

/// Tells MQTT the enrolled people changed, so it re-announces or removes the
/// per-person face sensors (Home Assistant discovery).
fn announce_faces_changed(shared: &Shared) {
    let _ = shared.engine.events.send(NvrEvent::FacesChanged);
}

/// Deletes a person and their faces, with the thumbnail files; with
/// `forget_events`, their name on the past events too.
pub(super) async fn delete_person(
    shared: &Shared,
    id: i64,
    forget_events: bool,
) -> Result<rustnvr_api::FaceRemoval, ControlError> {
    let db = database(shared)?;
    let events_cleared = db
        .delete_person(id, forget_events)
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    let thumbnails_left = purge_thumbnails(shared).await;
    shared.faces_live.rebuild(shared).await;
    announce_faces_changed(shared);
    Ok(rustnvr_api::FaceRemoval {
        events_cleared,
        thumbnails_left,
    })
}

/// Deletes the thumbnail files of the faces removed; returns how many are
/// left (storage unreachable, or refusing), tried again at the next storage
/// check.
pub(super) async fn purge_thumbnails(shared: &Shared) -> usize {
    let Some(db) = &shared.database else {
        return 0;
    };
    let thumbs = match db.thumbnails_to_delete().await {
        Ok(t) if t.is_empty() => return 0,
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(error = %e, "cannot list the face thumbnails to delete");
            return 0;
        }
    };
    let count = thumbs.len();
    // Where they were written: the default destination. While it does not
    // answer, `captures_root` is another one, where nothing would be found.
    let default = shared.general().default_destination;
    let (home, _) = shared
        .state
        .lock()
        .await
        .storage
        .captures(&default, |_| true);
    if captures_root(shared).ok().as_ref() != Some(&home) {
        tracing::warn!(
            count,
            "face thumbnails not deleted yet: storage unreachable"
        );
        return count;
    }
    let deleted = tokio::task::spawn_blocking(move || {
        thumbs
            .into_iter()
            .filter(|rel| match crate::faces_store::delete(&home, rel) {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!(error = %e, "cannot delete a face thumbnail");
                    false
                }
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    for rel in &deleted {
        if let Err(e) = db.thumbnail_deleted(rel).await {
            tracing::warn!(error = %e, "cannot record a deleted face thumbnail");
        }
    }
    count - deleted.len()
}

/// Removes one reference face, with its thumbnail file.
pub(super) async fn delete_face(
    shared: &Shared,
    id: i64,
) -> Result<rustnvr_api::FaceRemoval, ControlError> {
    let db = database(shared)?;
    db.delete_face(id)
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    let thumbnails_left = purge_thumbnails(shared).await;
    shared.faces_live.rebuild(shared).await;
    announce_faces_changed(shared);
    Ok(rustnvr_api::FaceRemoval {
        events_cleared: 0,
        thumbnails_left,
    })
}

/// The JPEG bytes of a reference face's thumbnail (404 if none).
pub(super) async fn face_thumbnail(shared: &Shared, id: i64) -> Result<Vec<u8>, ControlError> {
    let db = database(shared)?;
    let faces = db
        .all_faces()
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    let rel = faces
        .into_iter()
        .find(|f| f.id == id)
        .map(|f| f.thumbnail)
        .ok_or_else(|| ControlError::NotFound("visage inconnu".to_owned()))?;
    let root = captures_root(shared)?;
    tokio::task::spawn_blocking(move || crate::faces_store::read(&root, &rel))
        .await
        .map_err(|_| ControlError::Internal("lecture interrompue".to_owned()))?
        .map_err(|e| ControlError::Internal(e.to_string()))
}

/// Overlap (IoU) of two boxes given as `[x0, y0, x1, y1]`.
fn box_iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let ix0 = a[0].max(b[0]);
    let iy0 = a[1].max(b[1]);
    let ix1 = a[2].min(b[2]);
    let iy1 = a[3].min(b[3]);
    let iw = (ix1 - ix0).max(0.0);
    let ih = (iy1 - iy0).max(0.0);
    let inter = iw * ih;
    let area = |x: [f32; 4]| ((x[2] - x[0]) * (x[3] - x[1])).max(0.0);
    let union = area(a) + area(b) - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// Enrolls the requested faces under a new or existing person. Re-reads each
/// source picture, re-detects the face at `bbox`, cuts a thumbnail and stores
/// the embedding. A face the detector no longer finds is skipped.
pub(super) async fn enroll(
    shared: &Shared,
    request: rustnvr_api::EnrollRequest,
) -> Result<rustnvr_api::Enrolled, ControlError> {
    if request.faces.is_empty() {
        return Err(ControlError::Invalid("aucun visage à apprendre".to_owned()));
    }
    let root = captures_root(shared)?;
    let (detector, recognizer) = model_paths(shared)?;
    let db = database(shared)?;
    let now = now_ms();

    // The person: existing or new.
    let person_id = match request.person {
        Some(id) => id,
        None => {
            let name = request.name.as_deref().map(str::trim).unwrap_or("");
            if name.is_empty() {
                return Err(ControlError::Invalid("nom vide".to_owned()));
            }
            db.create_person(name, now)
                .await
                .map_err(|e| ControlError::Internal(e.to_string()))?
                .id
        }
    };

    // Compute embeddings and thumbnails off the runtime, then store.
    let faces = request.faces.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        prepare_enrolment(&root, &detector, &recognizer, &faces, now)
    })
    .await
    .map_err(|_| ControlError::Internal("enrôlement interrompu".to_owned()))??;

    let mut face_ids = Vec::new();
    for pf in prepared {
        match db
            .add_face(
                person_id,
                &pf.embedding,
                &pf.thumbnail,
                &pf.camera,
                &pf.day,
                &pf.file,
                pf.at_ms,
                now,
            )
            .await
            .map_err(|e| ControlError::Internal(e.to_string()))?
        {
            Some(id) => face_ids.push(id),
            None => {
                // The person vanished (deleted meanwhile): clean the orphan file.
                if let Ok(r) = captures_root(shared) {
                    let _ = crate::faces_store::delete(&r, &pf.thumbnail);
                }
                return Err(ControlError::NotFound("personne inconnue".to_owned()));
            }
        }
    }

    // Return the person with its new count, and the ids of the faces added (so
    // the interface can undo a wrong assignment).
    let person = db
        .people()
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?
        .into_iter()
        .find(|p| p.id == person_id)
        .map(person_dto)
        .ok_or_else(|| ControlError::NotFound("personne inconnue".to_owned()))?;
    // A new reference face changes who live recognition can match.
    shared.faces_live.rebuild(shared).await;
    announce_faces_changed(shared);
    Ok(rustnvr_api::Enrolled {
        person,
        added: face_ids.len(),
        face_ids,
    })
}

/// A face ready to store: embedding and the written thumbnail path.
struct PreparedFace {
    embedding: Vec<f32>,
    thumbnail: String,
    camera: String,
    day: String,
    file: String,
    at_ms: i64,
}

/// Blocking: loads the models once, and for each requested face re-detects it
/// in its source picture, picks the best overlap, cuts a thumbnail and keeps
/// its embedding. Faces not found again are skipped.
fn prepare_enrolment(
    root: &Path,
    detector: &Path,
    recognizer: &Path,
    faces: &[rustnvr_api::ScannedFace],
    now_ms: i64,
) -> Result<Vec<PreparedFace>, ControlError> {
    let engine = FaceEngine::load(detector, recognizer)
        .map_err(|e| ControlError::Internal(format!("face models: {e}")))?;
    let mut out = Vec::new();
    for f in faces {
        let Ok(jpeg) = captures::read(root, &f.camera, &f.day, &f.file) else {
            continue;
        };
        let Ok(found) = engine.faces_blocking(&jpeg) else {
            continue;
        };
        // The face at the requested box (best overlap, at least a little).
        let Some(best) = found
            .into_iter()
            .map(|d| (box_iou(d.bbox, f.bbox), d))
            .filter(|(iou, _)| *iou >= 0.3)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, d)| d)
        else {
            continue;
        };
        let Ok(thumb) = rustnvr_ai::faces::crop_face_jpeg(&jpeg, best.bbox, 0.3, 160) else {
            continue;
        };
        let Ok(rel) = crate::faces_store::write(root, &thumb, now_ms) else {
            continue;
        };
        out.push(PreparedFace {
            embedding: best.embedding,
            thumbnail: rel,
            camera: f.camera.clone(),
            day: f.day.clone(),
            file: f.file.clone(),
            at_ms: f.at_ms,
        });
    }
    Ok(out)
}

/// Converts the internal scan result to the API DTO.
fn to_dto(result: ScanResult) -> FaceScanResult {
    let dto_face = |f: &ScannedFace| rustnvr_api::ScannedFace {
        camera: f.camera.clone(),
        day: f.day.clone(),
        file: f.file.clone(),
        at_ms: f.at_ms,
        bbox: f.bbox,
        score: f.score,
    };
    FaceScanResult {
        pictures: result.pictures,
        faces: result.faces,
        truncated: result.truncated,
        groups: result
            .groups
            .iter()
            .map(|g| rustnvr_api::FaceGroup {
                representative: dto_face(g.representative()),
                faces: g.faces.iter().map(dto_face).collect(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(id: &str, embedding: Vec<f32>) -> ScannedFace {
        // Normalize, as the real pipeline does.
        let norm = embedding
            .iter()
            .map(|x| x * x)
            .sum::<f32>()
            .sqrt()
            .max(f32::EPSILON);
        ScannedFace {
            camera: "cam".into(),
            day: "2027-01-01".into(),
            file: format!("{id}.jpg"),
            at_ms: 0,
            bbox: [0.0, 0.0, 0.5, 0.5],
            score: 0.9,
            embedding: embedding.iter().map(|x| x / norm).collect(),
        }
    }

    #[test]
    fn groups_alike_faces_and_separates_others() {
        // Two faces pointing almost the same way, and one pointing elsewhere.
        let faces = vec![
            face("a1", vec![1.0, 0.1, 0.0]),
            face("a2", vec![0.98, 0.2, 0.05]),
            face("b1", vec![0.0, 0.1, 1.0]),
        ];
        let mut result = ScanResult::default();
        finish(&mut result, faces, faces::SAME_PERSON_COSINE);
        assert_eq!(result.groups.len(), 2);
        assert_eq!(result.groups[0].faces.len(), 2); // largest first
    }

    #[test]
    fn single_link_chains_through_an_in_between_face() {
        // a and c are not similar enough directly, but b links them: one group.
        let a = face("a", vec![1.0, 0.0, 0.0]);
        let b = face("b", vec![0.7, 0.7, 0.0]);
        let c = face("c", vec![0.0, 1.0, 0.0]);
        // Direct a·c is 0 (orthogonal); a·b and b·c are ~0.7, above the default.
        let mut result = ScanResult::default();
        finish(&mut result, vec![a, b, c], faces::SAME_PERSON_COSINE);
        assert_eq!(result.groups.len(), 1);
        assert_eq!(result.groups[0].faces.len(), 3);
    }

    #[test]
    fn representative_is_the_biggest() {
        let mut small = face("s", vec![1.0, 0.0, 0.0]);
        small.bbox = [0.0, 0.0, 0.1, 0.1];
        let mut big = face("b", vec![1.0, 0.0, 0.0]);
        big.bbox = [0.0, 0.0, 0.6, 0.6];
        let group = FaceGroup {
            faces: vec![small, big],
        };
        assert_eq!(group.representative().file, "b.jpg");
    }
}
