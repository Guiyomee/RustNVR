//! Motion detection events (database, thumbnails, notifications), detection
//! settings and the MQTT client.

use super::onvif_events::CameraDetection;
use super::{Controller, Shared, State};
use crate::captures::Capture;
use crate::{ai_store, mqtt_store};
use bytes::Bytes;
use rustnvr_api::{
    AiModelView, AiProbeInput, AiProbeResult, AiTestObject, AiTestResult, AiView, ControlError,
    IntelChipView, LiveSettings, MqttInput, MqttView, NvidiaCardView, NvrControl as _,
    SettingsInput, SettingsView,
};
use rustnvr_core::config::{
    AiConfig, AiProviderConfig, Config, HwAccelMode, MANAGED_SETTINGS_FILE, ManagedSettings,
    MotionConfig, MqttConfig, RecordMode, RecordingConfig, RemoteConfig, RestreamConfig,
};
use rustnvr_core::{
    CameraId, DetectedObject, DetectionEvent, EventKind, MotionSettings, NvrEvent, Secret,
};
use rustnvr_motion::MotionOptions;
use rustnvr_motion::{MotionUpdate, boxed_jpeg, snapshot_jpeg};
use rustnvr_mqtt::{
    BoxFuture, CameraView, MqttHandle, MqttSettings, NvrView, SoundView, SystemView, spawn_mqtt,
};
use rustnvr_remote::{RemoteTarget, S3Target, SftpTarget, spawn_uploader};
use rustnvr_storage::Database;
use rustnvr_stream::LiveTap;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// Delay between the start of an event and its thumbnail, so that the
/// moving object is in the picture rather than just entering it.
const THUMBNAIL_DELAY: Duration = Duration::from_secs(1);
/// Width of thumbnails (also sent over MQTT).
const THUMBNAIL_WIDTH: u32 = 640;

/// MQTT settings in effect and the running client.
pub(super) struct MqttRuntime {
    pub(super) config: MqttConfig,
    /// Settings come from `mqtt.ui.toml`.
    pub(super) managed: bool,
    pub(super) handle: Option<MqttHandle>,
}

/// Whether `ffmpeg -version` runs.
pub(super) async fn ffmpeg_works(ffmpeg: &str) -> bool {
    let run = tokio::process::Command::from(rustnvr_core::child::command(ffmpeg))
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status();
    matches!(
        tokio::time::timeout(Duration::from_secs(10), run).await,
        Ok(Ok(s)) if s.success()
    )
}

/// File of the data directory present while motion detection is paused.
pub(super) const PAUSED_FILE: &str = "detection-paused";

/// Width of the pictures taken on command (Home Assistant button).
const CAPTURE_WIDTH: u32 = 1920;

/// A manual event asked for (Home Assistant button, MQTT command), or the
/// end of those running on a camera (`seconds` 0, MQTT `OFF`).
pub(super) struct Manual {
    pub(super) camera: CameraId,
    pub(super) seconds: u32,
    /// Its identifier (or how many were ended), or why it was not created.
    pub(super) reply: tokio::sync::oneshot::Sender<Result<i64, String>>,
}

/// Background work finished on an event (announced by [`run_events`]).
enum EventUpdate {
    /// The thumbnail is stored.
    Thumbnail { camera: CameraId, id: i64 },
    /// Objects were recognized in the thumbnail (and stored).
    Objects {
        camera: CameraId,
        id: i64,
        objects: Vec<DetectedObject>,
    },
    /// The vision model described the event (stored), from `picture`.
    Description {
        camera: CameraId,
        id: i64,
        description: String,
        picture: Bytes,
    },
}

/// Writes detections to the database and announces them, until every
/// detection has stopped (the channel closes).
///
/// A camera has one event at a time: what it detects itself (its chosen
/// ONVIF detections, `camera`) joins the motion event going on, and the
/// other way round; the event ends when both have ended.
pub(super) async fn run_events(
    shared: Arc<Shared>,
    db: Database,
    mut updates: mpsc::Receiver<MotionUpdate>,
    mut manual: mpsc::Receiver<Manual>,
    mut detected: mpsc::Receiver<CameraDetection>,
) {
    let (thumb_tx, mut thumbs) = mpsc::channel::<EventUpdate>(16);
    // Events whose pictures are being analysed, to look again at once.
    let looks = Looks::default();
    let mut ongoing: HashMap<CameraId, DetectionEvent> = HashMap::new();
    // Motion started outside the schedule of its camera, or while it turns:
    // ignored to its end.
    let mut off_schedule: std::collections::HashSet<CameraId> = Default::default();
    // Cameras whose motion is on (in their event).
    let mut moving: std::collections::HashSet<CameraId> = Default::default();
    // Cameras detecting something themselves (in their event), and those
    // that started outside their schedule (ignored to the end).
    let mut detecting: std::collections::HashSet<CameraId> = Default::default();
    let mut detecting_off_schedule: std::collections::HashSet<CameraId> = Default::default();
    // Events of cameras with `objects_required`, not announced until the
    // recognition finds an object in them (removed if it never does).
    let mut silent: std::collections::HashSet<i64> = Default::default();
    // What cameras with zones detected themselves (person, vehicle, animal)
    // in an event, held back until the recognition finds it in a zone
    // ([`zone_decides`]).
    let mut waiting: HashMap<i64, Vec<DetectedObject>> = HashMap::new();
    // Manual events: their timers end them here.
    let (end_tx, mut ends) = mpsc::channel::<(CameraId, i64)>(16);
    let mut open_manual: HashMap<i64, CameraId> = HashMap::new();
    // Until when each camera records for its manual events (milliseconds).
    let mut manual_until: HashMap<CameraId, i64> = HashMap::new();
    let post_roll_ms = |shared: &Shared| {
        i64::try_from(shared.engine.recording().post_roll().as_millis()).unwrap_or(0)
    };
    let announce = |e: &DetectionEvent| {
        let _ = shared.engine.events.send(NvrEvent::Detection(e.clone()));
    };
    // Concludes an event's live face vote: removes it and, if a known person
    // or an unknown face was seen, publishes it for MQTT and webhooks.
    let conclude_face = |event_id: i64, camera: &CameraId, at_ms: i64| {
        if let Some(v) = shared.faces_live.conclude(event_id) {
            let _ = shared.engine.events.send(NvrEvent::Face {
                camera: camera.clone(),
                event_id,
                person: v.person,
                name: v.name,
                score: v.score,
                at_ms,
            });
        }
    };
    loop {
        tokio::select! {
            update = updates.recv() => {
                let Some(update) = update else { break };
                match update {
                    MotionUpdate::Started { camera, .. }
                        if !scheduled(&camera_settings(&shared, &camera).await.schedule) =>
                    {
                        debug!(%camera, "motion outside the schedule: ignored");
                        off_schedule.insert(camera);
                    }
                    MotionUpdate::Started { camera, .. } if turning(&shared, &camera).await => {
                        debug!(%camera, "motion while the camera turns: ignored");
                        off_schedule.insert(camera);
                    }
                    MotionUpdate::Ended { camera, .. } if off_schedule.remove(&camera) => {}
                    MotionUpdate::Crossing { camera, line, .. }
                        if !scheduled(&camera_settings(&shared, &camera).await.schedule) =>
                    {
                        debug!(%camera, line, "crossing outside the schedule: ignored");
                    }
                    MotionUpdate::Crossing { camera, line, .. } if turning(&shared, &camera).await => {
                        debug!(%camera, line, "crossing while the camera turns: ignored");
                    }
                    MotionUpdate::Started { camera, start_ms, score, zones } => {
                        // Recording first: the database must not delay it.
                        if let Some(t) = shared.engine.trigger(&camera) {
                            t.hold();
                        }
                        moving.insert(camera.clone());
                        // The camera's own detection opened the event: the
                        // motion joins it.
                        if let Some(e) = ongoing.get_mut(&camera) {
                            e.score = e.score.max(score);
                            e.zones = zones;
                            if let Err(err) = db.update_event(e).await {
                                warn!(%camera, error = %err, "cannot update event");
                            }
                            debug!(%camera, id = e.id, "motion joins the event of the camera");
                            // New motion while nothing is recognized yet (the
                            // camera keeps one long detection): pictures of it
                            // now, not at the next slow look.
                            if !any_counts(&e.objects) && shared.ai().is_some() && !looks.again(e.id) {
                                tokio::spawn(take_thumbnail(shared.clone(), db.clone(), e.clone(), thumb_tx.clone(), looks.clone()));
                            }
                            if !silent.contains(&e.id) {
                                announce(e);
                            }
                            continue;
                        }
                        match db.start_event(&camera, EventKind::Motion, start_ms, score, &zones).await {
                            Ok(e) => {
                                info!(%camera, id = e.id, zones = ?e.zones, "motion started");
                                if objects_required(&shared, &camera).await {
                                    silent.insert(e.id);
                                } else {
                                    announce(&e);
                                }
                                tokio::spawn(take_thumbnail(shared.clone(), db.clone(), e.clone(), thumb_tx.clone(), looks.clone()));
                                ongoing.insert(camera, e);
                            }
                            Err(err) => warn!(%camera, error = %err, "cannot record motion event"),
                        }
                    }
                    MotionUpdate::Zones { camera, zones } => {
                        if let Some(e) = ongoing.get_mut(&camera) {
                            e.zones = zones;
                            if let Err(err) = db.update_event(e).await {
                                warn!(%camera, error = %err, "cannot update motion event");
                            }
                            if !silent.contains(&e.id) {
                                announce(e);
                            }
                        }
                    }
                    MotionUpdate::Ended { camera, end_ms, score, zones } => {
                        moving.remove(&camera);
                        // The camera still detects something: the event goes on.
                        if detecting.contains(&camera) {
                            if let Some(e) = ongoing.get_mut(&camera) {
                                e.score = score;
                                e.zones = zones;
                                if let Err(err) = db.update_event(e).await {
                                    warn!(%camera, error = %err, "cannot update event");
                                }
                            }
                            continue;
                        }
                        if let Some(t) = shared.engine.trigger(&camera) {
                            let post = post_roll_ms(&shared);
                            t.release_at(end_ms.saturating_add(post));
                            // A manual event still running keeps recording.
                            if let Some(until) = manual_until.get(&camera) {
                                t.extend_to(until.saturating_add(post));
                            }
                        }
                        if let Some(mut e) = ongoing.remove(&camera) {
                            e.end_ms = Some(end_ms.max(e.start_ms));
                            e.score = score;
                            e.zones = zones;
                            if let Err(err) = db.update_event(&e).await {
                                warn!(%camera, error = %err, "cannot update motion event");
                            }
                            if silent.remove(&e.id) {
                                // Nothing recognized in it: not an event.
                                shared.faces_live.discard(e.id);
                                match db.delete_event(e.id).await {
                                    Ok(_) => info!(%camera, id = e.id, "motion without any object recognized: no event"),
                                    Err(err) => warn!(%camera, id = e.id, error = %err, "cannot remove motion without objects"),
                                }
                                if camera_settings(&shared, &camera).await.drop_video_without_objects {
                                    tokio::spawn(super::unrecognized::drop_video(
                                        shared.clone(),
                                        db.clone(),
                                        camera.clone(),
                                        (e.start_ms, end_ms),
                                    ));
                                }
                                continue;
                            }
                            info!(%camera, id = e.id, duration_s = (end_ms - e.start_ms) / 1000, score = format!("{:.3}", e.score), "motion ended");
                            announce(&e);
                            conclude_face(e.id, &camera, e.end_ms.unwrap_or(end_ms));
                        }
                    }
                    MotionUpdate::Crossing { camera, line, forward, at_ms } => {
                        // A picture may be analysed first: off this loop.
                        tokio::spawn(crossing(shared.clone(), db.clone(), camera, line, forward, at_ms));
                    }
                    // A failure: whatever the schedule.
                    // (The WebSocket sends the camera again with it.)
                    MotionUpdate::Picture { camera, problem } => {
                        let _ = shared.engine.events.send(NvrEvent::PictureState { camera, problem });
                    }
                    // While the camera is being turned (PTZ), the whole view
                    // changes on purpose: not a "moved" alert.
                    MotionUpdate::Moved { camera, .. } if turning(&shared, &camera).await => {
                        debug!(%camera, "whole-view change while the camera turns: not a move");
                    }
                    MotionUpdate::Moved { camera, moved } => {
                        let problem = moved.then_some(rustnvr_core::PictureProblem::Moved);
                        let _ = shared.engine.events.send(NvrEvent::PictureState { camera, problem });
                    }
                }
            }
            Some(Manual { camera, seconds, reply }) = manual.recv() => {
                if seconds == 0 {
                // `OFF`: the manual events of the camera end now, its
                // recording goes back to its motion (post-roll kept).
                let now = jiff::Timestamp::now().as_millisecond();
                let ids: Vec<i64> = open_manual
                    .iter()
                    .filter(|(_, c)| **c == camera)
                    .map(|(id, _)| *id)
                    .collect();
                for id in &ids {
                    open_manual.remove(id);
                    end_manual(&db, *id, now, &announce).await;
                }
                if manual_until.remove(&camera).is_some()
                    && !ongoing.contains_key(&camera)
                    && let Some(t) = shared.engine.trigger(&camera)
                {
                    t.release_at(now.saturating_add(post_roll_ms(&shared)));
                }
                let _ = reply.send(Ok(i64::try_from(ids.len()).unwrap_or(i64::MAX)));
                continue;
                }
                let start_ms = jiff::Timestamp::now().as_millisecond();
                let until = start_ms.saturating_add(i64::from(seconds) * 1000);
                if let Some(t) = shared.engine.trigger(&camera) {
                    t.extend_to(until.saturating_add(post_roll_ms(&shared)));
                }
                let latest = manual_until.entry(camera.clone()).or_insert(until);
                *latest = (*latest).max(until);
                match db.start_event(&camera, EventKind::Manual, start_ms, 0.0, &[]).await {
                    Ok(e) => {
                        info!(%camera, id = e.id, seconds, "manual event started");
                        announce(&e);
                        tokio::spawn(take_thumbnail(shared.clone(), db.clone(), e.clone(), thumb_tx.clone(), looks.clone()));
                        open_manual.insert(e.id, camera.clone());
                        let end_tx = end_tx.clone();
                        let id = e.id;
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_secs(seconds.into())).await;
                            let _ = end_tx.send((camera, id)).await;
                        });
                        let _ = reply.send(Ok(id));
                    }
                    Err(err) => {
                        warn!(%camera, error = %err, "cannot record manual event");
                        let _ = reply.send(Err(err.to_string()));
                    }
                }
            }
            Some(CameraDetection { camera, active, labels, at_ms }) = detected.recv() => {
                if !active {
                    detecting_off_schedule.remove(&camera);
                    if !detecting.remove(&camera) || moving.contains(&camera) {
                        // Ignored, or the motion goes on: it ends the event.
                        continue;
                    }
                    let post = post_roll_ms(&shared);
                    if let Some(t) = shared.engine.trigger(&camera) {
                        t.release_at(at_ms.saturating_add(post));
                        if let Some(until) = manual_until.get(&camera) {
                            t.extend_to(until.saturating_add(post));
                        }
                    }
                    let Some(mut e) = ongoing.remove(&camera) else { continue };
                    e.end_ms = Some(at_ms.max(e.start_ms));
                    if let Err(err) = db.update_event(&e).await {
                        warn!(%camera, error = %err, "cannot update event");
                    }
                    if silent.remove(&e.id) {
                        // Nothing recognized in it: not an event.
                        shared.faces_live.discard(e.id);
                        match db.delete_event(e.id).await {
                            Ok(_) => info!(%camera, id = e.id, "detection of the camera without any object: no event"),
                            Err(err) => warn!(%camera, id = e.id, error = %err, "cannot remove detection without objects"),
                        }
                        continue;
                    }
                    info!(%camera, id = e.id, duration_s = (at_ms - e.start_ms) / 1000, "detection of the camera ended");
                    announce(&e);
                    conclude_face(e.id, &camera, e.end_ms.unwrap_or(at_ms));
                    continue;
                }
                if detecting_off_schedule.contains(&camera) {
                    continue;
                }
                let first = !detecting.contains(&camera);
                if first && !scheduled(&camera_settings(&shared, &camera).await.schedule) {
                    debug!(%camera, "detection of the camera outside the schedule: ignored");
                    detecting_off_schedule.insert(camera);
                    continue;
                }
                if first && let Some(t) = shared.engine.trigger(&camera) {
                    t.hold();
                }
                detecting.insert(camera.clone());
                let found: Vec<DetectedObject> = labels.iter().copied().map(camera_object).collect();
                // With zones, what the recognition can check waits for it.
                let settings = camera_settings(&shared, &camera).await;
                let ai_on = shared.ai().is_some() && !settings.no_ai;
                let confirmed_by = ongoing.get(&camera).map(|e| e.objects.as_slice()).unwrap_or_default();
                let (found, held) = hold_back(found, &settings, ai_on, confirmed_by);
                waiting.retain(|id, _| ongoing.values().any(|e| e.id == *id));
                if !held.is_empty() {
                    let labels: Vec<&str> = held.iter().map(|o| o.label.as_str()).collect();
                    debug!(%camera, objects = ?labels, "detection of the camera waiting for the recognition in a zone");
                }
                if let Some(e) = ongoing.get_mut(&camera) {
                    add_camera_objects(waiting.entry(e.id).or_default(), held);
                    // The event going on (motion) gets what the camera saw.
                    if add_camera_objects(&mut e.objects, found) {
                        if let Err(err) = db.set_objects(e.id, &e.objects).await {
                            warn!(%camera, error = %err, "cannot store the objects of the camera");
                        }
                        if silent.remove(&e.id) {
                            info!(%camera, id = e.id, "object detected by the camera: the event is announced");
                        }
                    }
                    if first {
                        debug!(%camera, id = e.id, "detection of the camera joins the event");
                    }
                    if !silent.contains(&e.id) {
                        announce(e);
                    }
                    continue;
                }
                if !first {
                    // Its event could not be stored.
                    continue;
                }
                match db.start_event(&camera, EventKind::Camera, at_ms, 0.0, &[]).await {
                    Ok(mut e) => {
                        add_camera_objects(&mut e.objects, found);
                        if !held.is_empty() {
                            waiting.insert(e.id, held);
                        }
                        if !e.objects.is_empty()
                            && let Err(err) = db.set_objects(e.id, &e.objects).await
                        {
                            warn!(%camera, error = %err, "cannot store the objects of the camera");
                        }
                        let labels: Vec<&str> = e.objects.iter().map(|o| o.label.as_str()).collect();
                        info!(%camera, id = e.id, objects = ?labels, "detection of the camera started");
                        if e.objects.is_empty() && objects_required(&shared, &camera).await {
                            silent.insert(e.id);
                        } else {
                            announce(&e);
                        }
                        tokio::spawn(take_thumbnail(shared.clone(), db.clone(), e.clone(), thumb_tx.clone(), looks.clone()));
                        ongoing.insert(camera, e);
                    }
                    Err(err) => warn!(%camera, error = %err, "cannot record the detection of the camera"),
                }
            }
            Some((camera, id)) = ends.recv() => {
                let now = jiff::Timestamp::now().as_millisecond();
                if manual_until.get(&camera).is_some_and(|until| *until <= now) {
                    manual_until.remove(&camera);
                }
                if open_manual.remove(&id).is_some() {
                    end_manual(&db, id, now, &announce).await;
                }
            }
            Some(update) = thumbs.recv() => {
                // Announced from here so that it never overtakes the end of the event.
                let (camera, id, objects, description, picture) = match update {
                    EventUpdate::Thumbnail { camera, id } => (camera, id, None, None, None),
                    EventUpdate::Objects { camera, id, objects } => (camera, id, Some(objects), None, None),
                    EventUpdate::Description { camera, id, description, picture } => {
                        (camera, id, None, Some(description), Some(picture))
                    }
                };
                let current = match ongoing.get_mut(&camera).filter(|e| e.id == id) {
                    Some(e) => {
                        e.has_thumbnail = true;
                        if description.is_some() {
                            e.description = description;
                        }
                        if let Some(objects) = objects {
                            // What the camera detected itself stays, and
                            // what waited for the recognition in a zone
                            // comes in once found there.
                            let mut by_camera: Vec<DetectedObject> =
                                e.objects.iter().filter(|o| o.by_camera).cloned().collect();
                            if let Some(held) = waiting.get_mut(&e.id) {
                                let (now, still) = hold_back_again(std::mem::take(held), &objects);
                                *held = still;
                                if !now.is_empty() {
                                    let labels: Vec<&str> = now.iter().map(|o| o.label.as_str()).collect();
                                    debug!(%camera, id = e.id, objects = ?labels, "detection of the camera confirmed in a zone");
                                }
                                by_camera.extend(now);
                            }
                            e.objects = objects;
                            if add_camera_objects(&mut e.objects, by_camera)
                                && let Err(err) = db.set_objects(e.id, &e.objects).await
                            {
                                warn!(%camera, error = %err, "cannot store recognized objects");
                            }
                        }
                        Some(e.clone())
                    }
                    None => db.event(id).await.ok().flatten(),
                };
                if let Some(e) = current {
                    // An event held back shows up with its first object (a
                    // parked vehicle is not one).
                    if silent.contains(&e.id) && any_counts(&e.objects) {
                        silent.remove(&e.id);
                        info!(%camera, id = e.id, "object recognized: the event is announced");
                    }
                    if !silent.contains(&e.id) {
                        announce(&e);
                        // The sentence and the picture it was written from
                        // (the « description » webhooks).
                        if let Some(picture) = picture {
                            let _ = shared.engine.events.send(NvrEvent::Described { event: e, picture });
                        }
                    }
                }
            }
        }
    }
    // Stopping: the manual events end now, and those the camera's own
    // detection kept open.
    let now = jiff::Timestamp::now().as_millisecond();
    for id in open_manual.into_keys() {
        end_manual(&db, id, now, &announce).await;
    }
    for (_, e) in ongoing {
        let without_objects = silent.contains(&e.id);
        if let Some(e) = end_at_stop(&db, e, now, without_objects).await {
            announce(&e);
        }
    }
}

/// Ends event `e` at `now` when RustNVR stops; one held back for want of
/// objects (`without_objects`) is removed instead. Ended first either way:
/// the database keeps an event still going on, which would then be closed
/// at the next start and stay, empty. The event to announce, if kept.
async fn end_at_stop(
    db: &Database,
    mut e: DetectionEvent,
    now: i64,
    without_objects: bool,
) -> Option<DetectionEvent> {
    e.end_ms = Some(now.max(e.start_ms));
    if let Err(err) = db.update_event(&e).await {
        warn!(camera = %e.camera, error = %err, "cannot end event");
    }
    if !without_objects {
        return Some(e);
    }
    match db.delete_event(e.id).await {
        Ok(_) => {
            info!(camera = %e.camera, id = e.id, "event without any object at the stop: removed")
        }
        Err(err) => {
            warn!(camera = %e.camera, id = e.id, error = %err, "cannot remove event without objects")
        }
    }
    None
}

/// An object detected by the camera itself (`person`, `animal`…).
fn camera_object(label: &str) -> DetectedObject {
    DetectedObject {
        label: label.to_owned(),
        score: 1.0,
        bbox: None,
        zone: None,
        plate: None,
        plate_owner: None,
        by_camera: true,
        parked: false,
    }
}

/// Adds to `objects` those of `found` (detected by the camera) it does not
/// have yet; whether it changed.
fn add_camera_objects(objects: &mut Vec<DetectedObject>, found: Vec<DetectedObject>) -> bool {
    let mut changed = false;
    for o in found {
        if !objects.iter().any(|k| k.by_camera && k.label == o.label) {
            objects.push(o);
            changed = true;
        }
    }
    changed
}

/// Labels of the object recognition that confirm what a camera reports
/// itself as `label`; `None` for what the recognition cannot see (a
/// visitor ringing, a face, a package).
fn recognized_as(label: &str) -> Option<&'static [&'static str]> {
    match label {
        "person" => Some(&["person"]),
        "vehicle" => Some(&["car", "truck", "bus", "motorcycle", "bicycle"]),
        "animal" => Some(&["dog", "cat", "bird", "horse", "sheep", "cow"]),
        _ => None,
    }
}

/// Whether the zones of RustNVR decide about what the camera reports
/// itself as `label`: the camera has zones, the recognition runs on it
/// (`ai_on`), and one of the objects it would confirm with counts for the
/// camera. The camera says only that someone is there, not where: a
/// passer-by in the street counts only once the recognition finds them in
/// a zone.
fn zone_decides(settings: &MotionSettings, ai_on: bool, label: &str) -> bool {
    ai_on
        && !settings.zones.is_empty()
        && recognized_as(label).is_some_and(|labels| {
            labels
                .iter()
                .any(|l| settings.objects.is_empty() || settings.objects.iter().any(|o| o == l))
        })
}

/// Whether `objects` (those of an event) hold one recognized by RustNVR
/// that confirms the camera's `label`: placed already, so in a zone that
/// accepts it.
fn found_in_zone(objects: &[DetectedObject], label: &str) -> bool {
    recognized_as(label).is_some_and(|labels| {
        objects
            .iter()
            .any(|o| !o.by_camera && o.counts() && labels.contains(&o.label.as_str()))
    })
}

/// What the camera reports itself (`found`): what counts now, and what
/// waits for the recognition to find it in a zone ([`zone_decides`]) —
/// unless the event's `objects` show it there already.
fn hold_back(
    found: Vec<DetectedObject>,
    settings: &MotionSettings,
    ai_on: bool,
    objects: &[DetectedObject],
) -> (Vec<DetectedObject>, Vec<DetectedObject>) {
    found
        .into_iter()
        .partition(|o| !zone_decides(settings, ai_on, &o.label) || found_in_zone(objects, &o.label))
}

/// What waited (`held`): what the newly recognized `objects` confirm, and
/// what still waits.
fn hold_back_again(
    held: Vec<DetectedObject>,
    objects: &[DetectedObject],
) -> (Vec<DetectedObject>, Vec<DetectedObject>) {
    held.into_iter()
        .partition(|o| found_in_zone(objects, &o.label))
}

/// Whether the motion seen on `camera` is ignored now: it turns, or turned
/// a moment ago, and does not keep that motion (`motion_while_turning`).
async fn turning(shared: &Shared, camera: &CameraId) -> bool {
    shared.turning.turning(camera.as_str())
        && !camera_settings(shared, camera).await.motion_while_turning
}

/// Whether motion on `camera` makes an event only once the recognition
/// finds an object in it: its `objects_required`, with the recognition
/// running (without it, every motion is an event as usual).
async fn objects_required(shared: &Shared, camera: &CameraId) -> bool {
    shared.ai().is_some() && camera_settings(shared, camera).await.objects_required
}

/// Ends manual event `id` at `end_ms` (read back: its thumbnail and objects
/// may have come meanwhile).
async fn end_manual(db: &Database, id: i64, end_ms: i64, announce: &impl Fn(&DetectionEvent)) {
    match db.event(id).await {
        Ok(Some(mut e)) => {
            e.end_ms = Some(end_ms.max(e.start_ms));
            if let Err(err) = db.update_event(&e).await {
                warn!(camera = %e.camera, error = %err, "cannot end manual event");
            }
            info!(camera = %e.camera, id, "manual event ended");
            announce(&e);
        }
        Ok(None) => {}
        Err(err) => warn!(id, error = %err, "cannot end manual event"),
    }
}

/// Pauses motion detection on every camera, or resumes it; kept across
/// restarts (a file in the data directory). The settings of each camera do
/// not change.
pub(super) async fn set_detection_paused(
    shared: &Arc<Shared>,
    paused: bool,
) -> Result<(), ControlError> {
    let path = shared.data_dir.join(PAUSED_FILE);
    let stored = if paused {
        tokio::fs::write(&path, b"paused\n").await
    } else {
        match tokio::fs::remove_file(&path).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    };
    stored.map_err(|e| ControlError::Internal(format!("{}: {e}", path.display())))?;
    let mut guard = shared.state.lock().await;
    let state: &mut State = &mut guard;
    if shared
        .engine
        .detection_paused
        .swap(paused, std::sync::atomic::Ordering::Relaxed)
        == paused
    {
        return Ok(());
    }
    // Stopping a detection ends its ongoing event.
    let ids: Vec<CameraId> = state.running.keys().cloned().collect();
    for id in ids {
        let settings = state.motion.get(&id).cloned();
        if let Some(rt) = state.running.get_mut(&id) {
            if let Some(old) = rt.motion.take() {
                old.stop().await;
            }
            shared.engine.start_motion(rt, settings.as_ref());
        }
    }
    if paused {
        warn!("motion detection paused on every camera");
    } else {
        info!("motion detection resumed");
    }
    shared.publish(state);
    Ok(())
}

/// How often the schedules of the cameras are applied.
const SCHEDULE_CHECK: Duration = Duration::from_secs(30);

/// Starts the detection of the cameras entering a range of their schedule
/// and stops it for those leaving it, so that it decodes nothing outside
/// (motion found there would be ignored anyway).
pub(super) async fn run_schedules(shared: Arc<Shared>, cancel: CancellationToken) {
    let mut ticker = tokio::time::interval(SCHEDULE_CHECK);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = ticker.tick() => {}
        }
        if shared
            .engine
            .detection_paused
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            continue;
        }
        let mut guard = shared.state.lock().await;
        let state: &mut State = &mut guard;
        let mut changed = false;
        let ids: Vec<CameraId> = state.running.keys().cloned().collect();
        for id in ids {
            let Some(settings) = state
                .motion
                .get(&id)
                .filter(|s| s.motion_analysed() && !s.schedule.is_empty())
                .cloned()
            else {
                continue;
            };
            let Some(rt) = state.running.get_mut(&id) else {
                continue;
            };
            match (scheduled(&settings.schedule), rt.motion.is_some()) {
                (true, false) => {
                    shared.engine.start_motion(rt, Some(&settings));
                    if rt.motion.is_some() {
                        info!(camera = %id, "motion detection: its schedule starts");
                        changed = true;
                    }
                }
                (false, true) => {
                    info!(camera = %id, "motion detection: its schedule ends");
                    if let Some(old) = rt.motion.take() {
                        old.stop().await;
                    }
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            shared.publish(state);
        }
    }
}

/// Distance (fraction of the picture) from a line within which a recognized
/// object is taken as the one crossing it.
const AT_LINE: f32 = 0.25;

/// Distance from `p` to the segment `a`–`b` (fractions of the picture).
fn distance_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// Whether `o` is at `line`: the bottom middle (feet) or the centre of its
/// box is near the line. An object without a box counts.
pub(super) fn at_line(o: &DetectedObject, line: &rustnvr_core::CrossingLine) -> bool {
    let Some([x1, y1, x2, y2]) = o.bbox else {
        return true;
    };
    let x = (x1 + x2) / 2.0;
    [[x, y2], [x, (y1 + y2) / 2.0]]
        .into_iter()
        .any(|p| distance_to_segment(p, line.a, line.b) <= AT_LINE)
}

/// The picture of an event of `camera` now, privacy masks applied: the
/// photo the camera gives when its settings ask for it (`camera_photo`),
/// else (or when that fails) the current picture of `tap`.
async fn event_picture(
    shared: &Shared,
    camera: &CameraId,
    settings: &MotionSettings,
    tap: &LiveTap,
) -> Result<Bytes, String> {
    let masks = settings.mask_rects();
    if settings.camera_photo {
        let photo = super::photo::take(shared, camera, &masks, settings.camera_photo_width).await;
        super::photo::report(camera, &photo);
        if photo.is_ok() {
            return photo;
        }
    }
    snapshot_jpeg(&shared.ffmpeg, tap, THUMBNAIL_WIDTH, &masks).await
}

/// Latest picture of `camera` (privacy masks applied), if it is running.
async fn camera_picture(
    shared: &Shared,
    camera: &CameraId,
    settings: &MotionSettings,
) -> Option<Bytes> {
    let tap = {
        let state = shared.state.lock().await;
        state.running.get(camera).map(|rt| rt.detection_tap())
    }?;
    match event_picture(shared, camera, settings, &tap).await {
        Ok(jpeg) => Some(jpeg),
        Err(e) => {
            debug!(%camera, error = %e, "no picture of the crossing");
            None
        }
    }
}

/// Checks, records and announces a crossing of `line`. For a line limited
/// to objects (with object recognition running), a picture is analysed
/// first: the crossing counts only when one of the objects is at the line.
async fn crossing(
    shared: Arc<Shared>,
    db: Database,
    camera: CameraId,
    line: String,
    forward: bool,
    at_ms: i64,
) {
    let settings = camera_settings(&shared, &camera).await;
    let Some(geometry) = settings.lines.iter().find(|l| l.name == line).cloned() else {
        return;
    };
    let ai = if geometry.objects.is_empty() {
        None
    } else if settings.no_ai {
        // Objects asked at the line, but nothing may recognize them here.
        debug!(%camera, line, "crossing not checked: recognition off for this camera");
        return;
    } else {
        shared.ai()
    };
    let mut picture = None;
    if ai.is_some() || super::webhooks::want_crossing_picture(&shared, &camera) {
        picture = camera_picture(&shared, &camera, &settings).await;
    }
    let mut object = None;
    if let Some(ai) = ai {
        let Some(jpeg) = picture.clone() else {
            debug!(%camera, line, "crossing not checked: no picture");
            return;
        };
        let night = night_vision(&shared, &camera).await;
        let started = std::time::Instant::now();
        let analysed = ai.analyze(&jpeg, night).await;
        rustnvr_core::usage::ai_analysis(&camera, started.elapsed());
        match analysed {
            Ok(objects) => {
                let seen: Vec<DetectedObject> = objects
                    .iter()
                    .filter(|o| geometry.objects.contains(&o.label) && at_line(o, &geometry))
                    .cloned()
                    .collect();
                keep_picture(
                    &shared,
                    &camera,
                    &jpeg,
                    Capture {
                        at_ms: jiff::Timestamp::now().as_millisecond(),
                        event: None,
                        picture: None,
                        line: Some(line.clone()),
                        provider: ai.provider().to_owned(),
                        ms: started.elapsed().as_millis() as u64,
                        night_vision: night,
                        found: objects,
                        kept: seen.iter().map(|o| o.label.clone()).collect(),
                    },
                );
                let Some(best) = seen.iter().max_by(|a, b| a.score.total_cmp(&b.score)) else {
                    debug!(%camera, line, "crossing ignored: none of the line's objects at the line");
                    return;
                };
                let label = best.label.clone();
                let boxes: Vec<[f32; 4]> = seen
                    .iter()
                    .filter(|o| o.label == label)
                    .filter_map(|o| o.bbox)
                    .collect();
                if let Ok(boxed) = boxed_jpeg(&shared.ffmpeg, jpeg, &boxes).await {
                    picture = Some(boxed);
                }
                object = Some(label);
            }
            // Counted all the same, without object (webhooks limited to
            // objects skip it).
            Err(e) => {
                warn!(%camera, line, error = %e, "cannot check the crossing: object recognition failed")
            }
        }
    }
    if let Err(err) = db
        .add_crossing(camera.as_str(), &line, forward, at_ms)
        .await
    {
        warn!(%camera, error = %err, "cannot record a crossing");
        return;
    }
    // Today's count of the line, for MQTT.
    let midnight = jiff::ZonedDateTime::now()
        .start_of_day()
        .map_or(at_ms, |z| z.timestamp().as_millisecond());
    let today = db.crossings(midnight, at_ms + 1).await.map_or(0, |list| {
        list.iter()
            .filter(|(c, l, _, _)| c == camera.as_str() && *l == line)
            .count() as u64
    });
    let present = if geometry.presence {
        Some(line_presence(&db, &camera, &line).await)
    } else {
        None
    };
    info!(%camera, line, forward, today, object = object.as_deref().unwrap_or(""), present = present.map(|p| p.to_string()).unwrap_or_default(), "line crossed");
    let _ = shared.engine.events.send(NvrEvent::Crossing {
        camera: camera.clone(),
        line: line.clone(),
        forward,
        at_ms,
        today,
        object,
        picture,
    });
    if let Some(present) = present {
        let _ = shared.engine.events.send(NvrEvent::Presence {
            camera,
            line,
            present,
        });
    }
}

/// Keeps an analysed picture and what was found in it, when
/// `ai.keep_pictures` is on, for the replays. Written off the caller.
fn keep_picture(shared: &Shared, camera: &CameraId, jpeg: &Bytes, capture: Capture) {
    let keep = shared
        .ai_settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .0
        .keep_pictures;
    let root = shared
        .captures_root
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let (true, Some((root, _))) = (keep, root) else {
        return;
    };
    let (camera, jpeg) = (camera.clone(), jpeg.clone());
    tokio::task::spawn_blocking(move || {
        if let Err(e) = crate::captures::save(&root, &camera, &jpeg, &capture) {
            warn!(%camera, error = %e, "cannot keep the analysed picture");
        }
    });
}

/// Weekday (1 = Monday) and minute of the day now, in the local time of the
/// server.
pub(super) fn local_week_minute() -> (u8, u16) {
    week_minute(&jiff::ZonedDateTime::now())
}

/// Weekday (1 = Monday) and minute of the day of `at_ms` (milliseconds
/// since the Unix epoch), in the local time of the server.
pub(super) fn week_minute_at(at_ms: i64) -> (u8, u16) {
    jiff::Timestamp::from_millisecond(at_ms)
        .map(|t| week_minute(&t.to_zoned_datetime(jiff::tz::TimeZone::system())))
        .unwrap_or_else(|_| local_week_minute())
}

fn week_minute(at: &jiff::ZonedDateTime) -> (u8, u16) {
    let day = u8::try_from(at.weekday().to_monday_one_offset()).unwrap_or(1);
    let minute = u16::try_from(i32::from(at.hour()) * 60 + i32::from(at.minute())).unwrap_or(0);
    (day, minute)
}

/// Whether `schedule` is active now (always without ranges).
pub(super) fn scheduled(schedule: &[rustnvr_core::schedule::TimeRange]) -> bool {
    let (day, minute) = local_week_minute();
    rustnvr_core::schedule::active(schedule, day, minute)
}

/// Whether `camera` films in night vision, when known (see `night`).
pub(super) async fn night_vision(shared: &Shared, camera: &CameraId) -> Option<bool> {
    shared.state.lock().await.night.get(camera).copied()
}

/// Local midnight of today, in milliseconds since the Unix epoch.
fn local_midnight_ms() -> i64 {
    let now = jiff::ZonedDateTime::now();
    now.start_of_day()
        .map_or(now.timestamp().as_millisecond(), |z| {
            z.timestamp().as_millisecond()
        })
}

/// Who is inside according to `line` of `camera` (a line with `presence`):
/// entries minus exits since local midnight or its last reset, whichever is
/// later, never below zero.
pub(super) async fn line_presence(db: &Database, camera: &CameraId, line: &str) -> u64 {
    let reset = db
        .presence_reset(camera.as_str(), line)
        .await
        .ok()
        .flatten()
        .unwrap_or(0);
    let from = local_midnight_ms().max(reset);
    match db.line_crossings_since(camera.as_str(), line, from).await {
        Ok(crossings) => rustnvr_core::presence(crossings),
        Err(e) => {
            warn!(%camera, line, error = %e, "cannot count the presence");
            0
        }
    }
}

/// The lines counting the presence, for each camera.
async fn presence_lines(shared: &Shared) -> Vec<(CameraId, String)> {
    let state = shared.state.lock().await;
    let mut out: Vec<(CameraId, String)> = state
        .motion
        .iter()
        .flat_map(|(camera, s)| {
            s.lines
                .iter()
                .filter(|l| l.presence)
                .map(|l| (camera.clone(), l.name.clone()))
        })
        .collect();
    out.sort();
    out
}

/// Who is inside according to every line counting the presence.
pub(super) async fn presence_counts(shared: &Shared) -> Vec<(CameraId, String, u64)> {
    let Some(db) = shared.database.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (camera, line) in presence_lines(shared).await {
        let present = line_presence(db, &camera, &line).await;
        out.push((camera, line, present));
    }
    out
}

/// Starts the presence count of `line` of `camera` again from zero.
pub(super) async fn reset_presence(
    shared: &Shared,
    camera: &CameraId,
    line: &str,
) -> Result<(), ControlError> {
    let db = shared.database.as_ref().ok_or_else(|| {
        ControlError::Invalid("pas de base de données : aucun comptage".to_owned())
    })?;
    if !presence_lines(shared)
        .await
        .iter()
        .any(|(c, l)| c == camera && l == line)
    {
        return Err(ControlError::NotFound(format!(
            "la caméra {camera} n'a pas de ligne {line:?} qui compte les présences"
        )));
    }
    let now = jiff::Timestamp::now().as_millisecond();
    db.set_presence_reset(camera.as_str(), line, now)
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    info!(%camera, line, "presence count reset");
    let _ = shared.engine.events.send(NvrEvent::Presence {
        camera: camera.clone(),
        line: line.to_owned(),
        present: 0,
    });
    Ok(())
}

/// At each local midnight, announces that the presence counts start again
/// from zero.
pub(super) async fn run_presence_midnight(shared: Arc<Shared>, cancel: CancellationToken) {
    loop {
        let wait = jiff::ZonedDateTime::now()
            .tomorrow()
            .and_then(|d| d.start_of_day())
            .ok()
            .and_then(|midnight| {
                let ms =
                    midnight.timestamp().as_millisecond() - jiff::Timestamp::now().as_millisecond();
                u64::try_from(ms).ok()
            })
            .map_or(Duration::from_secs(3600), Duration::from_millis);
        tokio::select! {
            _ = cancel.cancelled() => return,
            // A little after midnight, so that « today » is the new day.
            _ = tokio::time::sleep(wait + Duration::from_secs(1)) => {}
        }
        for (camera, line, present) in presence_counts(&shared).await {
            let _ = shared.engine.events.send(NvrEvent::Presence {
                camera,
                line,
                present,
            });
        }
    }
}

/// Events whose pictures are being analysed ([`recognize`]): a nudge makes
/// the analysis start a new series of pictures at once.
#[derive(Clone, Default)]
struct Looks(Arc<std::sync::Mutex<HashMap<i64, Arc<tokio::sync::Notify>>>>);

impl Looks {
    /// Asks the analysis of `event` for a new series of pictures now; false
    /// when none is going on.
    fn again(&self, event: i64) -> bool {
        let looks = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match looks.get(&event) {
            Some(nudge) => {
                nudge.notify_one();
                true
            }
            None => false,
        }
    }

    /// Registers the analysis of `event`, until the guard is dropped.
    fn watch(&self, event: i64) -> (Arc<tokio::sync::Notify>, LookGuard) {
        let nudge = Arc::new(tokio::sync::Notify::new());
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(event, nudge.clone());
        (
            nudge,
            LookGuard {
                looks: self.clone(),
                event,
            },
        )
    }
}

/// Removes an analysis from [`Looks`] when it ends.
struct LookGuard {
    looks: Looks,
    event: i64,
}

impl Drop for LookGuard {
    fn drop(&mut self) {
        self.looks
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.event);
    }
}

/// Takes, stores and announces the thumbnail of an event.
async fn take_thumbnail(
    shared: Arc<Shared>,
    db: Database,
    event: DetectionEvent,
    done: mpsc::Sender<EventUpdate>,
    looks: Looks,
) {
    tokio::time::sleep(THUMBNAIL_DELAY).await;
    let tap = {
        let state = shared.state.lock().await;
        state
            .running
            .get(&event.camera)
            .map(|rt| rt.detection_tap())
    };
    let Some(tap) = tap else { return };
    let settings = camera_settings(&shared, &event.camera).await;
    match event_picture(&shared, &event.camera, &settings, &tap).await {
        Ok(jpeg) => {
            if let Err(e) = db.set_thumbnail(&event, &jpeg).await {
                warn!(camera = %event.camera, error = %e, "cannot store event thumbnail");
                return;
            }
            let _ = shared.engine.events.send(NvrEvent::Snapshot {
                camera: event.camera.clone(),
                jpeg: jpeg.clone(),
            });
            let _ = done
                .send(EventUpdate::Thumbnail {
                    camera: event.camera.clone(),
                    id: event.id,
                })
                .await;
            // Not for a camera whose recognition is off: only what the
            // camera reports itself counts there.
            if let Some(ai) = shared.ai().filter(|_| !settings.no_ai) {
                recognize(&shared, &ai, &db, &event, &tap, jpeg, &done, &looks).await;
            }
        }
        Err(e) => debug!(camera = %event.camera, error = %e, "no thumbnail for event"),
    }
}

/// Recognizes objects in the pictures of `event`: the thumbnail first, then
/// a new picture every few seconds while the event lasts and nothing is
/// recognized (a person entering the picture after the start of the motion),
/// up to the configured number of pictures; then, if set, one picture every
/// `watch` while the event still lasts (rain or wind can keep a motion going
/// for minutes, and someone passing meanwhile must still be seen). A nudge
/// through `looks` (new motion in a long detection of the camera) starts a
/// new series at once. The picture where objects are first found becomes
/// the thumbnail of the event. After that, with `watch` set, one picture
/// every `watch` while the event lasts: a kind of object not seen yet in it
/// (the person after the dog, in a camera's motion lasting an hour) is
/// added to the event and announced.
#[allow(clippy::too_many_arguments)]
async fn recognize(
    shared: &Shared,
    ai: &rustnvr_ai::Analyzer,
    db: &Database,
    event: &DetectionEvent,
    tap: &LiveTap,
    thumbnail: Bytes,
    done: &mpsc::Sender<EventUpdate>,
    looks: &Looks,
) {
    let (nudge, _registered) = looks.watch(event.id);
    let (max_pictures, interval) = ai.schedule();
    let watch = ai.watch();
    // Objects chosen for this camera (empty: all those of the settings).
    let wanted = camera_settings(shared, &event.camera).await;
    let mut jpeg = thumbnail;
    // Pictures analysed in all, and in the current series (a nudge starts
    // a new one).
    let mut picture: u32 = 0;
    let mut series: u32 = 0;
    // Objects of the event so far (announced).
    let mut known: Vec<DetectedObject> = Vec::new();
    // The vision model has had its look at the event (`[ai.vision]`).
    let mut looked = false;
    loop {
        picture += 1;
        series += 1;
        let night = night_vision(shared, &event.camera).await;
        let started = std::time::Instant::now();
        let analysed = ai.analyze(&jpeg, night).await;
        rustnvr_core::usage::ai_analysis(&event.camera, started.elapsed());
        let found = match analysed {
            Ok(found) => found,
            Err(e) => {
                // Do not insist with a provider that does not answer.
                warn!(camera = %event.camera, error = %e, "object recognition failed");
                return;
            }
        };
        let mut objects = place(found.clone(), &wanted);
        let ms = started.elapsed().as_millis() as u64;
        // Vehicles standing where they stood in an earlier event: parked.
        if wanted.ignore_parked {
            shared.parked.mark(&event.camera, event.id, &mut objects);
            shared.parked.learn(
                &event.camera,
                event.id,
                jiff::Timestamp::now().as_millisecond(),
                night == Some(true),
                &super::parked::vehicles(&found),
            );
        }
        // Live face recognition: when a person is on this picture and it is
        // on, recognize the faces and label the event. Never blocks recording
        // and does nothing when off (see faces_live).
        if objects.iter().any(|o| o.label == "person") && shared.faces_live.is_on() {
            shared
                .faces_live
                .recognize_on(shared, event.id, &jpeg)
                .await;
        }
        keep_picture(
            shared,
            &event.camera,
            &jpeg,
            Capture {
                at_ms: jiff::Timestamp::now().as_millisecond(),
                event: Some(event.id),
                picture: Some(picture),
                line: None,
                provider: ai.provider().to_owned(),
                ms,
                night_vision: night,
                found,
                kept: objects.iter().map(|o| o.label.clone()).collect(),
            },
        );
        // Small persons (far away) looked at again from closer, if the
        // camera asks for it.
        let mut objects = confirm_people(
            shared,
            ai,
            &event.camera,
            event.id,
            picture,
            &wanted,
            night,
            objects,
        )
        .await;
        // Something small moving that nothing recognized covers (a parked
        // car does not): a closer look around it.
        let counted: Vec<DetectedObject> = objects.iter().filter(|o| o.counts()).cloned().collect();
        let mut closer = zoom_in(
            shared,
            ai,
            &event.camera,
            event.id,
            picture,
            &wanted,
            night,
            &counted,
        )
        .await;
        if wanted.ignore_parked {
            shared.parked.mark(&event.camera, event.id, &mut closer);
            // A parked car seen closer only (at night) keeps its place.
            shared.parked.seen_closer(
                &event.camera,
                jiff::Timestamp::now().as_millisecond(),
                &super::parked::vehicles(&closer),
            );
        }
        objects.extend(closer);
        let mut objects = new_kinds(&known, objects);
        // The first picture with an object the camera wants described goes
        // to the vision model: with the second opinion, before anything is
        // announced (a person it does not see is left out); otherwise in
        // the background, the description following the objects.
        let mut description = None;
        if !looked
            && !any_counts(&known)
            && wants_vision(&wanted, &objects)
            && let Some(vision) = shared.vision()
        {
            looked = true;
            if wanted.vision_check {
                if let Some(answer) = ask_vision(
                    &vision,
                    &event.camera,
                    event.id,
                    &jpeg,
                    vision_language(shared),
                )
                .await
                {
                    if answer.person == Some(false) && objects.iter().any(counted_person) {
                        info!(camera = %event.camera, id = event.id, picture, "person not seen by the vision model: left out");
                        objects.retain(|o| !counted_person(o));
                    }
                    if any_counts(&objects) {
                        description = Some(answer.description).filter(|d| !d.is_empty());
                    } else {
                        // Nothing left: a later picture gets a new look.
                        looked = false;
                    }
                }
            } else {
                let (db, done, camera, id) =
                    (db.clone(), done.clone(), event.camera.clone(), event.id);
                let (jpeg, language) = (jpeg.clone(), vision_language(shared));
                tokio::spawn(async move {
                    let Some(answer) = ask_vision(&vision, &camera, id, &jpeg, language).await
                    else {
                        return;
                    };
                    if !answer.description.is_empty() {
                        store_description(&db, &done, camera, id, answer.description, jpeg).await;
                    }
                });
            }
        }
        if !objects.is_empty() {
            let labels: Vec<&str> = objects.iter().map(|o| o.label.as_str()).collect();
            info!(camera = %event.camera, id = event.id, picture, objects = ?labels, ms, "objects recognized");
            if picture > 1 && !any_counts(&known) && any_counts(&objects) {
                // The thumbnail shows what was recognized (boxes match it).
                if let Err(e) = db.set_thumbnail(event, &jpeg).await {
                    warn!(camera = %event.camera, error = %e, "cannot store event thumbnail");
                }
                let _ = shared.engine.events.send(NvrEvent::Snapshot {
                    camera: event.camera.clone(),
                    jpeg: jpeg.clone(),
                });
            }
            let plates = shared
                .ai_settings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .0
                .plates;
            // Not the plates of parked vehicles, read before.
            if plates && super::plates::has_vehicle(&objects) && any_counts(&objects) {
                super::plates::read(
                    shared,
                    &event.camera,
                    &mut objects,
                    &jpeg,
                    &wanted.mask_rects(),
                )
                .await;
            }
            // With those found before, and what the camera detected
            // itself.
            let first = !any_counts(&known);
            known.extend(objects.iter().cloned());
            let mut stored = known.clone();
            if let Ok(Some(now)) = db.event(event.id).await {
                add_camera_objects(
                    &mut stored,
                    now.objects.into_iter().filter(|o| o.by_camera).collect(),
                );
            }
            if let Err(e) = db.set_objects(event.id, &stored).await {
                warn!(camera = %event.camera, error = %e, "cannot store recognized objects");
                return;
            }
            // Before the « Personne » sensor turns on: an automation started
            // by it finds the picture already there.
            object_pictures(shared, &event.camera, &jpeg, &objects).await;
            let _ = done
                .send(EventUpdate::Objects {
                    camera: event.camera.clone(),
                    id: event.id,
                    objects: known.clone(),
                })
                .await;
            if let Some(description) = description.take() {
                store_description(
                    db,
                    done,
                    event.camera.clone(),
                    event.id,
                    description,
                    jpeg.clone(),
                )
                .await;
            }
            if !first {
                debug!(camera = %event.camera, id = event.id, picture, "new kind of object in the event");
            }
        } else if !any_counts(&known) {
            debug!(camera = %event.camera, id = event.id, picture, ms, "nothing recognized");
        }
        let next = if any_counts(&known) {
            // Objects found: only the slow watch while the event lasts.
            watch
        } else {
            // Nothing yet, or only parked vehicles: the series goes on.
            next_picture(series, max_pictures, interval, watch)
        };
        let Some(wait) = next else {
            return;
        };
        let again = tokio::select! {
            () = tokio::time::sleep(wait) => false,
            () = nudge.notified() => true,
        };
        if again {
            // A new series: the pictures come at `interval` again.
            debug!(camera = %event.camera, id = event.id, picture, "new motion: new pictures at once");
            series = 0;
        }
        // Stop with the event.
        match db.event(event.id).await {
            Ok(Some(e)) if e.end_ms.is_none() => {}
            _ => return,
        }
        jpeg = match event_picture(shared, &event.camera, &wanted, tap).await {
            Ok(j) => j,
            Err(e) => {
                debug!(camera = %event.camera, error = %e, "no picture to analyse");
                return;
            }
        };
    }
}

/// Whether the camera sends a picture with `objects` to the vision model:
/// it asks for it, and one of the objects (not parked) is of a kind it
/// chose (any kind when it chose none).
fn wants_vision(wanted: &MotionSettings, objects: &[DetectedObject]) -> bool {
    wanted.vision
        && objects.iter().any(|o| {
            o.counts()
                && (wanted.vision_objects.is_empty() || wanted.vision_objects.contains(&o.label))
        })
}

/// A person found by the recognition (not reported by the camera itself),
/// that counts.
fn counted_person(o: &DetectedObject) -> bool {
    o.label == "person" && o.counts() && !o.by_camera
}

/// Language of the descriptions: that of RustNVR (Paramètres → Langue).
fn vision_language(shared: &Shared) -> String {
    shared
        .general()
        .language
        .unwrap_or_else(|| crate::texts::DEFAULT_LANGUAGE.to_owned())
}

/// What the vision model says of `jpeg`; `None` (logged) when it cannot
/// answer or the hourly limit is reached: the event goes on without it.
async fn ask_vision(
    vision: &rustnvr_ai::vision::Vision,
    camera: &CameraId,
    id: i64,
    jpeg: &[u8],
    language: String,
) -> Option<rustnvr_ai::vision::VisionAnswer> {
    let started = std::time::Instant::now();
    match vision.look(jpeg, &language).await {
        Ok(Some(answer)) => {
            let ms = started.elapsed().as_millis() as u64;
            info!(%camera, id, person = ?answer.person, ms, "event described by the vision model");
            Some(answer)
        }
        Ok(None) => {
            debug!(%camera, id, "hourly limit of the vision model reached: no description");
            None
        }
        Err(e) => {
            warn!(%camera, id, error = %e, "vision model failed");
            None
        }
    }
}

/// Describes event `id` now with the vision model, from its picture (the
/// interface, the API): the sentence, stored.
pub(super) async fn describe_event(shared: &Arc<Shared>, id: i64) -> Result<String, ControlError> {
    let vision = shared.vision().ok_or_else(|| {
        ControlError::Invalid(
            "aucun modèle de vision n'est réglé (Paramètres → Intelligence artificielle)".into(),
        )
    })?;
    let db = shared
        .database
        .as_ref()
        .ok_or_else(|| ControlError::Internal("no database".into()))?;
    let path = db
        .thumbnail_path(id)
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?
        .ok_or_else(|| ControlError::NotFound(format!("no picture for event {id}")))?;
    let jpeg = tokio::fs::read(&path)
        .await
        .map_err(|e| ControlError::Internal(format!("cannot read the event picture: {e}")))?;
    match vision.look(&jpeg, &vision_language(shared)).await {
        Ok(Some(answer)) if !answer.description.is_empty() => {
            db.set_description(id, Some(&answer.description))
                .await
                .map_err(|e| ControlError::Internal(e.to_string()))?;
            info!(id, "event described by the vision model on demand");
            // The « description » webhooks, as for one written by itself.
            if let Ok(Some(event)) = db.event(id).await {
                let _ = shared.engine.events.send(NvrEvent::Described {
                    event,
                    picture: Bytes::from(jpeg),
                });
            }
            Ok(answer.description)
        }
        Ok(Some(_)) => Err(ControlError::Invalid(
            "le modèle de vision n'a rien répondu".into(),
        )),
        Ok(None) => Err(ControlError::Invalid(
            "limite d'images par heure du modèle de vision atteinte".into(),
        )),
        Err(e) => Err(ControlError::Invalid(format!("modèle de vision : {e}"))),
    }
}

/// The models of the vision service of `input` (the settings form): with
/// the key typed in, or the stored one for the same service and address.
pub(super) async fn vision_models(
    shared: &Arc<Shared>,
    input: rustnvr_api::VisionModelsInput,
) -> Result<Vec<String>, ControlError> {
    let previous = shared
        .ai_settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .0
        .clone();
    let mut asked = AiConfig {
        vision: Some(rustnvr_core::config::VisionConfig {
            provider: input.provider,
            url: input.url.filter(|u| !u.trim().is_empty()),
            // Not used to list; the settings need one.
            model: "list".into(),
            api_key: input.api_key.filter(|k| !k.is_empty()),
            api_key_env: input.api_key_env.filter(|v| !v.trim().is_empty()),
            timeout_seconds: 15,
            prompt: None,
            max_per_hour: 0,
            keep_alive_minutes: 0,
        }),
        ..AiConfig::default()
    };
    keep_vision_key(&previous, &mut asked);
    let Some(config) = asked.vision else {
        return Err(ControlError::Internal("vision settings lost".into()));
    };
    // A key variable named through the API must be a namespaced recognition
    // key, or the one already stored for this same service and address.
    if let Some(name) = config
        .api_key_env
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        let legacy_ok = previous.vision.as_ref().is_some_and(|pv| {
            pv.api_key_env.as_deref().map(str::trim) == Some(name)
                && pv.provider == config.provider
                && pv.base_url() == config.base_url()
        });
        super::secret_env::check_ai_key_env_api(name, legacy_ok)?;
    }
    let vision = rustnvr_ai::vision::Vision::from_config(&config, |n| std::env::var(n).ok())
        .map_err(|e| ControlError::Invalid(format!("modèle de vision : {e}")))?;
    vision
        .models()
        .await
        .map_err(|e| ControlError::Invalid(format!("liste des modèles impossible : {e}")))
}

/// Stores the description of event `id` and announces it.
async fn store_description(
    db: &Database,
    done: &mpsc::Sender<EventUpdate>,
    camera: CameraId,
    id: i64,
    description: String,
    picture: Bytes,
) {
    if let Err(e) = db.set_description(id, Some(&description)).await {
        warn!(%camera, error = %e, "cannot store the event description");
        return;
    }
    let _ = done
        .send(EventUpdate::Description {
            camera,
            id,
            description,
            picture,
        })
        .await;
}

/// The objects of `found` of a kind (label) that `known` does not have
/// yet: what a later picture of an event adds to it. A car driving away is
/// new after the same car parked.
fn new_kinds(known: &[DetectedObject], found: Vec<DetectedObject>) -> Vec<DetectedObject> {
    found
        .into_iter()
        .filter(|o| {
            !known
                .iter()
                .any(|k| k.label == o.label && k.parked == o.parked)
        })
        .collect()
}

/// Whether `objects` has one that counts (not a parked vehicle).
fn any_counts(objects: &[DetectedObject]) -> bool {
    objects.iter().any(DetectedObject::counts)
}

/// Width of the zoomed picture given to the AI: the square around the
/// motion is at least 416 pixels of the main stream, kept at that size or
/// shrunk to this.
const ZOOM_WIDTH: u32 = 640;

/// Objects recognized on a closer look at what moves (`ai.zoom`): a square
/// of the main stream around the latest motion of `camera`
/// ([`rustnvr_motion::zoom_region`]), analysed when none of the objects
/// `found` on the whole picture covers that motion (a car parked elsewhere,
/// or a bush taken for one, must not hide the cat crossing the terrace).
/// Their boxes are given back in fractions of the whole picture, as if
/// found there. Empty when the setting is off, the motion is large, unknown
/// or already explained, or nothing is found.
#[allow(clippy::too_many_arguments)]
async fn zoom_in(
    shared: &Shared,
    ai: &rustnvr_ai::Analyzer,
    camera: &CameraId,
    event: i64,
    picture: u32,
    wanted: &MotionSettings,
    night: Option<bool>,
    found: &[DetectedObject],
) -> Vec<DetectedObject> {
    let on = shared
        .ai_settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .0
        .zoom;
    if !on {
        return Vec::new();
    }
    let (area, main) = {
        let state = shared.state.lock().await;
        let Some(rt) = state.running.get(camera) else {
            return Vec::new();
        };
        (
            rt.motion.as_ref().and_then(|m| *m.area.borrow()),
            rt.live.clone(),
        )
    };
    let Some(area) = area else {
        debug!(%camera, id = event, picture, "no motion area to look closer at");
        return Vec::new();
    };
    if found
        .iter()
        .any(|o| o.bbox.is_none_or(|b| overlaps(b, area)))
    {
        return Vec::new();
    }
    let masks = wanted.mask_rects();
    let (jpeg, region) =
        match rustnvr_motion::zoomed_jpeg(&shared.ffmpeg, &main, area, ZOOM_WIDTH, &masks).await {
            Ok(Some(zoomed)) => zoomed,
            Ok(None) => {
                debug!(%camera, id = event, picture, ?area, "motion too large to look closer at");
                return Vec::new();
            }
            Err(e) => {
                debug!(%camera, error = %e, "no zoomed picture");
                return Vec::new();
            }
        };
    let started = std::time::Instant::now();
    let analysed = ai.analyze(&jpeg, night).await;
    rustnvr_core::usage::ai_analysis(camera, started.elapsed());
    let found = match analysed {
        Ok(found) => found,
        Err(e) => {
            debug!(%camera, error = %e, "object recognition failed on the zoomed picture");
            return Vec::new();
        }
    };
    let whole = found
        .iter()
        .cloned()
        .map(|mut o| {
            o.bbox = o.bbox.map(|b| unzoom(b, region));
            o
        })
        .collect();
    let objects = place(whole, wanted);
    let ms = started.elapsed().as_millis() as u64;
    keep_picture(
        shared,
        camera,
        &jpeg,
        Capture {
            at_ms: jiff::Timestamp::now().as_millisecond(),
            event: Some(event),
            picture: Some(picture),
            line: None,
            provider: ai.provider().to_owned(),
            ms,
            night_vision: night,
            found,
            kept: objects.iter().map(|o| o.label.clone()).collect(),
        },
    );
    if objects.is_empty() {
        debug!(%camera, id = event, picture, ms, ?region, "nothing recognized on the zoomed picture either");
    } else {
        let labels: Vec<&str> = objects.iter().map(|o| o.label.as_str()).collect();
        info!(%camera, id = event, picture, objects = ?labels, ms, "objects recognized on a zoomed picture");
    }
    objects
}

/// A person whose box is at most this high (fraction of the picture) is
/// small for `confirm_people`: someone far from the camera, a few dozen
/// pixels once the picture is shrunk for the model. A person nearer is
/// seen well enough on the whole picture.
const SMALL_PERSON: f32 = 0.35;

/// Whether `o` is a person recognized by RustNVR small enough to be looked
/// at again (`confirm_people`).
fn small_person(o: &DetectedObject) -> bool {
    o.label == "person"
        && !o.by_camera
        && o.bbox.is_some_and(|[_, y1, _, y2]| y2 - y1 <= SMALL_PERSON)
}

/// Whether one of the objects `found` on the zoomed `region` is a person
/// sharing some surface with `bbox` (fractions of the whole picture).
fn person_found_again(found: &[DetectedObject], region: [f32; 4], bbox: [f32; 4]) -> bool {
    found
        .iter()
        .any(|f| f.label == "person" && f.bbox.is_none_or(|b| overlaps(unzoom(b, region), bbox)))
}

/// With `confirm_people` set for the camera: each small person of
/// `objects` ([`small_person`]) is looked at again on a square of the main
/// stream around it, and dropped when the recognition does not find a
/// person there again (a post or a dark shape taken for someone far away).
/// A person stays when the closer look cannot be made (no picture, the
/// stream too small for a zoom to help, recognition failure): this check
/// only removes what it saw to be wrong.
#[allow(clippy::too_many_arguments)]
async fn confirm_people(
    shared: &Shared,
    ai: &rustnvr_ai::Analyzer,
    camera: &CameraId,
    event: i64,
    picture: u32,
    wanted: &MotionSettings,
    night: Option<bool>,
    objects: Vec<DetectedObject>,
) -> Vec<DetectedObject> {
    if !wanted.confirm_people || !objects.iter().any(small_person) {
        return objects;
    }
    let main = {
        let state = shared.state.lock().await;
        state.running.get(camera).map(|rt| rt.live.clone())
    };
    let Some(main) = main else {
        return objects;
    };
    let masks = wanted.mask_rects();
    let mut kept = Vec::with_capacity(objects.len());
    for o in objects {
        let Some(bbox) = o.bbox.filter(|_| small_person(&o)) else {
            kept.push(o);
            continue;
        };
        let (jpeg, region) = match rustnvr_motion::zoomed_jpeg(
            &shared.ffmpeg,
            &main,
            bbox,
            ZOOM_WIDTH,
            &masks,
        )
        .await
        {
            Ok(Some(zoomed)) => zoomed,
            Ok(None) => {
                debug!(%camera, id = event, picture, ?bbox, "person too large to look closer at");
                kept.push(o);
                continue;
            }
            Err(e) => {
                debug!(%camera, error = %e, "no zoomed picture to confirm a person");
                kept.push(o);
                continue;
            }
        };
        let started = std::time::Instant::now();
        let analysed = ai.analyze(&jpeg, night).await;
        rustnvr_core::usage::ai_analysis(camera, started.elapsed());
        let found = match analysed {
            Ok(found) => found,
            Err(e) => {
                debug!(%camera, error = %e, "object recognition failed while confirming a person");
                kept.push(o);
                continue;
            }
        };
        let ms = started.elapsed().as_millis() as u64;
        let again = person_found_again(&found, region, bbox);
        keep_picture(
            shared,
            camera,
            &jpeg,
            Capture {
                at_ms: jiff::Timestamp::now().as_millisecond(),
                event: Some(event),
                picture: Some(picture),
                line: None,
                provider: ai.provider().to_owned(),
                ms,
                night_vision: night,
                found,
                kept: if again {
                    vec![o.label.clone()]
                } else {
                    Vec::new()
                },
            },
        );
        if again {
            debug!(%camera, id = event, picture, ms, ?bbox, "small person confirmed on a closer look");
            kept.push(o);
        } else {
            info!(%camera, id = event, picture, ms, score = o.score, ?bbox, "small person not found again on a closer look: left out");
        }
    }
    kept
}

/// Whether two boxes (`[x1, y1, x2, y2]`) share some surface.
fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// A box found on the zoomed `region` (fractions of it) in fractions of the
/// whole picture.
fn unzoom(b: [f32; 4], region: [f32; 4]) -> [f32; 4] {
    let [rx1, ry1, rx2, ry2] = region;
    let (w, h) = (rx2 - rx1, ry2 - ry1);
    [
        rx1 + b[0] * w,
        ry1 + b[1] * h,
        rx1 + b[2] * w,
        ry1 + b[3] * h,
    ]
}

/// The delay before the picture after `picture` (1 for the first) when
/// nothing was recognized: `interval` up to `max_pictures`, then `watch`;
/// `None` to stop.
fn next_picture(
    picture: u32,
    max_pictures: u32,
    interval: Duration,
    watch: Option<Duration>,
) -> Option<Duration> {
    if picture < max_pictures {
        Some(interval)
    } else {
        watch
    }
}

/// Announces, for each kind of recognized object, the picture with the boxes
/// of the objects of that kind (MQTT `<camera>/<label>/snapshot`). Nothing is
/// drawn while MQTT is off.
async fn object_pictures(
    shared: &Shared,
    camera: &CameraId,
    jpeg: &Bytes,
    objects: &[DetectedObject],
) {
    if shared.mqtt.lock().await.handle.is_none() {
        return;
    }
    let mut labels: Vec<&str> = objects.iter().map(|o| o.label.as_str()).collect();
    labels.sort_unstable();
    labels.dedup();
    for label in labels {
        let boxes: Vec<[f32; 4]> = objects
            .iter()
            .filter(|o| o.label == label)
            .filter_map(|o| o.bbox)
            .collect();
        match boxed_jpeg(&shared.ffmpeg, jpeg.clone(), &boxes).await {
            Ok(picture) => {
                let _ = shared.engine.events.send(NvrEvent::ObjectSnapshot {
                    camera: camera.clone(),
                    label: label.to_owned(),
                    jpeg: picture,
                });
            }
            Err(e) => warn!(%camera, label, error = %e, "cannot draw the recognized objects"),
        }
    }
}

/// Stores the detection settings of a camera and restarts its detection.
pub(super) async fn set_motion(
    shared: &Arc<Shared>,
    raw_id: &str,
    settings: MotionSettings,
) -> Result<(), ControlError> {
    let problems = settings.problems();
    if !problems.is_empty() {
        return Err(ControlError::Invalid(problems.join("; ")));
    }
    let db = shared.database.as_ref().ok_or_else(|| {
        ControlError::Internal(
            "base de données indisponible : la détection ne peut pas être configurée".into(),
        )
    })?;
    let mut guard = shared.state.lock().await;
    let state: &mut State = &mut guard;
    let id = state
        .configs
        .iter()
        .find(|c| c.id.as_str() == raw_id)
        .map(|c| c.id.clone())
        .ok_or_else(|| ControlError::NotFound(format!("aucune caméra {raw_id:?}")))?;
    db.set_motion_settings(&id, &settings)
        .await
        .map_err(|e| ControlError::Internal(e.to_string()))?;
    let enabled = settings.enabled;
    // Muting the notifications, the time-lapse, the camera photo or the
    // detections of the camera alone leave the detection running.
    let restart = state.motion.get(&id).is_none_or(|old| {
        let mut same = old.clone();
        same.mute_notifications = settings.mute_notifications;
        same.timelapse = settings.timelapse;
        same.timelapses.clone_from(&settings.timelapses);
        same.camera_photo = settings.camera_photo;
        same.objects_required = settings.objects_required;
        same.drop_video_without_objects = settings.drop_video_without_objects;
        same.onvif_detections.clone_from(&settings.onvif_detections);
        same.detected_by = settings.detected_by;
        same.no_ai = settings.no_ai;
        same != settings || old.motion_analysed() != settings.motion_analysed()
    });
    state.motion.insert(id.clone(), settings);
    if restart && let Some(rt) = state.running.get_mut(&id) {
        if let Some(old) = rt.motion.take() {
            old.stop().await;
        }
        shared.engine.start_motion(rt, state.motion.get(&id));
    }
    info!(camera = %id, enabled, "motion detection settings changed");
    shared.publish(state);
    let _ = shared.engine.events.send(NvrEvent::MotionSettingsChanged {
        camera: id,
        enabled,
    });
    Ok(())
}

/// What the interface shows of the MQTT settings and connection.
pub(super) async fn mqtt_view(shared: &Arc<Shared>) -> MqttView {
    let rt = shared.mqtt.lock().await;
    let c = &rt.config;
    let status = rt
        .handle
        .as_ref()
        .map(|h| h.status.borrow().clone())
        .unwrap_or_default();
    MqttView {
        enabled: c.enabled,
        host: c.host.clone(),
        port: c.port,
        tls: c.tls,
        ca_file: c.ca_file.as_ref().map(|p| p.display().to_string()),
        username: c.username.clone(),
        has_password: c.password.as_ref().is_some_and(|p| !p.is_empty())
            || c.password_env.is_some(),
        client_id: c.client_id.clone(),
        topic_prefix: c.topic_prefix.clone(),
        discovery: c.discovery,
        discovery_prefix: c.discovery_prefix.clone(),
        clips: c.clips.clone(),
        managed: rt.managed,
        connected: status.connected,
        error: if c.enabled {
            status.error.or_else(|| {
                rt.handle
                    .is_none()
                    .then(|| "client MQTT non démarré (réglages invalides ?)".to_owned())
            })
        } else {
            None
        },
    }
}

/// Chooses the MQTT password to store from the interface input. A non-empty
/// password replaces the stored one, an empty string clears it, and an
/// omitted password (`None`) keeps the stored one only when `keep_allowed`
/// (the broker address, user and encryption are unchanged). When a secret is
/// stored, the password is omitted and `keep_allowed` is false, the request
/// is rejected (`Invalid`) rather than silently dropping the secret: the
/// operator is asked to type it again, so it is never sent to a new broker a
/// retarget points at, nor sent in clear after TLS is turned off.
fn mqtt_password(
    input: Option<Secret>,
    keep_allowed: bool,
    previous: &MqttConfig,
) -> Result<(Option<Secret>, Option<String>), ControlError> {
    match input {
        Some(p) if p.is_empty() => Ok((None, None)),
        Some(p) => Ok((Some(p), None)),
        None => {
            let stored = previous.password.as_ref().is_some_and(|p| !p.is_empty())
                || previous.password_env.is_some();
            if !stored {
                Ok((None, None))
            } else if keep_allowed {
                Ok((previous.password.clone(), previous.password_env.clone()))
            } else {
                Err(ControlError::Invalid(
                    "la connexion au broker MQTT a changé (adresse, utilisateur, \
                     chiffrement ou certificat) : saisissez à nouveau le mot de passe \
                     (ou cochez « Supprimer le mot de passe enregistré »)"
                        .into(),
                ))
            }
        }
    }
}

/// Validates, stores and applies MQTT settings from the interface.
pub(super) async fn set_mqtt(shared: &Arc<Shared>, input: MqttInput) -> Result<(), ControlError> {
    let path = shared.managed_mqtt_file.clone().ok_or_else(|| {
        ControlError::Internal("no configuration file to store settings next to".into())
    })?;
    let mut rt = shared.mqtt.lock().await;
    let previous = rt.config.clone();
    let username = input
        .username
        .map(|u| u.trim().to_owned())
        .filter(|u| !u.is_empty());
    let ca_file = input
        .ca_file
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from);
    // The stored password may be reused for an omitted one only when the
    // broker it would be sent to is unchanged: same host, port and user, TLS
    // not turned off (it would then travel in clear) and the same CA file.
    // Without a user name no password is sent at all, so the question is moot.
    // If the connection changed and a password was stored, `mqtt_password`
    // rejects the request so the operator types it again rather than having
    // it silently dropped (and the camera fail to connect) or leaked.
    let keep_allowed = username.is_none()
        || (input.host.trim().eq_ignore_ascii_case(&previous.host)
            && input.port == previous.port
            && username.as_deref() == previous.username.as_deref()
            && !(previous.tls && !input.tls)
            && ca_file == previous.ca_file);
    let (password, password_env) = mqtt_password(input.password, keep_allowed, &previous)?;
    let config = MqttConfig {
        enabled: input.enabled,
        host: input.host.trim().to_owned(),
        port: input.port,
        tls: input.tls,
        ca_file,
        password: username.as_ref().and(password),
        password_env: username.as_ref().and(password_env),
        username,
        client_id: input.client_id.trim().to_owned(),
        topic_prefix: input.topic_prefix.trim().to_owned(),
        discovery: input.discovery,
        discovery_prefix: input.discovery_prefix.trim().to_owned(),
        clips: match input.clips {
            Some(mut clips) => {
                clips.base_url = clips
                    .base_url
                    .map(|u| u.trim().to_owned())
                    .filter(|u| !u.is_empty());
                clips
            }
            None => previous.clips.clone(),
        },
    };
    let problems = config.problems(|n| std::env::var(n).ok());
    if !problems.is_empty() {
        return Err(ControlError::Invalid(problems.join("; ")));
    }
    mqtt_store::save(&path, &config).map_err(|e| {
        warn!(path = %path.display(), error = %e, "cannot save MQTT settings");
        ControlError::Internal(format!("cannot write {}: {e}", path.display()))
    })?;
    rt.config = config;
    rt.managed = true;
    if let Some(old) = rt.handle.take() {
        old.stop().await;
    }
    rt.handle = start_mqtt(shared, &rt.config, mqtt_names(shared).await);
    info!(enabled = rt.config.enabled, broker = %format!("{}:{}", rt.config.host, rt.config.port), "MQTT settings changed from the web interface");
    Ok(())
}

/// (Re)starts the MQTT client with the current settings.
pub(super) async fn restart_mqtt(shared: &Arc<Shared>) {
    let names = mqtt_names(shared).await;
    let mut rt = shared.mqtt.lock().await;
    if let Some(old) = rt.handle.take() {
        old.stop().await;
    }
    rt.handle = start_mqtt(shared, &rt.config, names);
}

/// The Home Assistant names in the language of RustNVR (files read off the
/// runtime).
async fn mqtt_names(shared: &Arc<Shared>) -> rustnvr_mqtt::Names {
    let language = shared.general().language;
    let dir = shared.lang_dir();
    tokio::task::spawn_blocking(move || {
        crate::texts::home_assistant_names(language.as_deref(), dir.as_deref())
    })
    .await
    .unwrap_or_default()
}

fn start_mqtt(
    shared: &Arc<Shared>,
    config: &MqttConfig,
    names: rustnvr_mqtt::Names,
) -> Option<MqttHandle> {
    if !config.enabled {
        return None;
    }
    match MqttSettings::from_config(config, |n| std::env::var(n).ok()) {
        Ok(mut settings) => {
            settings.names = names;
            info!(broker = %format!("{}:{}", settings.host, settings.port), discovery = settings.discovery_prefix.is_some(), "starting MQTT client");
            tokio::spawn(check_loudspeakers(Arc::downgrade(shared)));
            Some(spawn_mqtt(
                settings,
                Arc::new(MqttBridge(Arc::downgrade(shared))),
                &shared.engine.events,
                CancellationToken::new(),
            ))
        }
        Err(e) => {
            warn!(error = %e, "MQTT not started");
            None
        }
    }
}

/// Asks each camera whether it has a loudspeaker RustNVR can use, so that
/// Home Assistant offers its messages without anyone opening its live view
/// first. Once, some seconds after the MQTT client started (the cameras
/// connect meanwhile); a camera that changes is announced again by itself.
async fn check_loudspeakers(shared: Weak<Shared>) {
    tokio::time::sleep(Duration::from_secs(20)).await;
    let (cameras, api) = {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let Some(api) = shared.api.get().cloned() else {
            return;
        };
        let state = shared.state.lock().await;
        let cameras: Vec<String> = state
            .configs
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.id.to_string())
            .collect();
        (cameras, api)
    };
    for camera in cameras {
        let loudspeaker = api.check_loudspeaker(&camera).await;
        debug!(camera, loudspeaker, "loudspeaker checked");
    }
}

/// The NVR as seen by the MQTT client. Weak: the client must not keep the
/// NVR alive.
struct MqttBridge(Weak<Shared>);

/// Longest manual event (seconds), as `ON` on MQTT.
pub(super) const MAX_MANUAL_EVENT_SECONDS: u32 = 3600;

/// Starts an event of `seconds` on `camera` (MQTT, the API, the MCP
/// server); its identifier, or why it was not created (French).
pub(super) async fn manual_event(
    shared: &Arc<Shared>,
    camera: CameraId,
    seconds: u32,
) -> Result<i64, String> {
    let manual = shared
        .manual
        .clone()
        .ok_or("base de données indisponible : pas d'événements")?;
    {
        let state = shared.state.lock().await;
        let rt = state
            .running
            .get(&camera)
            .ok_or_else(|| format!("caméra {camera} inconnue ou désactivée"))?;
        if !rt.stream.state.borrow().is_streaming() {
            return Err(format!("caméra {camera} hors ligne"));
        }
    }
    let (reply, answer) = tokio::sync::oneshot::channel();
    manual
        .send(Manual {
            camera,
            seconds,
            reply,
        })
        .await
        .map_err(|_| "NVR arrêté")?;
    answer.await.map_err(|_| "NVR arrêté")?
}

impl NvrView for MqttBridge {
    fn cameras(&self) -> BoxFuture<'_, Vec<CameraView>> {
        Box::pin(async move {
            let Some(shared) = self.0.upgrade() else {
                return Vec::new();
            };
            // Before locking the state (the counts read it too).
            let presence = presence_counts(&shared).await;
            let api = shared.api.get().cloned();
            let sounds: Vec<SoundView> = match &api {
                Some(api) => api
                    .sound_list()
                    .await
                    .into_iter()
                    .map(|s| SoundView {
                        id: s.id,
                        name: s.name,
                        builtin: s.builtin,
                    })
                    .collect(),
                None => Vec::new(),
            };
            let speech = api.is_some() && shared.speech.ready(&shared.language()).await;
            let state = shared.state.lock().await;
            state
                .configs
                .iter()
                .map(|c| {
                    let rt = state.running.get(&c.id);
                    CameraView {
                        id: c.id.clone(),
                        name: c.name.clone().unwrap_or_else(|| c.id.to_string()),
                        online: rt.is_some_and(|r| r.stream.state.borrow().is_streaming()),
                        recording: c.enabled && c.record.enabled,
                        record_mode: c.record.mode,
                        motion_enabled: state.motion.get(&c.id).is_some_and(|m| m.enabled),
                        motion_active: rt
                            .and_then(|r| r.motion.as_ref())
                            .is_some_and(|m| m.status.borrow().active),
                        audio_enabled: c.record.audio,
                        active: c.enabled && !state.paused.contains(&c.id),
                        notifications: !state
                            .motion
                            .get(&c.id)
                            .is_some_and(|m| m.mute_notifications),
                        onvif: c.onvif.is_some(),
                        night: state.night.get(&c.id).copied(),
                        device: shared.ptz.device(c.id.as_str()).map(|d| {
                            rustnvr_mqtt::DeviceView {
                                manufacturer: d.manufacturer,
                                model: d.model,
                                firmware: d.firmware,
                                serial: d.serial,
                            }
                        }),
                        person_detection: shared.ai().is_some(),
                        presence: presence
                            .iter()
                            .filter(|(cam, _, _)| *cam == c.id)
                            .map(|(_, line, n)| (line.clone(), *n))
                            .collect(),
                        ptz_presets: if c.onvif.is_some() {
                            shared.ptz.preset_names(c.id.as_str())
                        } else {
                            Vec::new()
                        },
                        ptz: c.onvif.is_some() && shared.ptz.is_motorised(c.id.as_str()),
                        sounds: if api
                            .as_ref()
                            .is_some_and(|a| a.has_loudspeaker(c.id.as_str()))
                        {
                            sounds.clone()
                        } else {
                            Vec::new()
                        },
                        speech: speech
                            && api
                                .as_ref()
                                .is_some_and(|a| a.has_loudspeaker(c.id.as_str())),
                        counters: match state.motion.get(&c.id) {
                            Some(m) if shared.ai().is_some() => m.counters(),
                            _ => Vec::new(),
                        },
                        keep_counts: state.motion.get(&c.id).is_some_and(|m| m.keep_counts),
                    }
                })
                .collect()
        })
    }

    fn system(&self) -> BoxFuture<'_, SystemView> {
        Box::pin(async move {
            let Some(shared) = self.0.upgrade() else {
                return SystemView::default();
            };
            let (online, dir) = {
                let state = shared.state.lock().await;
                let online = state
                    .running
                    .values()
                    .filter(|r| r.stream.state.borrow().is_streaming())
                    .count();
                (online, state.storage.local_dir.clone())
            };
            let disk = tokio::task::spawn_blocking(move || rustnvr_api::storage::disk_usage(&dir))
                .await
                .ok()
                .flatten();
            SystemView {
                cameras_online: online,
                disk_used_percent: disk
                    .filter(|d| d.total_bytes > 0)
                    .map(|d| (d.used_bytes as f64 * 100.0 / d.total_bytes as f64) as f32),
                low_space: !shared
                    .low_space
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty(),
                storage_problem: !shared
                    .storage_problems
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty(),
                backup_problem: shared.backup_jobs.problem(),
                last_backup_ms: shared.backup_jobs.last_success_ms(),
                detection_paused: shared
                    .engine
                    .detection_paused
                    .load(std::sync::atomic::Ordering::Relaxed),
            }
        })
    }

    fn set_motion_enabled(
        &self,
        camera: CameraId,
        enabled: bool,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            let controller = Controller(shared.clone());
            let mut settings = controller
                .motion(camera.to_string())
                .await
                .map_err(|e| e.to_string())?;
            if settings.enabled == enabled {
                return Ok(());
            }
            settings.enabled = enabled;
            if settings.motion_analysed() && !shared.ffmpeg_ok {
                return Err("FFmpeg indisponible".to_owned());
            }
            set_motion(&shared, camera.as_str(), settings)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn set_audio_enabled(
        &self,
        camera: CameraId,
        enabled: bool,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            Controller(shared)
                .set_audio(camera.to_string(), enabled)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn set_camera_active(
        &self,
        camera: CameraId,
        active: bool,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            Controller(shared)
                .set_camera_paused(camera.to_string(), !active)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn set_notifications(
        &self,
        camera: CameraId,
        enabled: bool,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            let mut settings = Controller(shared.clone())
                .motion(camera.to_string())
                .await
                .map_err(|e| e.to_string())?;
            if settings.mute_notifications == !enabled {
                return Ok(());
            }
            settings.mute_notifications = !enabled;
            set_motion(&shared, camera.as_str(), settings)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn reset_presence(&self, camera: CameraId, label: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            // The topic level of a line is its name made topic-safe.
            let line = presence_lines(&shared)
                .await
                .into_iter()
                .find(|(c, l)| *c == camera && rustnvr_mqtt::topic_label(l) == label)
                .map(|(_, l)| l)
                .ok_or_else(|| format!("aucune ligne de présence {label:?}"))?;
            reset_presence(&shared, &camera, &line)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn ptz_goto(&self, camera: CameraId, name: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            super::ptz::goto_name(&shared, camera.as_str(), &name)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn ptz_step(
        &self,
        camera: CameraId,
        step: rustnvr_mqtt::PtzStep,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            let (pan, tilt, zoom) = step.velocity();
            super::ptz::step(&shared, camera.as_str(), pan, tilt, zoom)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn set_record_mode(
        &self,
        camera: CameraId,
        mode: Option<RecordMode>,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            super::set_record_mode(&shared, camera.as_str(), mode)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn manual_event(&self, camera: CameraId, seconds: u32) -> BoxFuture<'_, Result<i64, String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            manual_event(&shared, camera, seconds).await
        })
    }

    fn end_manual_events(&self, camera: CameraId) -> BoxFuture<'_, Result<usize, String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            let manual = shared
                .manual
                .clone()
                .ok_or("base de données indisponible : pas d'événements")?;
            let (reply, answer) = tokio::sync::oneshot::channel();
            manual
                .send(Manual {
                    camera,
                    seconds: 0,
                    reply,
                })
                .await
                .map_err(|_| "NVR arrêté")?;
            let n = answer.await.map_err(|_| "NVR arrêté")??;
            Ok(usize::try_from(n).unwrap_or(0))
        })
    }

    fn reboot_camera(&self, camera: CameraId) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            Controller(shared)
                .reboot_camera(camera.to_string())
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }

    fn capture(&self, camera: CameraId) -> BoxFuture<'_, Result<Vec<u8>, String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            if !shared.ffmpeg_ok {
                return Err("FFmpeg indisponible".to_owned());
            }
            let tap = {
                let state = shared.state.lock().await;
                state.running.get(&camera).map(|rt| rt.live.clone())
            }
            .ok_or_else(|| format!("caméra {camera} inconnue ou désactivée"))?;
            let masks = camera_settings(&shared, &camera).await.mask_rects();
            let jpeg = snapshot_jpeg(&shared.ffmpeg, &tap, CAPTURE_WIDTH, &masks).await?;
            info!(%camera, bytes = jpeg.len(), "picture taken on command");
            Ok(jpeg.to_vec())
        })
    }

    fn set_detection_paused(&self, paused: bool) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            set_detection_paused(&shared, paused)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn run_backups(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            match shared.backup_jobs.run_all() {
                0 => Err("aucune sauvegarde activée".to_owned()),
                n => {
                    tracing::info!(jobs = n, "backups started from MQTT");
                    Ok(())
                }
            }
        })
    }

    fn play_sound(&self, camera: CameraId, sound: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            let api = shared.api.get().cloned().ok_or("API pas encore prête")?;
            drop(shared);
            api.play_sound(camera.as_str(), &sound).await.map(|_| ())
        })
    }

    fn say(&self, camera: CameraId, text: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let shared = self.0.upgrade().ok_or("NVR arrêté")?;
            let api = shared.api.get().cloned().ok_or("API pas encore prête")?;
            drop(shared);
            api.say(camera.as_str(), &text).await.map(|_| ())
        })
    }

    fn people(&self) -> BoxFuture<'_, Vec<(i64, String)>> {
        Box::pin(async move {
            let Some(shared) = self.0.upgrade() else {
                return Vec::new();
            };
            // Only when live face recognition is on: off → no sensors.
            let on = shared
                .ai_settings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .0
                .faces;
            if !on {
                return Vec::new();
            }
            let Some(db) = shared.database.as_ref() else {
                return Vec::new();
            };
            match db.people().await {
                Ok(people) => people.into_iter().map(|p| (p.id, p.name)).collect(),
                Err(_) => Vec::new(),
            }
        })
    }

    fn known_people(&self) -> BoxFuture<'_, Vec<i64>> {
        Box::pin(async move {
            let shared = self.0.upgrade();
            match shared.as_ref().and_then(|s| s.database.as_ref()) {
                Some(db) => db.known_people().await.unwrap_or_default(),
                None => Vec::new(),
            }
        })
    }
}

/// Remote target of a destination, with its secrets resolved.
fn remote_target(remote: &RemoteConfig) -> Result<RemoteTarget, String> {
    let env = |name: &str| {
        std::env::var(name).map_err(|_| format!("variable d'environnement {name:?} absente"))
    };
    Ok(match remote {
        RemoteConfig::S3(s) => RemoteTarget::S3(S3Target {
            endpoint: s.endpoint.clone(),
            region: s.region.clone(),
            bucket: s.bucket.clone(),
            prefix: s.prefix.clone(),
            access_key_id: s.access_key_id.clone(),
            secret_access_key: match (&s.secret_access_key, &s.secret_access_key_env) {
                (Some(k), _) => k.clone(),
                (None, Some(var)) => Secret::new(env(var)?),
                (None, None) => return Err("clé secrète S3 manquante".to_owned()),
            },
        }),
        RemoteConfig::Sftp(s) => RemoteTarget::Sftp(SftpTarget {
            host: s.host.clone(),
            port: s.port,
            username: s.username.clone(),
            password: match (&s.password, &s.password_env) {
                (Some(p), _) => Some(p.clone()),
                (None, Some(var)) => Some(Secret::new(env(var)?)),
                (None, None) => None,
            },
            private_key: s.private_key.clone(),
            remote_dir: s.remote_dir.clone(),
            host_key: s.host_key.clone(),
        }),
    })
}

/// (Re)starts one uploader per remote destination.
pub(super) async fn restart_uploaders(shared: &Arc<Shared>) {
    let destinations = shared.state.lock().await.storage.destinations.clone();
    let mut uploaders = shared.uploaders.lock().await;
    for (_, old) in uploaders.drain() {
        old.stop().await;
    }
    let mut status = HashMap::new();
    for d in destinations {
        let Some(remote) = &d.remote else { continue };
        match remote_target(remote) {
            Ok(target) => {
                info!(destination = %d.id, kind = remote.kind(), outbox = %d.path.display(), "starting uploader");
                let handle = spawn_uploader(
                    d.id.clone(),
                    target,
                    d.path.clone(),
                    CancellationToken::new(),
                );
                status.insert(d.id.clone(), handle.status.clone());
                uploaders.insert(d.id.clone(), handle);
            }
            Err(e) => warn!(destination = %d.id, error = %e, "uploader not started"),
        }
    }
    drop(uploaders);
    *shared
        .upload_status
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = status;
    // The API shows the upload state of each destination.
    let state = shared.state.lock().await;
    shared.publish(&state);
}

/// General settings in effect.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GeneralSettings {
    pub(super) recording: RecordingConfig,
    pub(super) motion: MotionConfig,
    pub(super) live_transcode: bool,
    pub(super) live_max_bitrate_kbps: u32,
    pub(super) live_hwaccel: HwAccelMode,
    pub(super) low_space_percent: u8,
    pub(super) default_destination: String,
    pub(super) restream: RestreamConfig,
    /// `web.language`: the language of RustNVR itself, if chosen.
    pub(super) language: Option<String>,
    /// Changed from the interface (`settings.ui.toml` exists).
    pub(super) managed: bool,
}

impl GeneralSettings {
    pub(super) fn from_config(c: &Config) -> Self {
        Self {
            recording: c.recording.clone(),
            motion: c.motion.clone(),
            live_transcode: c.live.transcode,
            live_max_bitrate_kbps: c.live.max_bitrate_kbps,
            live_hwaccel: c.live.hwaccel,
            low_space_percent: c.storage.low_space_percent,
            default_destination: c.storage.default_destination.clone(),
            restream: c.restream.clone(),
            language: c.web.language.clone(),
            managed: c
                .managed_settings_file
                .as_ref()
                .is_some_and(|p| p.is_file()),
        }
    }
}

pub(super) fn settings_view(shared: &Arc<Shared>) -> SettingsView {
    let g = shared.general();
    SettingsView {
        recording: g.recording,
        motion: g.motion,
        live_transcode: g.live_transcode,
        live_max_bitrate_kbps: g.live_max_bitrate_kbps,
        live_hwaccel: g.live_hwaccel,
        low_space_percent: g.low_space_percent,
        default_destination: g.default_destination,
        restream: rustnvr_api::RestreamView {
            enabled: g.restream.enabled,
            listen: g.restream.listen.clone(),
            max_clients: g.restream.max_clients,
            max_clients_per_address: g.restream.max_clients_per_address,
            allow_unauthenticated_remote: g.restream.allow_unauthenticated_remote,
            username: g.restream.username.clone(),
            has_password: g.restream.password.as_ref().is_some_and(|p| !p.is_empty())
                || g.restream.password_env.is_some(),
        },
        restream_error: shared
            .restream_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone(),
        ffmpeg: shared.ffmpeg.clone(),
        managed: g.managed,
    }
}

/// What `settings.ui.toml` keeps of `g`.
fn stored_settings(g: &GeneralSettings) -> ManagedSettings {
    ManagedSettings {
        recording: Some(g.recording.clone()),
        motion: Some(g.motion.clone()),
        live_transcode: Some(g.live_transcode),
        live_max_bitrate_kbps: Some(g.live_max_bitrate_kbps),
        live_hwaccel: Some(g.live_hwaccel),
        low_space_percent: Some(g.low_space_percent),
        default_destination: Some(g.default_destination.clone()),
        restream: Some(g.restream.clone()),
        language: g.language.clone(),
    }
}

/// Stores and applies the language of RustNVR itself (`None`: not
/// chosen): the interface learns it, Home Assistant gets its names again.
pub(super) async fn set_language(
    shared: &Arc<Shared>,
    language: Option<String>,
) -> Result<(), ControlError> {
    let path = shared.managed_settings_file.clone().ok_or_else(|| {
        ControlError::Internal("no configuration file to store settings next to".into())
    })?;
    if let Some(code) = language.clone() {
        let dir = shared.lang_dir();
        let known = tokio::task::spawn_blocking(move || crate::texts::known(&code, dir.as_deref()))
            .await
            .unwrap_or(false);
        if !known {
            return Err(ControlError::Invalid(format!(
                "aucun fichier de traduction pour la langue {:?}",
                language.unwrap_or_default()
            )));
        }
    }
    let mut next = shared.general();
    if next.language == language {
        return Ok(());
    }
    next.language = language;
    next.managed = true;
    save_settings(&path, &stored_settings(&next))
        .map_err(|e| ControlError::Internal(format!("cannot write {}: {e}", path.display())))?;
    *shared.general.lock().unwrap_or_else(|e| e.into_inner()) = next.clone();
    if let Some(api) = shared.api.get() {
        api.set_server_language(next.language.clone());
    }
    info!(language = ?next.language, "language of RustNVR changed from the web interface");
    // The names of the entities, announced again.
    restart_mqtt(shared).await;
    Ok(())
}

/// Writes `settings.ui.toml` atomically.
fn save_settings(path: &std::path::Path, s: &ManagedSettings) -> std::io::Result<()> {
    let body = toml::to_string(s).map_err(std::io::Error::other)?;
    let body = rustnvr_core::sealed::seal_current(body).map_err(std::io::Error::other)?;
    let tmp = path.with_file_name(format!("{MANAGED_SETTINGS_FILE}.tmp"));
    // May hold the password of the RTSP republication: its owner only.
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    std::io::Write::write_all(
        &mut f,
        format!(
            "# Réglages généraux modifiés depuis l'interface web de RustNVR (fichier géré\n\
             # automatiquement, à garder privé). Ils remplacent ceux de config.toml.\n\n{body}"
        )
        .as_bytes(),
    )?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

/// Stores and applies general settings from the interface.
pub(super) async fn set_settings(
    shared: &Arc<Shared>,
    input: SettingsInput,
) -> Result<(), ControlError> {
    let path = shared.managed_settings_file.clone().ok_or_else(|| {
        ControlError::Internal("no configuration file to store settings next to".into())
    })?;
    let previous = shared.general();
    let default_destination = match input.default_destination {
        Some(id) => {
            if shared.state.lock().await.storage.destination(&id).is_none() {
                return Err(ControlError::Invalid(format!(
                    "point de stockage inconnu : {id:?}"
                )));
            }
            id
        }
        None => previous.default_destination.clone(),
    };
    let restream = match input.restream {
        None => previous.restream.clone(),
        Some(r) => {
            let username = r
                .username
                .map(|u| u.trim().to_owned())
                .filter(|u| !u.is_empty());
            // No password in the input keeps the stored one (never sent
            // back); without a user name there is none.
            let (password, password_env) = match (&username, r.password) {
                (None, _) => (None, None),
                (Some(_), Some(p)) => ((!p.is_empty()).then_some(p), None),
                (Some(_), None) => (
                    previous.restream.password.clone(),
                    previous.restream.password_env.clone(),
                ),
            };
            let next = RestreamConfig {
                enabled: r.enabled,
                listen: r.listen.trim().to_owned(),
                max_clients: r.max_clients,
                max_clients_per_address: r
                    .max_clients_per_address
                    .unwrap_or(previous.restream.max_clients_per_address)
                    .min(r.max_clients.max(1)),
                allow_unauthenticated_remote: r.allow_unauthenticated_remote,
                username,
                password,
                password_env,
            };
            let problems = next.problems(|n| std::env::var(n).ok());
            if !problems.is_empty() {
                return Err(ControlError::Invalid(problems.join("; ")));
            }
            next
        }
    };
    let next = GeneralSettings {
        recording: input.recording,
        motion: input.motion,
        live_transcode: input.live_transcode,
        live_max_bitrate_kbps: input.live_max_bitrate_kbps,
        live_hwaccel: input.live_hwaccel.unwrap_or(previous.live_hwaccel),
        low_space_percent: input.low_space_percent,
        default_destination,
        restream,
        language: previous.language.clone(),
        managed: true,
    };
    save_settings(&path, &stored_settings(&next))
        .map_err(|e| ControlError::Internal(format!("cannot write {}: {e}", path.display())))?;
    *shared.general.lock().unwrap_or_else(|e| e.into_inner()) = next.clone();

    if let Some(api) = shared.api.get() {
        api.set_live_settings(LiveSettings {
            transcode: next.live_transcode,
            ffmpeg: shared.ffmpeg.clone(),
            max_bitrate_kbps: next.live_max_bitrate_kbps,
            hw: None,
            decode_on_card: true,
        });
        api.set_low_space_percent(next.low_space_percent);
        api.set_default_destination(next.default_destination.clone());
        if next.live_hwaccel != previous.live_hwaccel {
            // A test conversion: in the background.
            tokio::spawn(api.clone().configure_hwaccel(next.live_hwaccel));
        }
    }
    if next.restream != previous.restream {
        super::restream::restart(shared).await;
    }
    let recording_changed = next.recording != previous.recording;
    let motion_changed = next.motion != previous.motion;
    *shared
        .engine
        .recording
        .write()
        .unwrap_or_else(|e| e.into_inner()) = next.recording.clone();
    *shared
        .engine
        .motion
        .write()
        .unwrap_or_else(|e| e.into_inner()) = MotionOptions::new(&next.motion, &shared.ffmpeg);

    let mut guard = shared.state.lock().await;
    let state: &mut State = &mut guard;
    if recording_changed {
        // Recorders take their settings when they start.
        let cameras: Vec<_> = state
            .configs
            .iter()
            .filter(|c| state.running.contains_key(&c.id))
            .cloned()
            .collect();
        for cam in cameras {
            if let Some(old) = state.running.remove(&cam.id) {
                old.stop().await;
            }
            match shared
                .engine
                .start(&cam, &state.storage, state.motion.get(&cam.id))
            {
                Ok(rt) => {
                    state.running.insert(cam.id.clone(), rt);
                }
                Err(e) => warn!(camera = %cam.id, error = %e, "cannot restart camera"),
            }
        }
    } else if motion_changed {
        let ids: Vec<CameraId> = state.running.keys().cloned().collect();
        for id in ids {
            let settings = state.motion.get(&id).cloned();
            if let Some(rt) = state.running.get_mut(&id) {
                if let Some(old) = rt.motion.take() {
                    old.stop().await;
                }
                shared.engine.start_motion(rt, settings.as_ref());
            }
        }
    }
    info!(
        recording_changed,
        motion_changed, "general settings changed from the web interface"
    );
    shared.publish(state);
    Ok(())
}

/// Detection settings of `camera` (objects and zones that count).
pub(super) async fn camera_settings(shared: &Shared, camera: &CameraId) -> MotionSettings {
    shared
        .state
        .lock()
        .await
        .motion
        .get(camera)
        .cloned()
        .unwrap_or_default()
}

/// The objects that count for the camera, each with the zone it is in.
pub(super) fn place(
    objects: Vec<DetectedObject>,
    settings: &MotionSettings,
) -> Vec<DetectedObject> {
    objects
        .into_iter()
        .filter_map(|mut o| {
            o.zone = settings.locate(&o)?;
            Some(o)
        })
        .collect()
}

/// Whether the settings let the Intel graphics chip compute (`auto`).
#[cfg_attr(not(feature = "onnx"), allow(dead_code))]
fn wants_chip(settings: &AiConfig) -> bool {
    matches!(
        settings.provider,
        Some(rustnvr_core::config::AiProviderConfig::Onnx {
            device: rustnvr_core::config::OnnxDevice::Auto,
            ..
        })
    )
}

/// Where the OpenCL driver of the Intel chip comes from.
#[cfg(feature = "onnx")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntelDriver {
    /// Installed on the machine (`/etc/OpenCL/vendors/intel*.icd`).
    System,
    /// Downloaded by RustNVR; `true` when this process runs with it.
    Downloaded(bool),
    /// None; the branch to download for the chip, when one is known.
    Missing(Option<rustnvr_ai::intel_driver::Branch>),
}

/// The driver the Intel chip would compute with.
#[cfg(feature = "onnx")]
fn intel_driver(data_dir: &std::path::Path) -> IntelDriver {
    use rustnvr_ai::intel_driver as d;
    if d::system_driver() {
        return IntelDriver::System;
    }
    let needed = d::chip().and_then(|c| c.branch());
    match d::installed(data_dir) {
        // A driver of the other branch (the disk moved to another machine)
        // does not count.
        Some(i) if needed.is_none_or(|n| n == i.branch) => {
            IntelDriver::Downloaded(std::env::var_os(d::RESTARTED_ENV).is_some())
        }
        _ => IntelDriver::Missing(needed),
    }
}

/// The branch of a downloaded driver older than the one this RustNVR
/// downloads (an update to offer), when it is the one in use.
#[cfg(feature = "onnx")]
fn intel_driver_update(data_dir: &std::path::Path) -> Option<rustnvr_ai::intel_driver::Branch> {
    use rustnvr_ai::intel_driver as d;
    if d::system_driver() {
        return None;
    }
    let needed = d::chip().and_then(|c| c.branch());
    d::installed(data_dir)
        .filter(|i| !i.current && needed.is_none_or(|n| n == i.branch))
        .map(|i| i.branch)
}

/// Restarts RustNVR once with the Intel driver it downloaded, when the
/// settings ask for the chip: a program finds libraries only through the
/// environment it starts with. Called at launch, before anything else
/// starts; returns only when there is nothing to do or the restart failed.
#[cfg(all(feature = "onnx", unix))]
pub fn restart_with_intel_driver(config: &rustnvr_core::config::Config) {
    use std::os::unix::process::CommandExt as _;
    let data_dir = config.storage.data_dir();
    if !wants_chip(&config.ai)
        || cuda_ready(&data_dir).is_some()
        || rustnvr_ai::openvino::installed(&data_dir).is_none()
        || intel_driver(&data_dir) != IntelDriver::Downloaded(false)
    {
        return;
    }
    let env = match rustnvr_ai::intel_driver::environment(&data_dir) {
        Ok(Some(env)) => env,
        Ok(None) => return,
        Err(e) => {
            warn!(error = %e, "cannot prepare the Intel driver: recognition runs on the processor");
            return;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            warn!(error = %e, "cannot restart with the Intel driver: recognition runs on the processor");
            return;
        }
    };
    info!(
        driver = %rustnvr_ai::intel_driver::dir(&data_dir).display(),
        "restarting with the Intel OpenCL driver downloaded for the graphics chip"
    );
    let e = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .envs(env)
        .exec();
    warn!(error = %e, "cannot restart with the Intel driver: recognition runs on the processor");
}

/// Without the built-in recognition: nothing to restart for.
#[cfg(not(all(feature = "onnx", unix)))]
pub fn restart_with_intel_driver(_config: &rustnvr_core::config::Config) {}

/// Asks the built-in recognition for the Intel graphics chip when the
/// settings want it and OpenVINO and a driver are ready, else for the
/// processor. `false`: the chip waits for a restart of RustNVR (another
/// library is loaded, the driver was just downloaded) or cannot be used.
#[cfg(feature = "onnx")]
pub(super) fn choose_device(settings: &AiConfig, data_dir: &std::path::Path) -> bool {
    if !wants_chip(settings) {
        rustnvr_ai::set_accelerator(None);
        return true;
    }
    // An NVIDIA card first (as Frigate), once its package is downloaded.
    if let Some(library) = cuda_ready(data_dir) {
        let taken = rustnvr_ai::set_accelerator(Some(rustnvr_ai::Accelerator {
            library,
            provider: rustnvr_ai::Provider::Cuda,
        }));
        if !taken {
            warn!("the NVIDIA card is taken into account at the next start of RustNVR");
        }
        return taken;
    }
    let processor = |why: &str| {
        info!("object recognition on the processor: {why}");
        rustnvr_ai::set_accelerator(None);
        false
    };
    let Some(library) = rustnvr_ai::openvino::installed(data_dir) else {
        // `auto` without OpenVINO: the processor, as asked.
        rustnvr_ai::set_accelerator(None);
        return true;
    };
    // Asking OpenVINO without a chip or a driver would only log its error
    // at every model.
    if !rustnvr_ai::intel_driver::chip().is_some_and(|c| c.usable) {
        return processor("no Intel graphics chip is visible to RustNVR (/dev/dri)");
    }
    match intel_driver(data_dir) {
        IntelDriver::System | IntelDriver::Downloaded(true) => {}
        IntelDriver::Downloaded(false) => {
            return processor("the Intel chip's driver is used from the next start of RustNVR");
        }
        IntelDriver::Missing(_) => {
            return processor("the OpenCL driver of the Intel chip is missing");
        }
    }
    let taken = rustnvr_ai::set_accelerator(Some(rustnvr_ai::Accelerator {
        library,
        provider: rustnvr_ai::Provider::OpenVino {
            device: "GPU".to_owned(),
            cache_dir: rustnvr_ai::openvino::dir(data_dir).join("cache"),
        },
    }));
    if !taken {
        warn!("the Intel graphics chip is taken into account at the next start of RustNVR");
    }
    taken
}

#[cfg(not(feature = "onnx"))]
pub(super) fn choose_device(_settings: &AiConfig, _data_dir: &std::path::Path) -> bool {
    true
}

/// The CUDA build of ONNX Runtime, when it is downloaded and an NVIDIA card
/// with its driver is visible (a package left from another machine, or a
/// card not passed to the container, is not used). Logged once when the
/// package is there but the card is not.
#[cfg(all(feature = "onnx", target_arch = "x86_64"))]
fn cuda_ready(data_dir: &std::path::Path) -> Option<PathBuf> {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let library = rustnvr_ai::cuda::installed(data_dir)?;
    match rustnvr_ai::cuda::card() {
        Some(card) if card.usable && card.driver => Some(library),
        card => {
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                let why = match card {
                    None => "no NVIDIA card is visible to RustNVR (/dev/nvidia*)",
                    Some(c) if !c.usable => "the NVIDIA card's devices are not passed to RustNVR",
                    Some(_) => "the NVIDIA driver (libcuda.so.1) is not found",
                };
                info!("CUDA is downloaded but not used: {why}");
            }
            None
        }
    }
}

#[cfg(not(all(feature = "onnx", target_arch = "x86_64")))]
fn cuda_ready(_data_dir: &std::path::Path) -> Option<PathBuf> {
    None
}

/// The ONNX Runtime library loaded, once a model was.
#[cfg(feature = "onnx")]
fn loaded_ai_library() -> Option<PathBuf> {
    rustnvr_ai::loaded_library()
}

#[cfg(not(feature = "onnx"))]
fn loaded_ai_library() -> Option<PathBuf> {
    None
}

/// The CUDA package as the interface shows it, the NVIDIA card seen, and
/// whether an older package is installed.
#[cfg(all(feature = "onnx", target_arch = "x86_64"))]
fn cuda_view(shared: &Shared) -> (Option<AiModelView>, Option<NvidiaCardView>, bool) {
    use rustnvr_ai::cuda as c;
    let installed = c::installed(&shared.data_dir).is_some();
    let current = c::current(&shared.data_dir);
    let view = AiModelView {
        id: c::PACKAGES[0].id.to_owned(),
        name: c::NAME.to_owned(),
        bytes: if installed && current { 0 } else { c::BYTES },
        license: c::LICENSE.to_owned(),
        hint: c::HINT.to_owned(),
        downloaded: installed && current,
        path: c::dir(&shared.data_dir).display().to_string(),
    };
    let card = c::card().map(|card| NvidiaCardView {
        usable: card.usable,
        driver: card.driver,
    });
    (Some(view), card, installed && !current)
}

#[cfg(not(all(feature = "onnx", target_arch = "x86_64")))]
fn cuda_view(_shared: &Shared) -> (Option<AiModelView>, Option<NvidiaCardView>, bool) {
    (None, None, false)
}

/// The vision language model of `[ai.vision]`, or why it is not ready.
pub(super) fn start_vision(
    settings: &AiConfig,
) -> (Option<Arc<rustnvr_ai::vision::Vision>>, Option<String>) {
    let Some(config) = &settings.vision else {
        return (None, None);
    };
    match rustnvr_ai::vision::Vision::from_config(config, |n| std::env::var(n).ok()) {
        Ok(v) => {
            info!(
                provider = v.provider(),
                model = v.model(),
                "vision language model enabled on event pictures"
            );
            (Some(Arc::new(v)), None)
        }
        Err(e) => {
            warn!(error = %e, "vision language model disabled");
            (None, Some(e))
        }
    }
}

/// Keeps the stored API key of the vision model when new `settings` come
/// without one (the interface never gets it back): same provider and same
/// address (a key never follows a new address), and no environment
/// variable instead. An empty key removes it.
fn keep_vision_key(previous: &AiConfig, settings: &mut AiConfig) {
    let (Some(old), Some(new)) = (&previous.vision, &mut settings.vision) else {
        return;
    };
    match &new.api_key {
        Some(k) if k.is_empty() => new.api_key = None,
        Some(_) => {}
        None if new.api_key_env.is_none()
            && new.provider == old.provider
            && new.base_url() == old.base_url() =>
        {
            new.api_key = old.api_key.clone();
        }
        None => {}
    }
}

/// Starts object recognition from `[ai]`; returns it, or why it is not running.
pub(super) fn start_ai(
    settings: &AiConfig,
    detection_ready: bool,
    data_dir: &std::path::Path,
) -> (Option<rustnvr_ai::Analyzer>, Option<String>) {
    choose_device(settings, data_dir);
    match rustnvr_ai::Analyzer::from_config(settings, |n| std::env::var(n).ok()) {
        Ok(Some(a)) if detection_ready => {
            info!(
                provider = a.provider(),
                "object recognition enabled on event pictures"
            );
            (Some(a), None)
        }
        Ok(Some(_)) => {
            let why = "la reconnaissance d'objets nécessite la détection de mouvement (base de données et FFmpeg)";
            warn!("object recognition needs motion detection (database and FFmpeg): disabled");
            (None, Some(why.to_owned()))
        }
        Ok(None) => (None, None),
        Err(e) => {
            warn!(error = %e, "object recognition disabled");
            (None, Some(e))
        }
    }
}

/// Object recognition settings and state, for the interface.
pub(super) fn ai_view(shared: &Arc<Shared>) -> AiView {
    let (settings, error) = shared
        .ai_settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let health = shared.ai().map(|a| a.health()).unwrap_or_default();
    let (openvino, intel_chip, intel_restart, openvino_update) = openvino_view(shared, &settings);
    let (cuda, nvidia_card, cuda_update) = cuda_view(shared);
    // The NVIDIA card goes first: waiting for it, or for the Intel chip
    // when there is no card to use.
    let device_restart_needed = match cuda_ready(&shared.data_dir) {
        Some(library) => {
            wants_chip(&settings) && loaded_ai_library().is_some_and(|loaded| loaded != library)
        }
        None => intel_restart,
    };
    let vision_key_set = settings
        .vision
        .as_ref()
        .is_some_and(|v| v.api_key.as_ref().is_some_and(|k| !k.is_empty()));
    let (vision_active, vision_error) = {
        let v = shared.vision.read().unwrap_or_else(|e| e.into_inner());
        (v.0.is_some(), v.1.clone())
    };
    AiView {
        settings,
        active: shared.ai().map(|a| a.provider().to_owned()),
        device: shared.ai().and_then(|a| a.device()),
        openvino,
        intel_chip,
        device_restart_needed,
        openvino_update,
        cuda,
        nvidia_card,
        cuda_update,
        error,
        failures: health.failures,
        failure: health.error,
        onnx_available: cfg!(feature = "onnx"),
        detection_ready: shared.database.is_some() && shared.ffmpeg_ok,
        managed: shared.managed_ai_file.as_ref().is_some_and(|p| p.is_file()),
        models: rustnvr_ai::models::MODELS
            .iter()
            .map(|m| model_view(shared, m, None))
            .collect(),
        plate_models: rustnvr_ai::models::PLATE_MODELS
            .iter()
            .map(|m| model_view(shared, m, None))
            .collect(),
        face_models: rustnvr_ai::models::FACE_MODELS
            .iter()
            .map(|m| model_view(shared, m, None))
            .collect(),
        edgetpu_available: cfg!(feature = "edgetpu"),
        edgetpu_models: rustnvr_ai::models::EDGETPU_MODELS
            .iter()
            .map(|m| model_view(shared, m, None))
            .collect(),
        edgetpu_runtime: edgetpu_runtime().ok(),
        edgetpu_runtime_error: edgetpu_runtime().err(),
        corals: super::coral::scan(std::path::Path::new("/sys"), std::path::Path::new("/dev")),
        vision_key_set,
        vision_active,
        vision_error,
    }
}

/// The OpenVINO package as the interface shows it (with the Intel driver
/// still to download, if any), the Intel chip seen, and whether the chip
/// asked for waits for a restart. Only on x86-64 with the built-in
/// recognition (Intel publishes no other build).
#[cfg(all(feature = "onnx", target_arch = "x86_64"))]
fn openvino_view(
    shared: &Shared,
    settings: &AiConfig,
) -> (Option<AiModelView>, Option<IntelChipView>, bool, bool) {
    use rustnvr_ai::intel_driver as d;
    let installed = rustnvr_ai::openvino::installed(&shared.data_dir);
    let driver = intel_driver(&shared.data_dir);
    let m = &rustnvr_ai::openvino::RUNTIME;
    let current = rustnvr_ai::openvino::current(&shared.data_dir);
    let driver_update = intel_driver_update(&shared.data_dir);
    let driver_bytes = match (driver, driver_update) {
        (IntelDriver::Missing(Some(branch)), _) | (_, Some(branch)) => branch.bytes(),
        _ => 0,
    };
    // Downloaded by an older RustNVR: it works, a newer one is offered.
    let update = installed.is_some() && (!current || driver_update.is_some());
    let mut hint = m.hint.to_owned();
    let mut license = m.license.to_owned();
    if driver_bytes > 0 {
        hint.push_str(" Le pilote de calcul d'Intel, absent de cette machine, est téléchargé avec (paquets officiels d'Intel sur GitHub, rangés dans le dossier de données).");
        license.push_str(", ");
        license.push_str(d::LICENSE);
    }
    let view = AiModelView {
        id: m.id.to_owned(),
        name: m.name.to_owned(),
        bytes: if installed.is_some() && current {
            0
        } else {
            m.bytes
        } + driver_bytes,
        license,
        hint,
        downloaded: installed.is_some() && current && driver_bytes == 0,
        path: rustnvr_ai::openvino::dir(&shared.data_dir)
            .display()
            .to_string(),
    };
    let chip = d::chip().map(|c| IntelChipView {
        pci_id: format!("8086:{:04x}", c.device_id),
        branch: c.branch().map(|b| b.as_str().to_owned()),
        usable: c.usable,
        driver: match driver {
            IntelDriver::System => "system",
            IntelDriver::Downloaded(_) => "downloaded",
            IntelDriver::Missing(_) => "missing",
        }
        .to_owned(),
        opencl_loader: d::opencl_loader(),
    });
    // The chip is in use once its library is the one loaded and the
    // process runs with its driver; before any model is loaded, only the
    // driver waits.
    let restart = wants_chip(settings)
        && installed.is_some()
        && (driver == IntelDriver::Downloaded(false)
            || rustnvr_ai::loaded_library().is_some_and(|loaded| Some(loaded) != installed));
    (Some(view), chip, restart, update)
}

#[cfg(not(all(feature = "onnx", target_arch = "x86_64")))]
fn openvino_view(
    _shared: &Shared,
    _settings: &AiConfig,
) -> (Option<AiModelView>, Option<IntelChipView>, bool, bool) {
    (None, None, false, false)
}

/// TensorFlow Lite and libedgetpu as loaded, or why they are not.
#[cfg(feature = "edgetpu")]
fn edgetpu_runtime() -> Result<String, String> {
    rustnvr_ai::edgetpu::runtime()
}

#[cfg(not(feature = "edgetpu"))]
fn edgetpu_runtime() -> Result<String, String> {
    Err("RustNVR compilé sans la fonction « edgetpu »".to_owned())
}

/// Whether `settings` use a device only one user may open (a Coral): the
/// analyzer in place must release it before the new one opens it.
fn exclusive(settings: &AiConfig) -> bool {
    matches!(
        settings.provider,
        Some(rustnvr_core::config::AiProviderConfig::Edgetpu { .. })
    )
}

/// Directory of the downloaded models.
fn models_dir(shared: &Shared) -> PathBuf {
    shared.data_dir.join("models")
}

/// What the interface shows of a model; `downloaded` checked from the
/// file size when not given.
fn model_view(
    shared: &Shared,
    m: &rustnvr_ai::models::ModelInfo,
    downloaded: Option<bool>,
) -> AiModelView {
    let path = models_dir(shared).join(m.file);
    AiModelView {
        id: m.id.to_owned(),
        name: m.name.to_owned(),
        bytes: m.bytes,
        license: m.license.to_owned(),
        hint: m.hint.to_owned(),
        downloaded: downloaded
            .unwrap_or_else(|| std::fs::metadata(&path).is_ok_and(|f| f.len() == m.bytes)),
        path: path.display().to_string(),
    }
}

/// Downloads a model of the built-in recognition (one download at a time).
pub(super) async fn ai_download_model(
    shared: &Arc<Shared>,
    id: &str,
) -> Result<AiModelView, ControlError> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    #[cfg(all(feature = "onnx", target_arch = "x86_64"))]
    if id == rustnvr_ai::openvino::RUNTIME.id {
        let _guard = ONE_AT_A_TIME.lock().await;
        let started = std::time::Instant::now();
        let data_dir = &shared.data_dir;
        let mut done = Ok(());
        if rustnvr_ai::openvino::installed(data_dir).is_none()
            || !rustnvr_ai::openvino::current(data_dir)
        {
            done = rustnvr_ai::openvino::install(data_dir).await.map(|library| {
                info!(library = %library.display(), ms = started.elapsed().as_millis() as u64, "OpenVINO ready");
            });
        }
        let driver = match (intel_driver(data_dir), intel_driver_update(data_dir)) {
            (IntelDriver::Missing(Some(branch)), _) | (_, Some(branch)) => Some(branch),
            _ => None,
        };
        if done.is_ok()
            && let Some(branch) = driver
        {
            done = rustnvr_ai::intel_driver::install(data_dir, branch)
                .await
                .map(|()| {
                    info!(
                        branch = branch.as_str(),
                        ms = started.elapsed().as_millis() as u64,
                        "Intel OpenCL driver ready, used from the next start"
                    );
                });
        }
        if let Err(e) = done {
            warn!(error = %e, "download of OpenVINO or of the Intel driver failed");
            return Err(ControlError::Internal(e));
        }
        let settings = shared
            .ai_settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .clone();
        // Taken at once when no model is loaded yet.
        choose_device(&settings, data_dir);
        return openvino_view(shared, &settings)
            .0
            .ok_or_else(|| ControlError::Internal("OpenVINO".into()));
    }
    #[cfg(all(feature = "onnx", target_arch = "x86_64"))]
    if id == rustnvr_ai::cuda::PACKAGES[0].id {
        let _guard = ONE_AT_A_TIME.lock().await;
        let started = std::time::Instant::now();
        let data_dir = &shared.data_dir;
        if rustnvr_ai::cuda::installed(data_dir).is_none() || !rustnvr_ai::cuda::current(data_dir) {
            match rustnvr_ai::cuda::install(data_dir).await {
                Ok(library) => {
                    info!(library = %library.display(), ms = started.elapsed().as_millis() as u64, "CUDA ready");
                }
                Err(e) => {
                    warn!(error = %e, "download of CUDA failed");
                    return Err(ControlError::Internal(e));
                }
            }
        }
        let settings = shared
            .ai_settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .clone();
        choose_device(&settings, data_dir);
        return cuda_view(shared)
            .0
            .ok_or_else(|| ControlError::Internal("CUDA".into()));
    }
    let model = rustnvr_ai::models::find(id)
        .ok_or_else(|| ControlError::NotFound(format!("aucun modèle {id:?}")))?;
    let _guard = ONE_AT_A_TIME.lock().await;
    let started = std::time::Instant::now();
    match rustnvr_ai::models::download(model, &models_dir(shared)).await {
        Ok(path) => {
            info!(model = model.id, path = %path.display(), ms = started.elapsed().as_millis() as u64, "AI model ready");
            if rustnvr_ai::models::PLATE_MODELS
                .iter()
                .any(|m| m.id == model.id)
            {
                shared.plates.forget().await;
            }
            Ok(model_view(shared, model, Some(true)))
        }
        Err(e) => {
            warn!(model = model.id, error = %e, "AI model download failed");
            Err(ControlError::Internal(e))
        }
    }
}

/// Validates the recognition key environment variables of `settings`
/// (DeepStack provider and vision model) that arrived through the API. A name
/// is accepted when it is a namespaced recognition key, or when it equals the
/// one `previous` already stores for the same address (legacy escape); the
/// server's own secret variables are always refused.
fn check_settings_key_env(settings: &AiConfig, previous: &AiConfig) -> Result<(), ControlError> {
    if let Some(AiProviderConfig::DeepstackHttp {
        url,
        api_key_env: Some(name),
    }) = &settings.provider
        && !name.trim().is_empty()
    {
        let legacy_ok = matches!(&previous.provider, Some(AiProviderConfig::DeepstackHttp { url: pu, api_key_env: Some(pn) })
            if pn.trim() == name.trim() && pu.trim() == url.trim());
        super::secret_env::check_ai_key_env_api(name, legacy_ok)?;
    }
    if let Some(v) = &settings.vision
        && let Some(name) = v
            .api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
    {
        let legacy_ok = previous.vision.as_ref().is_some_and(|pv| {
            pv.api_key_env.as_deref().map(str::trim) == Some(name)
                && pv.provider == v.provider
                && pv.base_url() == v.base_url()
        });
        super::secret_env::check_ai_key_env_api(name, legacy_ok)?;
    }
    Ok(())
}

/// Starts the provider of `settings` (refused if it cannot start), stores the
/// settings in `ai.ui.toml` and uses them from the next event on.
pub(super) async fn set_ai(
    shared: &Arc<Shared>,
    mut settings: AiConfig,
) -> Result<(), ControlError> {
    let path = shared.managed_ai_file.clone().ok_or_else(|| {
        ControlError::Internal("no configuration file to store settings next to".into())
    })?;
    let ready = shared.database.is_some() && shared.ffmpeg_ok;
    // A Coral can be opened by one user only: the analyzer in place lets
    // the pictures it has finish and releases it first.
    let previous = shared
        .ai_settings
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .0
        .clone();
    keep_vision_key(&previous, &mut settings);
    // Credential variables named through the API may only be namespaced
    // recognition keys, or the ones already stored for the same address.
    check_settings_key_env(&settings, &previous)?;
    // The vision model first: a mistake in it changes nothing.
    let vision = start_vision(&settings);
    if let (Some(e), Some(_)) = (&vision.1, &settings.vision) {
        return Err(ControlError::Invalid(e.clone()));
    }
    let released = exclusive(&settings) && exclusive(&previous);
    if released {
        let old = shared.ai.write().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(old) = old {
            old.close().await;
        }
    }
    // Loading a model takes a moment: off the async runtime.
    let data_dir = shared.data_dir.clone();
    let start = |candidate: AiConfig| {
        let data_dir = data_dir.clone();
        async move {
            tokio::task::spawn_blocking(move || start_ai(&candidate, ready, &data_dir))
                .await
                .map_err(|e| ControlError::Internal(e.to_string()))
        }
    };
    let (analyzer, error) = start(settings.clone()).await?;
    let failed = match (&error, settings.provider.is_some()) {
        (Some(e), true) => Some(ControlError::Invalid(e.clone())),
        _ => ai_store::save(&path, &settings)
            .err()
            .map(|e| ControlError::Internal(format!("cannot write {}: {e}", path.display()))),
    };
    if let Some(failed) = failed {
        if let Some(new) = analyzer {
            new.close().await;
        }
        if released {
            // Back to the analyzer in place before.
            let (back, _) = start(previous).await?;
            *shared.ai.write().unwrap_or_else(|e| e.into_inner()) = back;
        }
        return Err(failed);
    }
    let replaced = std::mem::replace(
        &mut *shared.ai.write().unwrap_or_else(|e| e.into_inner()),
        analyzer,
    );
    // A Coral replaced by another provider is released once its pictures
    // are done; other analyzers stop with the last event using them.
    if let Some(old) = replaced
        && exclusive(&previous)
    {
        tokio::spawn(async move { old.close().await });
    }
    *shared.ai_settings.lock().unwrap_or_else(|e| e.into_inner()) = (settings, error);
    *shared.vision.write().unwrap_or_else(|e| e.into_inner()) = vision;
    if let Some(api) = shared.api.get() {
        api.set_ai_provider(shared.ai().map(|a| a.provider().to_owned()));
    }
    info!(provider = ?shared.ai().map(|a| a.provider().to_owned()), "object recognition settings changed from the web interface");
    // Arm or disarm live face recognition to match the new `faces` setting.
    shared.faces_live.rebuild(shared).await;
    // MQTT announces or removes the « person » sensors.
    let _ = shared.engine.events.send(NvrEvent::CamerasChanged);
    // MQTT announces or removes the per-person face sensors (the `faces`
    // toggle changes whether `people()` returns anyone).
    let _ = shared.engine.events.send(NvrEvent::FacesChanged);
    Ok(())
}

/// A server may load its model on the first call: longer than analyses.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Checks a recognition server (not stored) with a test pattern.
pub(super) async fn ai_probe(shared: &Arc<Shared>, input: AiProbeInput) -> AiProbeResult {
    let failed = |error: String| AiProbeResult {
        ok: false,
        ms: 0,
        device: None,
        error: Some(error),
    };
    let api_key = match input.api_key_env.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(var) => {
            // A name arriving through the API is honored only when it is a
            // namespaced recognition key, or when it already names the key of
            // the configured provider at this same address; server variables
            // are always refused. This stops a caller reading any variable.
            let legacy_ok = {
                let stored = shared.ai_settings.lock().unwrap_or_else(|e| e.into_inner());
                matches!(&stored.0.provider, Some(AiProviderConfig::DeepstackHttp { url, api_key_env: Some(name) })
                    if name.trim() == var && url.trim() == input.url.trim())
            };
            if let Err(e) = super::secret_env::check_ai_key_env_api(var, legacy_ok) {
                return failed(e.to_string());
            }
            match std::env::var(var) {
                Ok(key) => Some(rustnvr_core::Secret::new(key)),
                Err(_) => {
                    return failed(format!(
                        "la variable d'environnement {var} (clé d'API) n'existe pas dans le conteneur"
                    ));
                }
            }
        }
    };
    let started = std::time::Instant::now();
    let result = rustnvr_ai::probe(input.url.trim(), api_key, PROBE_TIMEOUT).await;
    let ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(report) => AiProbeResult {
            ok: true,
            ms: report.ms,
            device: report.device,
            error: None,
        },
        Err(e) => AiProbeResult {
            ms,
            ..failed(probe_error(&e))
        },
    }
}

/// Why a probe failed, with what to check.
fn probe_error(e: &rustnvr_ai::AiError) -> String {
    use rustnvr_ai::AiError;
    match e {
        AiError::Unreachable(detail) if detail.contains("404") => {
            "aucune détection d'objets à cette adresse (404) : est-ce bien CodeProject.AI, avec un module « Object Detection » démarré ?".to_owned()
        }
        // Something answered, with an HTTP error: not a recognition server.
        AiError::Unreachable(detail) if detail.contains("HTTP status") => format!(
            "un serveur répond, mais pas comme CodeProject.AI ({detail}) : vérifiez le port (32168 par défaut)"
        ),
        AiError::Unreachable(detail) => format!(
            "serveur injoignable ({detail}) : vérifiez l'adresse, le port et que CodeProject.AI est démarré"
        ),
        AiError::Provider(msg) => format!(
            "le serveur répond, mais la détection échoue : {msg} (module de détection installé et démarré ?)"
        ),
        AiError::Redirected(status) => format!(
            "le serveur redirige vers une autre adresse (réponse {status}), que RustNVR ne suit pas : indiquez l'adresse finale (souvent https:// au lieu de http://)"
        ),
        AiError::Timeout(d) => format!(
            "pas de réponse en {} s : le premier appel peut charger le modèle, réessayez",
            d.as_secs()
        ),
    }
}

/// Analyses a current picture of `camera` with the provider in effect.
pub(super) async fn ai_test(
    shared: &Arc<Shared>,
    raw_id: &str,
) -> Result<AiTestResult, ControlError> {
    let ai = shared.ai().ok_or_else(|| {
        ControlError::Invalid("la reconnaissance d'objets n'est pas active".into())
    })?;
    let camera = CameraId::new(raw_id)
        .map_err(|_| ControlError::NotFound(format!("aucune caméra {raw_id:?}")))?;
    let tap = shared
        .state
        .lock()
        .await
        .running
        .get(&camera)
        .map(|rt| rt.detection_tap())
        .ok_or_else(|| ControlError::NotFound(format!("caméra {raw_id:?} non démarrée")))?;
    let wanted = camera_settings(shared, &camera).await;
    let jpeg = snapshot_jpeg(&shared.ffmpeg, &tap, THUMBNAIL_WIDTH, &wanted.mask_rects())
        .await
        .map_err(|e| ControlError::Invalid(format!("pas d'image de la caméra : {e}")))?;
    let night = night_vision(shared, &camera).await;
    let started = std::time::Instant::now();
    let found = ai
        .detect_all(&jpeg)
        .await
        .map_err(|e| ControlError::Invalid(e.to_string()))?;
    let ms = started.elapsed().as_millis() as u64;
    use base64::Engine as _;
    Ok(AiTestResult {
        ms,
        device: ai.device(),
        objects: found
            .into_iter()
            .filter(|o| o.score >= 0.2)
            .map(|mut o| {
                let located = wanted.locate(&o);
                let kept = ai.keeps(&o, night) && located.is_some();
                o.zone = located.flatten();
                AiTestObject { kept, object: o }
            })
            .collect(),
        image: format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&jpeg)
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::{CrossingDirection, CrossingLine};

    fn stored_mqtt() -> MqttConfig {
        MqttConfig {
            host: "broker.example".to_owned(),
            port: 8883,
            username: Some("nvr".to_owned()),
            password: Some(Secret::new("stored-pass")),
            password_env: None,
            ..Default::default()
        }
    }

    #[test]
    fn mqtt_keeps_stored_password_for_the_same_broker() {
        let (password, env) = mqtt_password(None, true, &stored_mqtt())
            .expect("an unchanged broker keeps the secret");
        assert_eq!(
            password.as_ref().map(|p| p.expose().to_owned()),
            Some("stored-pass".to_owned())
        );
        assert!(env.is_none());
    }

    #[test]
    fn mqtt_rejects_an_omitted_password_when_the_broker_changes() {
        // `keep_allowed` is false once the host, port, user, TLS or CA file
        // changed: an omitted password is rejected, not sent to the new
        // broker nor silently dropped.
        let err = mqtt_password(None, false, &stored_mqtt())
            .expect_err("a changed broker without a password is rejected");
        assert!(matches!(err, ControlError::Invalid(_)), "{err:?}");
    }

    #[test]
    fn mqtt_without_a_stored_password_does_not_error() {
        let mut previous = stored_mqtt();
        previous.password = None;
        let (password, env) =
            mqtt_password(None, false, &previous).expect("nothing stored, nothing to protect");
        assert!(password.is_none() && env.is_none());
    }

    #[test]
    fn mqtt_explicit_password_overrides_and_empty_clears() {
        let (password, _) = mqtt_password(Some(Secret::new("typed")), false, &stored_mqtt())
            .expect("an explicit password is accepted");
        assert_eq!(
            password.as_ref().map(|p| p.expose().to_owned()),
            Some("typed".to_owned())
        );
        let (cleared, env) = mqtt_password(Some(Secret::new("")), true, &stored_mqtt())
            .expect("an empty password is accepted");
        assert!(
            cleared.is_none() && env.is_none(),
            "an empty password clears it"
        );
    }

    #[test]
    fn vision_follows_the_objects_chosen() {
        let found = |label: &str| DetectedObject {
            by_camera: false,
            ..camera_object(label)
        };
        let mut wanted = MotionSettings::default();
        assert!(!wants_vision(&wanted, &[found("person")]), "off by default");
        wanted.vision = true;
        assert!(
            wants_vision(&wanted, &[found("dog")]),
            "any object without a choice"
        );
        wanted.vision_objects = vec!["person".into()];
        assert!(!wants_vision(&wanted, &[found("dog")]));
        assert!(wants_vision(&wanted, &[found("dog"), found("person")]));
        let parked = DetectedObject {
            parked: true,
            ..found("person")
        };
        assert!(
            !wants_vision(&wanted, &[parked]),
            "a parked object does not count"
        );
        assert!(counted_person(&found("person")));
        assert!(
            !counted_person(&camera_object("person")),
            "the camera's own stays"
        );
    }

    #[test]
    fn the_vision_key_is_kept_when_none_comes() {
        use rustnvr_core::config::{VisionConfig, VisionProvider};
        let vision = |key: Option<&str>| VisionConfig {
            provider: VisionProvider::Openai,
            url: None,
            model: "gpt-test".into(),
            api_key: key.map(Secret::new),
            api_key_env: None,
            timeout_seconds: 30,
            prompt: None,
            max_per_hour: 60,
            keep_alive_minutes: 30,
        };
        let previous = AiConfig {
            vision: Some(vision(Some("old-key"))),
            ..AiConfig::default()
        };
        let mut next = AiConfig {
            vision: Some(vision(None)),
            ..AiConfig::default()
        };
        keep_vision_key(&previous, &mut next);
        assert_eq!(
            next.vision.as_ref().and_then(|v| v.api_key.clone()),
            Some(Secret::new("old-key"))
        );
        let mut cleared = AiConfig {
            vision: Some(vision(Some(""))),
            ..AiConfig::default()
        };
        keep_vision_key(&previous, &mut cleared);
        assert_eq!(
            cleared.vision.and_then(|v| v.api_key),
            None,
            "an empty key removes it"
        );
        let mut other = AiConfig {
            vision: Some(VisionConfig {
                provider: VisionProvider::Anthropic,
                ..vision(None)
            }),
            ..AiConfig::default()
        };
        keep_vision_key(&previous, &mut other);
        assert_eq!(
            other.vision.and_then(|v| v.api_key),
            None,
            "not given to another provider"
        );
        let mut elsewhere = AiConfig {
            vision: Some(VisionConfig {
                url: Some("https://elsewhere.example/v1".into()),
                ..vision(None)
            }),
            ..AiConfig::default()
        };
        keep_vision_key(&previous, &mut elsewhere);
        assert_eq!(
            elsewhere.vision.and_then(|v| v.api_key),
            None,
            "never to a new address"
        );
    }

    #[test]
    fn an_object_covering_the_motion_explains_it() {
        let cat = [0.70, 0.47, 0.77, 0.56];
        // A car recognized far from the cat does not explain its motion.
        assert!(!overlaps([0.76, 0.10, 0.87, 0.30], cat));
        assert!(overlaps([0.72, 0.50, 0.75, 0.53], cat));
        assert!(overlaps([0.6, 0.4, 0.9, 0.9], cat));
        // Touching edges only: no surface in common.
        assert!(!overlaps([0.5, 0.47, 0.70, 0.56], cat));
    }

    #[test]
    fn zoomed_boxes_are_given_back_on_the_whole_picture() {
        let region = [0.25, 0.5, 0.75, 1.0];
        // The whole zoomed picture is the region itself.
        assert_eq!(unzoom([0.0, 0.0, 1.0, 1.0], region), region);
        // Its centre quarter.
        assert_eq!(
            unzoom([0.25, 0.25, 0.75, 0.75], region),
            [0.375, 0.625, 0.625, 0.875]
        );
    }

    #[test]
    fn the_zones_decide_about_what_the_camera_detects() {
        // The doorbell: a zone « Allée » for people and cars, the street
        // left out.
        let settings = MotionSettings {
            objects: vec!["person".into(), "motorcycle".into(), "dog".into()],
            zones: vec![rustnvr_core::MotionZone {
                name: "Allée".into(),
                points: vec![[0.0, 0.57], [1.0, 0.52], [1.0, 1.0], [0.0, 1.0]],
                sensitivity: 75,
                objects: vec!["car".into(), "person".into()],
            }],
            ..MotionSettings::default()
        };
        let reported = || {
            ["person", "vehicle", "animal", "visitor", "package"]
                .into_iter()
                .map(camera_object)
                .collect::<Vec<_>>()
        };
        let labels = |v: &[DetectedObject]| v.iter().map(|o| o.label.clone()).collect::<Vec<_>>();

        // Nothing recognized yet: person, vehicle and animal wait; the
        // visitor ringing and the package count at once.
        let (now, held) = hold_back(reported(), &settings, true, &[]);
        assert_eq!(labels(&now), ["visitor", "package"]);
        assert_eq!(labels(&held), ["person", "vehicle", "animal"]);

        // The recognition finds someone in the Allée (placed: zone set),
        // and a motorcycle: the person and the vehicle of the camera come in.
        let in_zone = |label: &str| DetectedObject {
            label: label.into(),
            score: 0.85,
            bbox: Some([0.71, 0.54, 0.76, 0.72]),
            zone: Some("Allée".into()),
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        };
        let found = [in_zone("person"), in_zone("motorcycle")];
        let (now, still) = hold_back_again(held, &found);
        assert_eq!(labels(&now), ["person", "vehicle"]);
        assert_eq!(labels(&still), ["animal"]);
        // Already found when the camera reports it: counts at once.
        let (now, held) = hold_back(vec![camera_object("person")], &settings, true, &found);
        assert_eq!((labels(&now), held.len()), (vec!["person".to_owned()], 0));
        // The camera's own label is no confirmation.
        assert!(!found_in_zone(&[camera_object("person")], "person"));

        // Without zones, or without the recognition: the camera alone.
        let no_zones = MotionSettings {
            zones: Vec::new(),
            ..settings.clone()
        };
        assert!(hold_back(reported(), &no_zones, true, &[]).1.is_empty());
        assert!(hold_back(reported(), &settings, false, &[]).1.is_empty());
        // Animals not recognized on this camera (no dog, cat… ticked):
        // the camera alone for them.
        let people_only = MotionSettings {
            objects: vec!["person".into()],
            ..settings.clone()
        };
        let (_, held) = hold_back(reported(), &people_only, true, &[]);
        assert_eq!(labels(&held), ["person"]);
        // Every object of the AI ticked (none chosen): all three wait.
        let all = MotionSettings {
            objects: Vec::new(),
            ..settings
        };
        assert_eq!(hold_back(reported(), &all, true, &[]).1.len(), 3);
    }

    #[test]
    fn later_pictures_add_new_kinds_only() {
        let object = |label: &str| DetectedObject {
            label: label.into(),
            score: 0.8,
            bbox: Some([0.7, 0.5, 0.8, 0.7]),
            zone: Some("Jardin".into()),
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        };
        let known = vec![object("dog")];
        // The dog again: nothing new; the dog and two people: the people.
        assert!(new_kinds(&known, vec![object("dog")]).is_empty());
        let found = new_kinds(
            &known,
            vec![object("dog"), object("person"), object("person")],
        );
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|o| o.label == "person"));
        // Nothing known yet: everything.
        assert_eq!(new_kinds(&[], vec![object("cat")]).len(), 1);
        // A parked car does not count; the same car driving away is new.
        let parked = DetectedObject {
            parked: true,
            ..object("car")
        };
        assert!(!any_counts(std::slice::from_ref(&parked)));
        assert!(any_counts(&[parked.clone(), object("cat")]));
        let known = vec![parked.clone()];
        assert!(new_kinds(&known, vec![parked]).is_empty());
        assert_eq!(new_kinds(&known, vec![object("car")]).len(), 1);
    }

    #[test]
    fn small_people_are_looked_at_again() {
        let object = |label: &str, bbox| DetectedObject {
            label: label.into(),
            score: 0.72,
            bbox: Some(bbox),
            zone: None,
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        };
        // The post of the garden taken for a person (17/12): 17 % high.
        let post = object("person", [0.258, 0.134, 0.289, 0.306]);
        assert!(small_person(&post));
        // Someone near the camera, half the picture high: seen well enough.
        assert!(!small_person(&object("person", [0.74, 0.37, 0.87, 0.85])));
        // Not a person, or reported by the camera itself, or without a box.
        assert!(!small_person(&object("cat", [0.1, 0.1, 0.12, 0.15])));
        assert!(!small_person(&camera_object("person")));
        assert!(!small_person(&DetectedObject {
            bbox: None,
            ..post.clone()
        }));

        // The square looked at around the post, and what it shows.
        let region = [0.2, 0.0, 0.4, 0.36];
        let bbox = post.bbox.unwrap_or_default();
        // Nothing there, or only a bird: not a person.
        assert!(!person_found_again(&[], region, bbox));
        let bird = object("bird", [0.4, 0.3, 0.6, 0.8]);
        assert!(!person_found_again(&[bird], region, bbox));
        // A person elsewhere in the square: not the one checked.
        let aside = object("person", [0.85, 0.6, 0.99, 0.99]);
        assert!(!person_found_again(
            std::slice::from_ref(&aside),
            region,
            bbox
        ));
        // A person on it: confirmed.
        let on_it = object("person", [0.25, 0.3, 0.55, 0.9]);
        assert!(person_found_again(&[aside, on_it], region, bbox));
    }

    #[test]
    fn keeps_looking_while_a_long_event_lasts() {
        let (i, w) = (Duration::from_secs(3), Duration::from_secs(30));
        // The first pictures every 3 s, then every 30 s for as long as needed.
        assert_eq!(next_picture(1, 5, i, Some(w)), Some(i));
        assert_eq!(next_picture(4, 5, i, Some(w)), Some(i));
        assert_eq!(next_picture(5, 5, i, Some(w)), Some(w));
        assert_eq!(next_picture(40, 5, i, Some(w)), Some(w));
        // Without watching: 5 pictures and no more.
        assert_eq!(next_picture(4, 5, i, None), Some(i));
        assert_eq!(next_picture(5, 5, i, None), None);
    }

    #[tokio::test]
    async fn an_event_without_objects_is_removed_at_the_stop() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path()).await.expect("db");
        let camera = CameraId::new("jardin").expect("id");
        let empty = db
            .start_event(&camera, EventKind::Camera, 1_000, 0.0, &[])
            .await
            .expect("start");
        let kept = db
            .start_event(&camera, EventKind::Camera, 2_000, 0.0, &[])
            .await
            .expect("start");
        // Held back for want of objects: gone, not left open.
        assert!(end_at_stop(&db, empty.clone(), 5_000, true).await.is_none());
        assert!(db.event(empty.id).await.expect("read").is_none());
        // Announced: ended at the stop.
        let ended = end_at_stop(&db, kept.clone(), 5_000, false)
            .await
            .expect("kept");
        assert_eq!(ended.end_ms, Some(5_000));
        let stored = db.event(kept.id).await.expect("read").expect("stored");
        assert_eq!(stored.end_ms, Some(5_000));
    }

    #[tokio::test]
    async fn new_motion_nudges_the_analysis_going_on() {
        let looks = Looks::default();
        // Nothing analysed: the caller starts an analysis itself.
        assert!(!looks.again(7));
        let (nudge, registered) = looks.watch(7);
        assert!(looks.again(7));
        assert!(!looks.again(8));
        // The nudge waits for the analysis, even sent before it waits.
        tokio::time::timeout(Duration::from_secs(1), nudge.notified())
            .await
            .expect("nudged");
        // The analysis ended: not registered any more.
        drop(registered);
        assert!(!looks.again(7));
    }

    #[test]
    fn finds_the_object_at_the_line() {
        // A gate across the bottom of the picture.
        let gate = CrossingLine {
            name: "portail".into(),
            a: [0.2, 0.7],
            b: [0.8, 0.7],
            direction: CrossingDirection::Both,
            objects: vec!["person".into()],
            presence: false,
        };
        let person = |bbox| DetectedObject {
            label: "person".into(),
            score: 0.9,
            bbox: Some(bbox),
            zone: None,
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        };
        // Feet on the gate.
        assert!(at_line(&person([0.4, 0.3, 0.5, 0.72]), &gate));
        // Far away, in the top corner.
        assert!(!at_line(&person([0.0, 0.0, 0.1, 0.2]), &gate));
        // Beyond the end of the gate: measured to its end.
        assert!((distance_to_segment([1.0, 0.7], gate.a, gate.b) - 0.2).abs() < 1e-6);
        // No box: cannot tell, counts.
        let unboxed = DetectedObject {
            bbox: None,
            ..person([0.0; 4])
        };
        assert!(at_line(&unboxed, &gate));
    }
}
