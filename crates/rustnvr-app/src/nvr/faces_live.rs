//! Live face recognition on event pictures (issue #47, step 4d; design in
//! docs/CONCEPTION_VISAGES.md §10).
//!
//! When object recognition finds a **person** on an event picture, and live
//! face recognition is on (`[ai].faces`), this runs YuNet + SFace on the same
//! picture, compares every face to the enrolled people (nearest reference
//! face), and labels the event with the best match seen so far. It decides
//! over several pictures by keeping, per event, the **highest-scoring** match
//! (a larger, clearer face usually scores higher), so a single bad frame does
//! not win. It never touches recording and runs off the async runtime.

#![allow(unused_imports)]
use super::Shared;
#[cfg(feature = "onnx")]
use rustnvr_ai::faces::{FaceEngine, FaceIndex, IndexedPerson, Recognition, RecognitionThresholds};
use std::collections::HashMap;
use std::sync::Arc;
use tracing::{debug, info, warn};

/// The models and enrolled people held ready for live recognition.
#[cfg(feature = "onnx")]
struct Runtime {
    /// The loaded YuNet + SFace models (loading costs a few hundred ms, so it
    /// is done once, not per picture).
    engine: Arc<FaceEngine>,
    /// The enrolled people and their reference embeddings.
    index: FaceIndex,
    /// The decision thresholds.
    thresholds: RecognitionThresholds,
}

/// Live face recognition, rebuilt when the settings or the enrolment change.
/// Empty (`None`) when off, when the models are missing, or when nobody is
/// enrolled: recognition is then a no-op.
#[derive(Default)]
pub(super) struct FacesLive {
    #[cfg(feature = "onnx")]
    runtime: std::sync::RwLock<Option<Runtime>>,
    /// Vote accumulated per ongoing event, pruned when the event concludes.
    #[cfg(feature = "onnx")]
    best: std::sync::Mutex<HashMap<i64, Vote>>,
}

/// What live recognition has decided for one ongoing event so far: the best
/// known match (if any), and whether an unknown face was ever seen.
#[cfg(feature = "onnx")]
#[derive(Clone, Default)]
struct Vote {
    /// The best known match: `(ranking weight, raw cosine, person id, name)`.
    /// The weight (cosine nudged up a little for a larger face) only decides
    /// which face across frames wins; the raw cosine is what is stored and
    /// reported, so the score keeps its documented meaning (a cosine, 0..=1).
    known: Option<(f32, f32, i64, String)>,
    /// Whether at least one clearly-unknown face was seen.
    unknown: bool,
}

/// The conclusion of an event's face vote, handed to MQTT and webhooks.
pub(super) struct FaceVerdict {
    /// Recognized person's id, or `None` for an unknown face.
    pub person: Option<i64>,
    /// Recognized person's name, or `None` for an unknown face.
    pub name: Option<String>,
    /// Best cosine similarity of the match (0..=1).
    pub score: f32,
}

#[cfg(feature = "onnx")]
impl FacesLive {
    /// Whether live recognition is armed (on, models present, people enrolled).
    pub(super) fn is_on(&self) -> bool {
        self.runtime
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// Rebuilds the runtime from the current settings and enrolment. Call it
    /// when `[ai].faces` changes, when the models are downloaded, and after any
    /// enrolment change. Off, missing models or nobody enrolled → disarmed.
    pub(super) async fn rebuild(&self, shared: &Shared) {
        let on = shared
            .ai_settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .faces;
        let runtime = if on {
            match build(shared).await {
                Ok(Some(r)) => {
                    info!(
                        people = r.index.people_count(),
                        faces = r.index.face_count(),
                        "live face recognition armed"
                    );
                    Some(r)
                }
                Ok(None) => {
                    info!("live face recognition off (models missing or nobody enrolled)");
                    None
                }
                Err(e) => {
                    warn!(error = %e, "cannot arm live face recognition");
                    None
                }
            }
        } else {
            info!("live face recognition disabled in the settings");
            None
        };
        *self.runtime.write().unwrap_or_else(|e| e.into_inner()) = runtime;
        // A rebuild starts from a clean slate: old votes no longer apply.
        self.best.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Drops an event's vote without a verdict: for an event deleted because
    /// nothing was recognized in it (no `Face` event, but the vote must still
    /// leave the map, which would otherwise grow by one for every such event
    /// that happened to have a face on a frame).
    pub(super) fn discard(&self, event_id: i64) {
        self.best
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&event_id);
    }

    /// Concludes the vote of an event that just ended: removes it (so the id
    /// can be reused and the map does not grow) and returns the verdict —
    /// `Some` with a person for a known match, `Some` with no person when only
    /// an unknown face was seen, `None` when no face was recognized at all.
    pub(super) fn conclude(&self, event_id: i64) -> Option<FaceVerdict> {
        let vote = self
            .best
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&event_id)?;
        match vote.known {
            Some((_, score, id, name)) => Some(FaceVerdict {
                person: Some(id),
                name: Some(name),
                score: score.clamp(0.0, 1.0),
            }),
            None if vote.unknown => Some(FaceVerdict {
                person: None,
                name: None,
                score: 0.0,
            }),
            None => None,
        }
    }

    /// Recognizes the faces on one event picture and, if a known person beats
    /// the best score stored for this event, labels the event with the name.
    /// Does nothing when disarmed. Never fails the caller: problems are logged.
    pub(super) async fn recognize_on(&self, shared: &Shared, event_id: i64, jpeg: &[u8]) {
        // Snapshot the runtime (cheap Arc clone of the engine, clone of the
        // small index) so the lock is not held across the blocking work.
        let (engine, index, thresholds) = {
            let guard = self.runtime.read().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some(r) => (r.engine.clone(), r.index.clone(), r.thresholds),
                None => return,
            }
        };
        if index.is_empty() {
            return;
        }
        let bytes = jpeg.to_vec();
        let found = tokio::task::spawn_blocking(move || engine.faces_blocking(&bytes)).await;
        let faces = match found {
            Ok(Ok(faces)) => faces,
            Ok(Err(e)) => {
                debug!(id = event_id, error = %e, "live face recognition failed on a picture");
                return;
            }
            Err(_) => return, // the blocking task was cancelled
        };
        if faces.is_empty() {
            debug!(
                id = event_id,
                "live face recognition: no face on the picture"
            );
            return;
        }
        // The best known match across the faces of this picture. A bigger face
        // (more of the picture) is weighted up a little, so a large clear face
        // is preferred to a small one at an equal raw score.
        let mut best: Option<(f32, f32, i64, String)> = None;
        let mut any_unknown = false;
        for face in &faces {
            match index.recognize(&face.embedding, thresholds) {
                Recognition::Known { id, name, score } => {
                    let area = ((face.bbox[2] - face.bbox[0]) * (face.bbox[3] - face.bbox[1]))
                        .clamp(0.0, 1.0);
                    let weighted = score * (1.0 + 0.1 * area);
                    if best.as_ref().is_none_or(|(w, _, _, _)| weighted > *w) {
                        best = Some((weighted, score, id, name));
                    }
                }
                Recognition::Unknown { .. } => any_unknown = true,
                Recognition::Uncertain { .. } => {}
            }
        }
        // Record an unknown sighting on the event's vote (does not override a
        // known match; a known match on another frame still wins).
        if any_unknown {
            self.best
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(event_id)
                .or_default()
                .unknown = true;
        }
        let Some((weight, raw, id, name)) = best else {
            debug!(
                id = event_id,
                faces = faces.len(),
                unknown = any_unknown,
                "live face recognition: no known person on the picture"
            );
            return;
        };
        // Keep it only if its ranking weight beats what this event carries.
        let improved = {
            let mut map = self.best.lock().unwrap_or_else(|e| e.into_inner());
            let vote = map.entry(event_id).or_default();
            match &vote.known {
                Some((prev, _, _, prev_name)) if *prev >= weight && prev_name == &name => false,
                _ => {
                    vote.known = Some((weight, raw, id, name.clone()));
                    true
                }
            }
        };
        if !improved {
            return;
        }
        if let Some(db) = shared.database.as_ref() {
            if let Err(e) = db
                .set_person(event_id, Some(&name), Some(raw.clamp(0.0, 1.0)))
                .await
            {
                warn!(id = event_id, error = %e, "cannot store the recognized person");
            } else {
                info!(id = event_id, person = %name, score = raw, "event labelled with a recognized person");
            }
        }
    }
}

/// Without the built-in recognition (`onnx` feature off), live recognition is
/// simply never available: every method is a no-op.
#[cfg(not(feature = "onnx"))]
impl FacesLive {
    pub(super) fn is_on(&self) -> bool {
        false
    }
    pub(super) async fn rebuild(&self, _shared: &Shared) {}
    pub(super) fn discard(&self, _event_id: i64) {}
    pub(super) fn conclude(&self, _event_id: i64) -> Option<FaceVerdict> {
        None
    }
    pub(super) async fn recognize_on(&self, _shared: &Shared, _event_id: i64, _jpeg: &[u8]) {}
}

/// Builds the runtime if the models are present and at least one person is
/// enrolled; `Ok(None)` when it cannot be armed (not an error).
#[cfg(feature = "onnx")]
async fn build(shared: &Shared) -> Result<Option<Runtime>, String> {
    let Some(db) = shared.database.as_ref() else {
        return Ok(None);
    };
    let models = shared.data_dir.join("models");
    let detector = models.join("yunet.onnx");
    let recognizer = models.join("sface.onnx");
    if !detector.is_file() || !recognizer.is_file() {
        return Ok(None);
    }
    // People and their embeddings, grouped into the index.
    let people = db.people().await.map_err(|e| e.to_string())?;
    let faces = db.all_faces().await.map_err(|e| e.to_string())?;
    let mut by_person: HashMap<i64, Vec<Vec<f32>>> = HashMap::new();
    for f in faces {
        by_person.entry(f.person).or_default().push(f.embedding);
    }
    let indexed: Vec<IndexedPerson> = people
        .into_iter()
        .filter_map(|p| {
            by_person.remove(&p.id).map(|embeddings| IndexedPerson {
                id: p.id,
                name: p.name,
                embeddings,
            })
        })
        .collect();
    if indexed.iter().all(|p| p.embeddings.is_empty()) {
        return Ok(None);
    }
    let engine = {
        let (d, r) = (detector.clone(), recognizer.clone());
        tokio::task::spawn_blocking(move || FaceEngine::load(&d, &r))
            .await
            .map_err(|_| "chargement des modèles interrompu".to_owned())??
    };
    Ok(Some(Runtime {
        engine: Arc::new(engine),
        index: FaceIndex::new(indexed),
        thresholds: RecognitionThresholds::default(),
    }))
}
