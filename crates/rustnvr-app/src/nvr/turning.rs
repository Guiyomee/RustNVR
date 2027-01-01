//! Motorised cameras turning (ONVIF PTZ): the whole picture changes, and
//! the motion detection of RustNVR would take it for motion, during the
//! move and for a few seconds after (the jardin EZVIZ H8c: a motion about
//! 8 s after it stopped). Unless the camera keeps it (`motion_while_turning`),
//! motion starting meanwhile is ignored to its end ([`super::detection`]),
//! and once the camera is still again the background of the detection is
//! learnt again and the parked vehicles are forgotten.
//!
//! RustNVR knows when it moves a camera itself (interface, presets, Home
//! Assistant, MCP: [`Turning::moved`]); a camera moved by its own app or a
//! patrol is found by asking it every [`POLL`] whether it moves
//! (`GetStatus`), only motorised cameras whose detection uses it.

use super::Shared;
use rustnvr_core::DetectedBy;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info};

/// After the camera stops, its picture settles (focus, exposure): its
/// motion is ignored this long more.
pub(super) const SETTLE: Duration = Duration::from_secs(10);
/// How long a camera sent to a preset may take to get there.
pub(super) const TRAVEL: Duration = Duration::from_secs(10);
/// How often motorised cameras are asked whether they move.
const POLL: Duration = Duration::from_secs(2);
/// A camera that cannot say whether it moves is asked again after this long.
const RETRY: Duration = Duration::from_secs(600);
/// Longest wait for one answer (a camera that does not answer must not hold
/// the others back for long).
const ANSWER: Duration = Duration::from_secs(4);

/// Until when the motion of each camera is ignored (by camera id).
#[derive(Default)]
pub(super) struct Turning(std::sync::Mutex<HashMap<String, Instant>>);

impl Turning {
    /// RustNVR moves `camera` for at most `moving`: its motion is ignored
    /// until [`SETTLE`] after that (a stop: [`SETTLE`] from now).
    pub(super) fn moved(&self, camera: &str, moving: Duration) {
        let until = Instant::now() + moving + SETTLE;
        let newly = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(camera.to_owned(), until)
            .is_none();
        if newly {
            debug!(camera, "camera moved by RustNVR: its motion is ignored");
        }
    }

    /// `camera` says it moves: its motion is ignored until [`SETTLE`] from
    /// now at least; whether it was not already.
    fn moving(&self, camera: &str) -> bool {
        let until = Instant::now() + SETTLE;
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match all.get_mut(camera) {
            Some(u) => {
                *u = (*u).max(until);
                false
            }
            None => {
                all.insert(camera.to_owned(), until);
                true
            }
        }
    }

    /// Whether the motion of `camera` is ignored now (it turns, or turned a
    /// moment ago).
    pub(super) fn turning(&self, camera: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(camera)
            .is_some_and(|u| *u > Instant::now())
    }

    /// The cameras still again since the last call (forgotten here).
    fn settled(&self) -> Vec<String> {
        let now = Instant::now();
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let done: Vec<String> = all
            .iter()
            .filter(|(_, u)| **u <= now)
            .map(|(c, _)| c.clone())
            .collect();
        for c in &done {
            all.remove(c);
        }
        done
    }
}

/// Whether the motion seen on `camera` while it turns matters: its RustNVR
/// detection opens events and does not keep that motion, or it remembers
/// parked vehicles.
fn watched(settings: &rustnvr_core::MotionSettings) -> bool {
    settings.enabled
        && ((settings.detected_by != DetectedBy::Camera && !settings.motion_while_turning)
            || settings.ignore_parked)
}

/// Asks the motorised cameras whether they move, and once one is still
/// again has its motion background learnt again, until `cancel`.
pub(super) async fn run(shared: Arc<Shared>, cancel: CancellationToken) {
    let mut tick = tokio::time::interval(POLL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Cameras that could not say, asked again later.
    let mut later: HashMap<String, Instant> = HashMap::new();
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = tick.tick() => {}
        }
        let cameras: Vec<String> = {
            let state = shared.state.lock().await;
            state
                .configs
                .iter()
                .filter(|c| c.enabled && c.onvif.is_some())
                .filter(|c| state.running.contains_key(&c.id))
                .filter(|c| state.motion.get(&c.id).is_some_and(watched))
                .map(|c| c.id.to_string())
                .filter(|c| shared.ptz.is_motorised(c))
                .collect()
        };
        let now = Instant::now();
        later.retain(|_, at| *at > now);
        for camera in cameras {
            if later.contains_key(&camera) {
                continue;
            }
            match tokio::time::timeout(ANSWER, super::ptz::moving(&shared, &camera)).await {
                Ok(Ok(Some(true))) => {
                    if shared.turning.moving(&camera) {
                        info!(camera, "camera turning: its motion is ignored");
                    }
                }
                Ok(Ok(Some(false))) => {}
                Ok(Ok(None)) => {
                    debug!(camera, "the camera does not say whether it moves");
                    later.insert(camera, now + RETRY);
                }
                Ok(Err(e)) => {
                    debug!(camera, error = %e, "cannot ask the camera whether it moves");
                    later.insert(camera, now + RETRY);
                }
                Err(_) => {
                    debug!(camera, "the camera does not answer whether it moves");
                    later.insert(camera, now + RETRY);
                }
            }
        }
        for camera in shared.turning.settled() {
            still_again(&shared, &camera).await;
        }
    }
}

/// `camera` is still again: its motion detection learns the new view again.
///
/// The parked vehicles are kept: their places are boxes in the picture, so a
/// vehicle is marked parked again only where one overlaps it ([`super::parked`]
/// `same_place`). A camera back to the same framing (its rest position, a
/// preset) finds its parked car as before, instead of counting it as a new
/// one at every return; a camera looking elsewhere matches no box, and a place
/// not seen again is forgotten on its own after `GONE_AFTER_MS`.
async fn still_again(shared: &Shared, camera: &str) {
    let state = shared.state.lock().await;
    let Some((_, rt)) = state.running.iter().find(|(id, _)| id.as_str() == camera) else {
        return;
    };
    if let Some(motion) = &rt.motion {
        motion.relearn();
    }
    info!(camera, "camera still again: motion background learnt again");
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::MotionSettings;

    #[test]
    fn a_camera_turning_is_ignored_until_it_settles() {
        let t = Turning::default();
        assert!(!t.turning("jardin"));
        assert!(t.moving("jardin"), "starts turning");
        assert!(!t.moving("jardin"), "still turning");
        assert!(t.turning("jardin"));
        assert!(!t.turning("garage"));
        assert!(t.settled().is_empty(), "not settled yet");
        // A stop sent by RustNVR: settled after SETTLE, not before.
        t.moved("garage", Duration::ZERO);
        assert!(t.turning("garage"));
        // Once settled, forgotten.
        t.0.lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("jardin".into(), Instant::now());
        assert_eq!(t.settled(), vec!["jardin".to_owned()]);
        assert!(!t.turning("jardin"));
        assert!(t.settled().is_empty());
    }

    #[test]
    fn only_cameras_whose_detection_minds_are_asked() {
        let on = MotionSettings {
            enabled: true,
            ..MotionSettings::default()
        };
        assert!(watched(&on));
        assert!(!watched(&MotionSettings::default()), "detection off");
        // Events opened by the camera only: its turning does not matter…
        let by_camera = MotionSettings {
            detected_by: DetectedBy::Camera,
            ..on.clone()
        };
        assert!(!watched(&by_camera));
        // …unless it remembers parked vehicles.
        assert!(watched(&MotionSettings {
            ignore_parked: true,
            ..by_camera
        }));
        // Motion kept while turning.
        assert!(!watched(&MotionSettings {
            motion_while_turning: true,
            ..on
        }));
    }
}
