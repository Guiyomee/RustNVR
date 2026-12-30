//! What cameras detect themselves, through their ONVIF events: the list of
//! their detection topics (person, vehicle, animal, doorbell…), read at
//! startup for every camera with an ONVIF port, kept, and read again on
//! demand (« Relire »).
//!
//! Reading lists the topics (`GetEventProperties`), then subscribes for a
//! few seconds: the camera sends the state of each topic, including topics
//! it does not list (a Reolink doorbell lists motion only).
//!
//! The detections chosen on a camera (`MotionSettings::onvif_detections`,
//! used when its detection is on and `detected_by` names the camera) make
//! events: while the camera runs, RustNVR stays subscribed to its
//! events ([`run`]) and tells the event loop when one of them turns on and
//! when they are all off again ([`CameraDetection`]).

use super::Shared;
use super::ptz::{control_error, target};
use rustnvr_api::control::{ControlError, OnvifDetection, OnvifDetections, OnvifListening};
use rustnvr_core::CameraId;
use rustnvr_discovery::events::{
    EventService, Message, Operation, Subscription, Topic, detection_kind,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// Timeout of each ONVIF request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a reading waits for the first states.
const FIRST_WAIT: Duration = Duration::from_secs(3);
/// Then for the rest, when the camera sends them in several parts.
const NEXT_WAIT: Duration = Duration::from_secs(1);
/// Most messages taken per pull.
const PULL_LIMIT: u32 = 100;

/// The detections of each camera, as last read.
#[derive(Default)]
pub(super) struct Catalogs {
    read: std::sync::Mutex<HashMap<String, OnvifDetections>>,
}

impl Catalogs {
    /// The detections of `camera` as last read, if read.
    pub(super) fn get(&self, camera: &str) -> Option<OnvifDetections> {
        self.read
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(camera)
            .cloned()
    }

    fn keep(&self, camera: &str, detections: OnvifDetections) {
        self.read
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(camera.to_owned(), detections);
    }
}

/// The detections of `camera`: those kept, unless `fresh` or never read.
pub(super) async fn detections(
    shared: &Shared,
    camera: &str,
    fresh: bool,
) -> Result<OnvifDetections, ControlError> {
    let listening = shared.listeners.state(camera);
    if !fresh && let Some(d) = shared.onvif.get(camera) {
        return Ok(OnvifDetections { listening, ..d });
    }
    let target = target(shared, camera).await?;
    let service = EventService::connect(&target.device_url, target.credentials, REQUEST_TIMEOUT)
        .await
        .map_err(control_error)?;
    // A camera may not list its topics: the states it sends still tell them.
    let listed = service.topics().await.unwrap_or_else(|e| {
        debug!(camera, error = %e, "ONVIF topics not listed");
        Vec::new()
    });
    let mut messages = Vec::new();
    match service.subscribe(Duration::from_secs(60)).await {
        Ok(subscription) => {
            match service.pull(&subscription, FIRST_WAIT, PULL_LIMIT).await {
                Ok(first) => messages = first,
                Err(e) => debug!(camera, error = %e, "ONVIF states not read"),
            }
            if !messages.is_empty()
                && let Ok(more) = service.pull(&subscription, NEXT_WAIT, PULL_LIMIT).await
            {
                messages.extend(more);
            }
            if let Err(e) = service.unsubscribe(subscription).await {
                debug!(camera, error = %e, "ONVIF subscription not ended");
            }
        }
        Err(e) => debug!(camera, error = %e, "no ONVIF subscription to read the states"),
    }
    let read = catalog(&listed, &messages, jiff::Timestamp::now().as_millisecond());
    shared.onvif.keep(camera, read.clone());
    Ok(OnvifDetections { listening, ..read })
}

/// The detections among the topics `listed` and those of `messages`: the
/// listed ones in their order, then the others as they came; topics that
/// only group others (`RuleEngine`, `RuleEngine/CellMotionDetector`) left
/// out; the last state sent for each.
fn catalog(listed: &[Topic], messages: &[Message], read_ms: i64) -> OnvifDetections {
    let mut names: Vec<(String, bool)> = Vec::new();
    for t in listed {
        if !names.iter().any(|(n, _)| *n == t.name) {
            names.push((t.name.clone(), true));
        }
    }
    for m in messages {
        if !names.iter().any(|(n, _)| *n == m.topic) {
            names.push((m.topic.clone(), false));
        }
    }
    let groups: Vec<bool> = names
        .iter()
        .map(|(n, _)| {
            let prefix = format!("{n}/");
            names.iter().any(|(other, _)| other.starts_with(&prefix))
        })
        .collect();
    let mut out = OnvifDetections {
        read_ms,
        ..OnvifDetections::default()
    };
    for ((topic, announced), group) in names.into_iter().zip(groups) {
        if group {
            continue;
        }
        let Some(kind) = detection_kind(&topic) else {
            out.other_topics += 1;
            continue;
        };
        let state = messages
            .iter()
            .rev()
            .filter(|m| m.topic == topic && m.operation != Operation::Deleted)
            .find_map(Message::state);
        out.detections.push(OnvifDetection {
            topic,
            kind: kind.as_str().to_owned(),
            announced,
            state,
        });
    }
    out
}

/// How long a subscription lasts unless renewed.
const LIFETIME: Duration = Duration::from_secs(120);
/// How often it is renewed.
const RENEW_EVERY: Duration = Duration::from_secs(60);
/// How long a pull waits for messages (the camera answers at once when it
/// has some).
const PULL_WAIT: Duration = Duration::from_secs(5);
/// Shorter, while waiting for the end of a detection.
const QUIET_WAIT: Duration = Duration::from_secs(1);
/// First delay before subscribing again after a failure; doubled up to
/// [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_secs(5);
/// Longest delay between two attempts.
const RETRY_MAX: Duration = Duration::from_secs(300);
/// How often the subscriptions are checked against the cameras running
/// and their chosen detections (also at once when those change).
const CHECK: Duration = Duration::from_secs(30);
/// How long a stopped subscription is waited for before another one starts
/// on the same camera.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// What a camera detects itself changed, among the detections chosen on it:
/// sent to the event loop (`detection::run_events`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CameraDetection {
    /// Camera.
    pub(super) camera: CameraId,
    /// A chosen detection is on; `false`: all of them are off since the
    /// post time of the detection (or the subscription ended).
    pub(super) active: bool,
    /// Objects of the detections on (`person`, `animal`…; none for motion).
    pub(super) labels: Vec<&'static str>,
    /// When, in milliseconds since the Unix epoch (an end: when the last
    /// detection went off).
    pub(super) at_ms: i64,
}

/// One subscription running.
struct Listener {
    topics: Vec<String>,
    cancel: CancellationToken,
    status: Arc<std::sync::Mutex<OnvifListening>>,
    task: tokio::task::JoinHandle<()>,
}

/// The subscriptions of the cameras with chosen detections.
#[derive(Default)]
pub(super) struct Listeners {
    running: std::sync::Mutex<HashMap<CameraId, Listener>>,
    /// Woken when the chosen detections, the pause of the detection or the
    /// cameras change.
    pub(super) changed: tokio::sync::Notify,
}

impl Listeners {
    /// The state of the subscription of `camera`, if it has one.
    pub(super) fn state(&self, camera: &str) -> Option<OnvifListening> {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(id, _)| id.as_str() == camera)
            .map(|(_, l)| l.status.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    /// Checks the subscriptions again now.
    pub(super) fn check(&self) {
        self.changed.notify_one();
    }

    /// Stops the subscriptions not `wanted` any more (or whose detections
    /// changed), waits for them, then starts the missing ones.
    async fn apply(
        &self,
        shared: &Arc<Shared>,
        wanted: &HashMap<CameraId, Vec<String>>,
        sink: &mpsc::Sender<CameraDetection>,
        cancel: &CancellationToken,
    ) {
        let stopped: Vec<Listener> = {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            let gone: Vec<CameraId> = running
                .iter()
                .filter(|(id, l)| wanted.get(*id) != Some(&l.topics) || l.task.is_finished())
                .map(|(id, _)| id.clone())
                .collect();
            gone.iter().filter_map(|id| running.remove(id)).collect()
        };
        // Its last messages (the end of what was on) come before those of
        // the next subscription on the same camera.
        for l in stopped {
            l.cancel.cancel();
            let _ = tokio::time::timeout(STOP_WAIT, l.task).await;
        }
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        for (camera, topics) in wanted {
            if running.contains_key(camera) {
                continue;
            }
            let status = Arc::new(std::sync::Mutex::new(OnvifListening {
                since_ms: jiff::Timestamp::now().as_millisecond(),
                ..OnvifListening::default()
            }));
            let token = cancel.child_token();
            let task = tokio::spawn(listen(
                shared.clone(),
                camera.clone(),
                topics.clone(),
                sink.clone(),
                status.clone(),
                token.clone(),
            ));
            running.insert(
                camera.clone(),
                Listener {
                    topics: topics.clone(),
                    cancel: token,
                    status,
                    task,
                },
            );
        }
    }

    /// Stops every subscription and waits for them.
    async fn stop_all(&self) {
        let all: Vec<Listener> = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, l)| l)
            .collect();
        for l in all {
            l.cancel.cancel();
            let _ = tokio::time::timeout(STOP_WAIT, l.task).await;
        }
    }
}

/// Keeps one subscription per running camera with chosen detections (and
/// an ONVIF port), none while the detection is paused, until `cancel`.
pub(super) async fn run(shared: Arc<Shared>, cancel: CancellationToken) {
    let Some(sink) = shared.camera_detections.clone() else {
        return;
    };
    let mut ticker = tokio::time::interval(CHECK);
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            _ = ticker.tick() => {}
            () = shared.listeners.changed.notified() => {}
        }
        let wanted = wanted(&shared).await;
        shared
            .listeners
            .apply(&shared, &wanted, &sink, &cancel)
            .await;
    }
    shared.listeners.stop_all().await;
}

/// The detections to listen to, by camera.
async fn wanted(shared: &Shared) -> HashMap<CameraId, Vec<String>> {
    if shared.engine.detection_paused.load(Ordering::Relaxed) {
        return HashMap::new();
    }
    let state = shared.state.lock().await;
    state
        .running
        .keys()
        .filter(|id| {
            state
                .configs
                .iter()
                .any(|c| c.id == **id && c.onvif.is_some())
        })
        .filter_map(|id| {
            let topics = state.motion.get(id)?.camera_detections();
            (!topics.is_empty()).then(|| (id.clone(), topics.to_vec()))
        })
        .collect()
}

/// Connects to the event service of `camera` and subscribes.
async fn subscribe(
    shared: &Shared,
    camera: &CameraId,
) -> Result<(EventService, Subscription), String> {
    let target = target(shared, camera.as_str())
        .await
        .map_err(|e| e.to_string())?;
    let service = EventService::connect(&target.device_url, target.credentials, REQUEST_TIMEOUT)
        .await
        .map_err(|e| e.to_string())?;
    let subscription = service
        .subscribe(LIFETIME)
        .await
        .map_err(|e| e.to_string())?;
    Ok((service, subscription))
}

/// Stays subscribed to the events of `camera` and sends the changes of its
/// `topics` to `sink`, until `cancel`; subscribes again after a failure.
async fn listen(
    shared: Arc<Shared>,
    camera: CameraId,
    topics: Vec<String>,
    sink: mpsc::Sender<CameraDetection>,
    status: Arc<std::sync::Mutex<OnvifListening>>,
    cancel: CancellationToken,
) {
    // `since_ms` changes with the state, not with the detections.
    let set_status = |connected: bool, error: Option<String>, active: Vec<String>| {
        let mut s = status.lock().unwrap_or_else(|e| e.into_inner());
        if s.connected != connected || s.error != error {
            s.since_ms = jiff::Timestamp::now().as_millisecond();
        }
        s.connected = connected;
        s.error = error;
        s.active = active;
    };
    let mut watch = Watch::new(camera.clone(), topics);
    let mut retry = RETRY_FIRST;
    loop {
        let session = tokio::select! {
            () = cancel.cancelled() => break,
            s = subscribe(&shared, &camera) => s,
        };
        let failure = match session {
            Err(e) => e,
            Ok((service, mut subscription)) => {
                info!(%camera, "listening to the detections of the camera (ONVIF)");
                set_status(true, None, Vec::new());
                let mut renewed = Instant::now();
                let failure = loop {
                    let wait = if watch.ending() {
                        QUIET_WAIT
                    } else {
                        PULL_WAIT
                    };
                    let pulled = tokio::select! {
                        () = cancel.cancelled() => break None,
                        p = service.pull(&subscription, wait, PULL_LIMIT) => p,
                    };
                    let messages = match pulled {
                        Ok(m) => m,
                        Err(e) => break Some(e.to_string()),
                    };
                    retry = RETRY_FIRST;
                    let now = jiff::Timestamp::now().as_millisecond();
                    for m in &messages {
                        watch.message(m, now);
                    }
                    let options = shared.engine.motion_options();
                    let post = i64::try_from(options.post.as_millis()).unwrap_or(i64::MAX);
                    let max = i64::try_from(options.max_event.as_millis()).unwrap_or(i64::MAX);
                    if let Some(change) = watch.step(now, post, max) {
                        set_status(true, None, watch.active(now, max));
                        let _ = sink.send(change).await;
                    }
                    if renewed.elapsed() >= RENEW_EVERY {
                        if let Err(e) = service.renew(&subscription, LIFETIME).await {
                            // Some cameras do not renew: a new subscription.
                            debug!(%camera, error = %e, "ONVIF subscription not renewed: subscribing again");
                            match service.subscribe(LIFETIME).await {
                                Ok(next) => {
                                    let old = std::mem::replace(&mut subscription, next);
                                    let _ = service.unsubscribe(old).await;
                                }
                                Err(e) => break Some(e.to_string()),
                            }
                        }
                        renewed = Instant::now();
                    }
                };
                if let Err(e) = service.unsubscribe(subscription).await {
                    debug!(%camera, error = %e, "ONVIF subscription not ended");
                }
                // Nothing is known any more: what was on ends now.
                if let Some(change) = watch.reset(jiff::Timestamp::now().as_millisecond()) {
                    let _ = sink.send(change).await;
                }
                match failure {
                    None => break,
                    Some(e) => e,
                }
            }
        };
        warn!(%camera, error = %failure, retry_s = retry.as_secs(), "ONVIF detections of the camera not received");
        set_status(false, Some(failure), Vec::new());
        tokio::select! {
            () = cancel.cancelled() => break,
            () = tokio::time::sleep(retry) => {}
        }
        retry = (retry * 2).min(RETRY_MAX);
    }
    debug!(%camera, "no longer listening to the detections of the camera");
}

/// The chosen detections of a camera, from its messages: when they turn on
/// and when they are all off for the post time.
struct Watch {
    camera: CameraId,
    topics: Vec<String>,
    /// Topics on, and when they were last said to be.
    on: HashMap<String, i64>,
    /// The event loop was told something is on.
    told: bool,
    /// Objects it was told of since.
    labels: Vec<&'static str>,
    /// Since when nothing is on, while it was told something is.
    quiet_since: Option<i64>,
}

impl Watch {
    fn new(camera: CameraId, topics: Vec<String>) -> Self {
        Self {
            camera,
            topics,
            on: HashMap::new(),
            told: false,
            labels: Vec::new(),
            quiet_since: None,
        }
    }

    /// Takes the state of a chosen topic from message `m`, received at `now`.
    fn message(&mut self, m: &Message, now: i64) {
        if !self.topics.contains(&m.topic) {
            return;
        }
        let state = if m.operation == Operation::Deleted {
            Some(false)
        } else {
            m.state()
        };
        match state {
            Some(true) => {
                self.on.insert(m.topic.clone(), now);
            }
            Some(false) => {
                self.on.remove(&m.topic);
            }
            None => {}
        }
    }

    /// The topics on at `now`: one said to be on for longer than `max_ms`
    /// is taken as off (a camera that missed its end).
    fn active(&self, now: i64, max_ms: i64) -> Vec<String> {
        let mut active: Vec<String> = self
            .on
            .iter()
            .filter(|(_, since)| now.saturating_sub(**since) < max_ms)
            .map(|(t, _)| t.clone())
            .collect();
        active.sort();
        active
    }

    /// Waiting for the post time to end a detection.
    fn ending(&self) -> bool {
        self.quiet_since.is_some()
    }

    /// What to tell the event loop at `now`, if anything: something turned
    /// on, a new object, or all off since `post_ms`.
    fn step(&mut self, now: i64, post_ms: i64, max_ms: i64) -> Option<CameraDetection> {
        let active = self.active(now, max_ms);
        if !active.is_empty() {
            self.quiet_since = None;
            let mut labels: Vec<&'static str> = active
                .iter()
                .filter_map(|t| detection_kind(t).and_then(|k| k.object_label()))
                .collect();
            labels.sort_unstable();
            labels.dedup();
            let new_label = labels.iter().any(|l| !self.labels.contains(l));
            if self.told && !new_label {
                return None;
            }
            self.told = true;
            for l in &labels {
                if !self.labels.contains(l) {
                    self.labels.push(*l);
                }
            }
            return Some(CameraDetection {
                camera: self.camera.clone(),
                active: true,
                labels,
                at_ms: now,
            });
        }
        if !self.told {
            return None;
        }
        let quiet = *self.quiet_since.get_or_insert(now);
        if now.saturating_sub(quiet) < post_ms {
            return None;
        }
        self.end(quiet)
    }

    /// Forgets every state (the subscription ended): what was on ends at `now`.
    fn reset(&mut self, now: i64) -> Option<CameraDetection> {
        self.on.clear();
        if !self.told {
            self.quiet_since = None;
            return None;
        }
        let at = self.quiet_since.unwrap_or(now);
        self.end(at)
    }

    fn end(&mut self, at_ms: i64) -> Option<CameraDetection> {
        self.told = false;
        self.labels.clear();
        self.quiet_since = None;
        Some(CameraDetection {
            camera: self.camera.clone(),
            active: false,
            labels: Vec::new(),
            at_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic(name: &str) -> Topic {
        Topic {
            name: name.into(),
            items: Vec::new(),
        }
    }

    fn message(topic: &str, operation: Operation, value: &str) -> Message {
        Message {
            topic: topic.into(),
            operation,
            data: vec![("State".into(), value.into())],
            ..Message::default()
        }
    }

    #[test]
    fn lists_the_detections_of_the_doorbell() {
        // What the Reolink doorbell lists and sends (15/12/2026).
        let listed = [
            "VideoSource/MotionAlarm",
            "VideoSource/ImageTooDark/ImagingService",
            "Media/ProfileChanged",
            "Media/ConfigurationChanged",
            "RuleEngine",
            "RuleEngine/CellMotionDetector",
            "RuleEngine/CellMotionDetector/Motion",
        ]
        .map(topic);
        let sent = [
            message(
                "RuleEngine/CellMotionDetector/Motion",
                Operation::Initialized,
                "false",
            ),
            message(
                "RuleEngine/MyRuleDetector/PeopleDetect",
                Operation::Initialized,
                "false",
            ),
            message(
                "RuleEngine/MyRuleDetector/DogCatDetect",
                Operation::Initialized,
                "false",
            ),
            message("VideoSource/MotionAlarm", Operation::Initialized, "false"),
            message(
                "RuleEngine/MyRuleDetector/PeopleDetect",
                Operation::Changed,
                "true",
            ),
        ];
        let got = catalog(&listed, &sent, 7);
        assert_eq!(got.read_ms, 7);
        let rows: Vec<(&str, &str, bool, Option<bool>)> = got
            .detections
            .iter()
            .map(|d| (d.topic.as_str(), d.kind.as_str(), d.announced, d.state))
            .collect();
        assert_eq!(
            rows,
            [
                ("VideoSource/MotionAlarm", "motion_alarm", true, Some(false)),
                (
                    "RuleEngine/CellMotionDetector/Motion",
                    "motion",
                    true,
                    Some(false)
                ),
                (
                    "RuleEngine/MyRuleDetector/PeopleDetect",
                    "person",
                    false,
                    Some(true)
                ),
                (
                    "RuleEngine/MyRuleDetector/DogCatDetect",
                    "animal",
                    false,
                    Some(false)
                ),
            ]
        );
        // Too dark, profile and configuration changed.
        assert_eq!(got.other_topics, 3);
    }

    #[test]
    fn a_camera_listing_nothing_is_read_from_what_it_sends() {
        let got = catalog(
            &[],
            &[message(
                "RuleEngine/CellMotionDetector/Motion",
                Operation::Initialized,
                "true",
            )],
            0,
        );
        assert_eq!(got.detections.len(), 1);
        assert_eq!(got.detections[0].state, Some(true));
        assert!(!got.detections[0].announced);
        assert_eq!(catalog(&[], &[], 0), OnvifDetections::default());
    }

    const PEOPLE: &str = "RuleEngine/MyRuleDetector/PeopleDetect";
    const ANIMALS: &str = "RuleEngine/MyRuleDetector/DogCatDetect";
    const MOTION: &str = "RuleEngine/CellMotionDetector/Motion";
    const POST: i64 = 10_000;
    const MAX: i64 = 600_000;

    fn state(topic: &str, on: bool) -> Message {
        message(topic, Operation::Changed, if on { "true" } else { "false" })
    }

    fn watch(topics: &[&str]) -> Watch {
        Watch::new(
            CameraId::new("sonnette").expect("id"),
            topics.iter().map(|t| (*t).to_owned()).collect(),
        )
    }

    #[test]
    fn a_detection_starts_then_ends_after_the_post_time() {
        let mut w = watch(&[PEOPLE, MOTION]);
        // Not chosen: nothing.
        w.message(&state(ANIMALS, true), 0);
        assert_eq!(w.step(0, POST, MAX), None);
        w.message(&state(PEOPLE, true), 1_000);
        let on = w.step(1_000, POST, MAX).expect("on");
        assert!(on.active);
        assert_eq!(on.labels, ["person"]);
        assert_eq!(on.at_ms, 1_000);
        // Still on: nothing new to tell.
        w.message(&state(MOTION, true), 2_000);
        assert_eq!(w.step(2_000, POST, MAX), None);
        w.message(&state(PEOPLE, false), 3_000);
        w.message(&state(MOTION, false), 3_000);
        assert_eq!(w.step(3_000, POST, MAX), None);
        assert!(w.ending());
        // On again within the post time: the same detection goes on.
        w.message(&state(MOTION, true), 5_000);
        assert_eq!(w.step(5_000, POST, MAX), None);
        assert!(!w.ending());
        w.message(&message(MOTION, Operation::Deleted, "true"), 6_000);
        assert_eq!(w.step(6_000, POST, MAX), None);
        assert_eq!(w.step(15_000, POST, MAX), None);
        let off = w.step(16_000, POST, MAX).expect("off");
        assert!(!off.active);
        assert_eq!(off.at_ms, 6_000);
        assert!(!w.ending());
        assert_eq!(w.step(17_000, POST, MAX), None);
    }

    #[test]
    fn a_new_object_is_told_and_a_lost_subscription_ends_the_detection() {
        let mut w = watch(&[MOTION, PEOPLE, ANIMALS]);
        w.message(&state(MOTION, true), 0);
        let first = w.step(0, POST, MAX).expect("on");
        assert!(first.active && first.labels.is_empty());
        w.message(&state(ANIMALS, true), 1_000);
        assert_eq!(w.step(1_000, POST, MAX).expect("animal").labels, ["animal"]);
        // Sorted by topic.
        assert_eq!(w.active(1_000, MAX), [MOTION, ANIMALS]);
        let lost = w.reset(2_000).expect("end");
        assert_eq!((lost.active, lost.at_ms), (false, 2_000));
        assert_eq!(w.reset(3_000), None);
        assert!(w.active(3_000, MAX).is_empty());
    }

    #[test]
    fn a_detection_the_camera_never_ends_lasts_the_longest_event() {
        let mut w = watch(&[PEOPLE]);
        w.message(&state(PEOPLE, true), 0);
        assert!(w.step(0, POST, MAX).is_some());
        assert_eq!(w.step(MAX - 1, POST, MAX), None);
        assert_eq!(w.step(MAX, POST, MAX), None);
        let off = w.step(MAX + POST, POST, MAX).expect("off");
        assert_eq!((off.active, off.at_ms), (false, MAX));
    }
}
