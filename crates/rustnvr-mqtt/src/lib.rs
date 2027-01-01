//! MQTT client of RustNVR, with Home Assistant MQTT discovery.
//!
//! Topics (`<p>` is `mqtt.topic_prefix`, `rustnvr` by default):
//!
//! | Topic | Payload | Retained |
//! |---|---|---|
//! | `<p>/availability` | `online` / `offline` (last will) | yes |
//! | `<p>/<camera>/status` | `online` / `offline` (camera connected) | yes |
//! | `<p>/<camera>/motion` | `ON` / `OFF` (event ongoing) | yes |
//! | `<p>/<camera>/motion_detection` | `ON` / `OFF` (detection enabled) | yes |
//! | `<p>/<camera>/motion_detection/set` | `ON` / `OFF` (command) | — |
//! | `<p>/<camera>/recording` | `ON` / `OFF` (recording enabled) | yes |
//! | `<p>/<camera>/record_mode` | `Continu` / `Sur mouvement` / `Arrêté`, in the language of RustNVR (`web.language`) | yes |
//! | `<p>/<camera>/record_mode/set` | one of these in any language, or `continuous` / `motion` / `off` (command) | — |
//! | `<p>/<camera>/event/create` | `PRESS` or a number of seconds (command): a manual event; `ON` opens one (an hour at most), `OFF` ends those running | — |
//! | `<p>/<camera>/capture/take` | any payload (command): a picture now, on `capture` | — |
//! | `<p>/<camera>/reboot` | any payload (command): restarts the camera (ONVIF) | — |
//! | `<p>/<camera>/night` | `ON` / `OFF` (night vision: black and white picture), once known | yes |
//! | `<p>/<camera>/capture` | JPEG of the last picture taken on command | yes |
//! | `<p>/<camera>/audio` | `ON` / `OFF` (sound recorded) | yes |
//! | `<p>/<camera>/audio/set` | `ON` / `OFF` (command) | — |
//! | `<p>/<camera>/active` | `ON` / `OFF` (camera running, not paused) | yes |
//! | `<p>/<camera>/active/set` | `ON` / `OFF` (command: resume / pause until restart) | — |
//! | `<p>/<camera>/notifications` | `ON` / `OFF` (notifications of its detections sent) | yes |
//! | `<p>/<camera>/notifications/set` | `ON` / `OFF` (command) | — |
//! | `<p>/<camera>/person` | `ON` / `OFF` (person recognized, optional AI) | yes |
//! | `<p>/<camera>/vehicle` | `ON` / `OFF` (car, truck, bus, motorcycle, bicycle… recognized) | yes |
//! | `<p>/<camera>/animal` | `ON` / `OFF` (dog, cat, bird… recognized) | yes |
//! | `<p>/<camera>/clip_pending` | `ON` / `OFF` (the clip of an ended event is being made, `[mqtt.clips]`) | yes |
//! | `<p>/<camera>/clip` | JSON of the last event clip made (`clip_url`, `id`, `start_ms`, `end_ms`, `objects`, `bytes`) | yes |
//! | `<p>/<camera>/snapshot` | JPEG of the last event | yes |
//! | `<p>/<camera>/<object>/snapshot` | JPEG of the last recognized object of that kind (`person`, `car`…), boxes drawn | yes |
//! | `<p>/<camera>/event` | JSON of each event change | no |
//! | `<p>/<camera>/crossing` | JSON of each crossing of a line (`line`, `direction`, `at_ms`, `today`, `object`) | no |
//! | `<p>/<camera>/line/<line>/today` | crossings of the line since midnight | yes |
//! | `<p>/<camera>/line/<line>/present` | who is inside (lines counting the presence) | yes |
//! | `<p>/<camera>/line/<line>/presence/reset` | any payload (command): count from zero again | — |
//! | `<p>/<camera>/count/<object>` | how many objects of that kind (`car`, `dog`…, those chosen for the camera; persons: `person_count`) on the last picture analysed; 0 when the event ends, unless the camera keeps the counts | yes |
//! | `<p>/<camera>/zone/<zone>/count/<object>` | the same inside a detection zone (objects placed by the bottom middle of their box) | yes |
//! | `<p>/<camera>/ptz/preset/set` | name of a PTZ preset (command): the motorised camera goes there | — |
//! | `<p>/<camera>/sound` | name of the message chosen to play through the loudspeaker (cameras with one) | yes |
//! | `<p>/<camera>/sound/set` | name of a sound (command): chooses the message | — |
//! | `<p>/<camera>/sound/play` | `PRESS` (command): plays the chosen message; or the name of a sound: plays that one | — |
//! | `<p>/<camera>/sound/say` | a text (command, at most 200 characters): said through the loudspeaker by the text to speech | — |
//! | `<p>/<camera>/ptz/move` | `left`, `right`, `up`, `down`, `zoom_in` or `zoom_out` (command): a short move of the motorised camera | — |
//! | `<p>/detection` | `ON` / `OFF` (motion detection running, not paused) | yes |
//! | `<p>/detection/set` | `ON` / `OFF` (command): resumes or pauses detection on every camera | — |
//! | `<p>/cameras_online` | number | yes |
//! | `<p>/disk_used_percent` | number (local recordings disk) | yes |
//! | `<p>/disk_low` | `ON` / `OFF` (a destination is short of space) | yes |
//! | `<p>/storage_problem` | `ON` / `OFF` (a destination cannot be used: share not mounted, not writable…) | yes |
//! | `<p>/backup_problem` | `ON` / `OFF` (a backup job is in alert: no successful backup for too long, deletions blocked) | yes |
//! | `<p>/last_backup` | end of the last successful backup (UTC, ISO 8601) | yes |
//! | `<p>/backup/run` | any payload (command): every enabled backup job makes a pass now | — |
//!
//! Messages are queued without ever blocking the NVR: when the broker is
//! unreachable the client reconnects with an increasing delay, and the whole
//! state is published again once connected.

mod discovery;
mod names;

pub use names::{Names, RECORD_MODE_KEYS};
use rumqttc::{
    AsyncClient, Event, EventLoop, LastWill, MqttOptions, Packet, QoS, TlsConfiguration, Transport,
};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject as _;
use rustls::{ClientConfig, RootCertStore};
use rustnvr_core::config::{MqttConfig, RecordMode};
use rustnvr_core::{
    CameraId, DetectionEvent, EventBus, EventClipState, EventKind, NvrEvent, Secret, StreamRole,
};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Queued requests between the NVR and the network task.
const REQUEST_CAPACITY: usize = 1024;
/// Largest message sent (snapshots).
const MAX_OUTGOING: usize = 8 << 20;
/// Largest message accepted (commands are tiny).
const MAX_INCOMING: usize = 64 << 10;
const KEEP_ALIVE: Duration = Duration::from_secs(30);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(30);
/// Period of the NVR-wide sensors.
const SYSTEM_PERIOD: Duration = Duration::from_secs(60);
/// Length of a manual event when the command gives none.
const MANUAL_EVENT_SECONDS: u32 = 30;
/// Longest manual event.
const MAX_MANUAL_EVENT_SECONDS: u32 = 3600;

/// Future returned by [`NvrView`] methods.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Current state of a camera, as published.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraView {
    /// Identifier.
    pub id: CameraId,
    /// Display name.
    pub name: String,
    /// Main stream connected.
    pub online: bool,
    /// Recording enabled.
    pub recording: bool,
    /// When it records, if enabled.
    pub record_mode: RecordMode,
    /// Motion detection enabled.
    pub motion_enabled: bool,
    /// Motion event ongoing.
    pub motion_active: bool,
    /// Sound recorded with the video.
    pub audio_enabled: bool,
    /// Enabled and not paused (the « Caméra active » switch).
    pub active: bool,
    /// Notifications of its detections are sent (webhooks).
    pub notifications: bool,
    /// An ONVIF port is set: the camera can be restarted from MQTT.
    pub onvif: bool,
    /// Films in night vision, once known.
    pub night: Option<bool>,
    /// Maker, model, firmware and serial number read through ONVIF (shown
    /// on the device in Home Assistant), once read.
    pub device: Option<DeviceView>,
    /// Object recognition is configured: a « person » sensor is announced.
    pub person_detection: bool,
    /// Lines counting the presence: name, who is inside.
    pub presence: Vec<(String, u64)>,
    /// Names of the PTZ presets of a motorised camera (empty: no selector).
    pub ptz_presets: Vec<String>,
    /// A motorised camera (it answered in ONVIF PTZ): move buttons.
    pub ptz: bool,
    /// Sounds that can be played through its loudspeaker (empty: it has none
    /// RustNVR can use, no message selector).
    pub sounds: Vec<SoundView>,
    /// It has a loudspeaker and the text to speech is installed: a text to
    /// say.
    pub speech: bool,
    /// Counts of recognized objects to announce: zone (`None`: the whole
    /// picture) and label (`car`), as given by `MotionSettings::counters`
    /// (empty without object recognition).
    pub counters: Vec<(Option<String>, String)>,
    /// The counts keep their last value when the motion ends.
    pub keep_counts: bool,
}

/// A count of recognized objects of a camera (`count/car`,
/// `zone/allee/count/car`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Counter {
    /// Detection zone (`None`: the whole picture).
    pub(crate) zone: Option<String>,
    /// Label of the objects (`car`).
    pub(crate) label: String,
    /// Topic level under the camera.
    pub(crate) level: String,
}

impl Counter {
    pub(crate) fn new(zone: Option<&str>, label: &str) -> Self {
        let level = match zone {
            Some(z) => format!("zone/{}/count/{}", topic_label(z), topic_label(label)),
            None => format!("count/{}", topic_label(label)),
        };
        Self {
            zone: zone.map(str::to_owned),
            label: label.to_owned(),
            level,
        }
    }
}

/// The values of `counters` after a change of event `e` (objects of the AI
/// on its last picture analysed, 0 once it ended); `None` when they stay as
/// they are: a camera keeping its counts (`keep`), at the end of the event
/// or while it has no object yet.
fn counts_of(counters: &[Counter], e: &DetectionEvent, keep: bool) -> Option<Vec<usize>> {
    let ended = e.end_ms.is_some();
    let analysed: Vec<_> = e.objects.iter().filter(|o| !o.by_camera).collect();
    if keep && (ended || analysed.is_empty()) {
        return None;
    }
    Some(
        counters
            .iter()
            .map(|counter| {
                if ended {
                    return 0;
                }
                analysed
                    .iter()
                    .filter(|o| o.label == counter.label)
                    .filter(|o| counter.zone.is_none() || o.zone == counter.zone)
                    .count()
            })
            .collect(),
    )
}

/// Whether the text of `key` in the translation files of the interface is
/// used by the server: names of the Home Assistant entities
/// (`homeAssistant.*`) and of the recognized objects (`objects.*`,
/// `common.person`), messages of the notifications (`notifications.*`).
pub fn server_text(key: &str) -> bool {
    ["homeAssistant.", "objects.", "notifications."]
        .iter()
        .any(|area| key.starts_with(area))
        || key == "common.person"
}

/// Longest text said through a loudspeaker (`sound/say`), in characters.
pub const MAX_SAY_CHARS: usize = 200;

/// A sound that can be played through a camera's loudspeaker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundView {
    /// Identifier (given back to [`NvrView::play_sound`]).
    pub id: String,
    /// Name given to it; those of RustNVR are named here, in the language of
    /// RustNVR.
    pub name: String,
    /// Comes with RustNVR.
    pub builtin: bool,
}

/// Names of the sounds of RustNVR, by identifier: keys of their texts.
pub const BUILTIN_SOUNDS: [(&str, &str); 3] = [
    ("builtin-chime", "homeAssistant.soundChime"),
    ("builtin-beep", "homeAssistant.soundBeep"),
    ("builtin-alarm", "homeAssistant.soundAlarm"),
];

/// Name of a sound as offered in Home Assistant.
fn sound_name(names: &Names, s: &SoundView) -> String {
    BUILTIN_SOUNDS
        .iter()
        .find(|(id, _)| s.builtin && *id == s.id)
        .map_or_else(|| s.name.clone(), |(_, key)| names.get(key))
}

/// The sound named `wanted` (its name in Home Assistant, its own name or
/// its identifier, in any case).
fn find_sound<'a>(names: &Names, sounds: &'a [SoundView], wanted: &str) -> Option<&'a SoundView> {
    let wanted = wanted.trim().to_lowercase();
    sounds.iter().find(|s| {
        s.id == wanted
            || s.name.to_lowercase() == wanted
            || sound_name(names, s).to_lowercase() == wanted
    })
}

/// A short move of a motorised camera (Home Assistant buttons).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PtzStep {
    /// Turns left.
    Left,
    /// Turns right.
    Right,
    /// Tilts up.
    Up,
    /// Tilts down.
    Down,
    /// Zooms in.
    ZoomIn,
    /// Zooms out.
    ZoomOut,
}

impl PtzStep {
    /// Every step: payload, entity key, name and icon of its button.
    pub(crate) const ALL: [(PtzStep, &'static str, &'static str, &'static str); 6] = [
        (
            PtzStep::Left,
            "left",
            "homeAssistant.ptzLeft",
            "mdi:arrow-left-bold",
        ),
        (
            PtzStep::Right,
            "right",
            "homeAssistant.ptzRight",
            "mdi:arrow-right-bold",
        ),
        (
            PtzStep::Up,
            "up",
            "homeAssistant.ptzUp",
            "mdi:arrow-up-bold",
        ),
        (
            PtzStep::Down,
            "down",
            "homeAssistant.ptzDown",
            "mdi:arrow-down-bold",
        ),
        (
            PtzStep::ZoomIn,
            "zoom_in",
            "homeAssistant.ptzZoomIn",
            "mdi:magnify-plus",
        ),
        (
            PtzStep::ZoomOut,
            "zoom_out",
            "homeAssistant.ptzZoomOut",
            "mdi:magnify-minus",
        ),
    ];

    /// The step named by a `<p>/<camera>/ptz/move` payload.
    pub fn parse(payload: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(payload).ok()?.trim();
        Self::ALL
            .iter()
            .find(|(_, key, _, _)| key.eq_ignore_ascii_case(text))
            .map(|(step, _, _, _)| *step)
    }

    /// Pan, tilt and zoom speeds of the step (-1..1).
    pub fn velocity(self) -> (f32, f32, f32) {
        match self {
            PtzStep::Left => (-0.5, 0.0, 0.0),
            PtzStep::Right => (0.5, 0.0, 0.0),
            PtzStep::Up => (0.0, 0.5, 0.0),
            PtzStep::Down => (0.0, -0.5, 0.0),
            PtzStep::ZoomIn => (0.0, 0.0, 0.5),
            PtzStep::ZoomOut => (0.0, 0.0, -0.5),
        }
    }
}

/// The record of a camera, for the Home Assistant device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceView {
    /// Maker.
    pub manufacturer: Option<String>,
    /// Model.
    pub model: Option<String>,
    /// Firmware version.
    pub firmware: Option<String>,
    /// Serial number.
    pub serial: Option<String>,
}

/// NVR-wide figures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemView {
    /// Connected cameras.
    pub cameras_online: usize,
    /// Used fraction of the local recordings disk, in percent.
    pub disk_used_percent: Option<f32>,
    /// A storage destination is short of space.
    pub low_space: bool,
    /// A storage destination cannot be used (share not mounted, not
    /// writable, not answering).
    pub storage_problem: bool,
    /// A backup job is in alert (no successful backup for too long,
    /// deletions blocked).
    pub backup_problem: bool,
    /// End of the last successful backup of any job (milliseconds since the
    /// Unix epoch).
    pub last_backup_ms: Option<i64>,
    /// Motion detection is paused on every camera.
    pub detection_paused: bool,
}

/// What the MQTT client reads from, and asks to, the NVR.
pub trait NvrView: Send + Sync + 'static {
    /// Every configured camera.
    fn cameras(&self) -> BoxFuture<'_, Vec<CameraView>>;
    /// NVR-wide figures.
    fn system(&self) -> BoxFuture<'_, SystemView>;
    /// Switches motion detection of a camera (command from MQTT).
    fn set_motion_enabled(
        &self,
        camera: CameraId,
        enabled: bool,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Switches the recording of the sound of a camera (command from MQTT).
    fn set_audio_enabled(
        &self,
        camera: CameraId,
        enabled: bool,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Resumes a camera, or pauses it until RustNVR restarts (command from
    /// MQTT).
    fn set_camera_active(
        &self,
        camera: CameraId,
        active: bool,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Sends the notifications of the detections of a camera, or mutes them
    /// (command from MQTT).
    fn set_notifications(
        &self,
        camera: CameraId,
        enabled: bool,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Starts the presence count of the line of `camera` whose topic level
    /// is `label` again from zero (command from MQTT).
    fn reset_presence(&self, camera: CameraId, label: String) -> BoxFuture<'_, Result<(), String>>;
    /// Sends a motorised camera to its preset named `name` (command from MQTT).
    fn ptz_goto(&self, camera: CameraId, name: String) -> BoxFuture<'_, Result<(), String>>;
    /// Moves a motorised camera a little (command from MQTT).
    fn ptz_step(&self, camera: CameraId, step: PtzStep) -> BoxFuture<'_, Result<(), String>>;
    /// Records `camera` all the time, on motion, or not at all (`None`)
    /// (command from MQTT).
    fn set_record_mode(
        &self,
        camera: CameraId,
        mode: Option<RecordMode>,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Starts an event of `seconds` on `camera` (command from MQTT); its
    /// identifier.
    fn manual_event(&self, camera: CameraId, seconds: u32) -> BoxFuture<'_, Result<i64, String>>;
    /// Ends the manual events running on `camera` now (command `OFF` from
    /// MQTT); how many there were.
    fn end_manual_events(&self, camera: CameraId) -> BoxFuture<'_, Result<usize, String>>;
    /// Restarts `camera` through ONVIF (command from MQTT).
    fn reboot_camera(&self, camera: CameraId) -> BoxFuture<'_, Result<(), String>>;
    /// A picture of `camera` now, as a JPEG (command from MQTT).
    fn capture(&self, camera: CameraId) -> BoxFuture<'_, Result<Vec<u8>, String>>;
    /// Pauses motion detection on every camera, or resumes it (command from
    /// MQTT).
    fn set_detection_paused(&self, paused: bool) -> BoxFuture<'_, Result<(), String>>;
    /// Starts a pass of every enabled backup job now (command from MQTT).
    fn run_backups(&self) -> BoxFuture<'_, Result<(), String>>;
    /// Plays the sound `sound` (its identifier) through the loudspeaker of
    /// `camera` (command from MQTT).
    fn play_sound(&self, camera: CameraId, sound: String) -> BoxFuture<'_, Result<(), String>>;
    /// Says `text` through the loudspeaker of `camera`, by the text to
    /// speech (command from MQTT).
    fn say(&self, camera: CameraId, text: String) -> BoxFuture<'_, Result<(), String>>;
    /// The enrolled people for live face recognition: `(id, name)`, so MQTT
    /// can announce one binary sensor per person. Empty when the feature is
    /// off or nobody is enrolled.
    fn people(&self) -> BoxFuture<'_, Vec<(i64, String)>>;
    /// Identifiers of everyone ever enrolled, removed since or not: the
    /// broker may still keep the sensors of those not in [`Self::people`].
    fn known_people(&self) -> BoxFuture<'_, Vec<i64>>;
}

/// Resolved connection settings.
#[derive(Clone, Debug)]
pub struct MqttSettings {
    /// Broker host.
    pub host: String,
    /// Broker port.
    pub port: u16,
    /// User name and password.
    pub credentials: Option<(String, Secret)>,
    /// Client identifier.
    pub client_id: String,
    /// Root of RustNVR topics.
    pub topic_prefix: String,
    /// Home Assistant discovery prefix, if discovery is enabled.
    pub discovery_prefix: Option<String>,
    /// Encrypt the connection.
    pub tls: bool,
    /// Certificate authority of the broker (PEM); system authorities otherwise.
    pub ca_file: Option<PathBuf>,
    /// Event clips are made (`[mqtt.clips]`): their sensors are announced.
    pub clips: bool,
    /// Names shown in Home Assistant, in the language of RustNVR (empty
    /// from [`MqttSettings::from_config`]: the application gives them).
    pub names: Names,
}

impl MqttSettings {
    /// Settings of an enabled `[mqtt]` section, resolving the password.
    pub fn from_config(
        c: &MqttConfig,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let password = c.resolve_password(env)?;
        let credentials = match (&c.username, password) {
            (Some(u), p) if !u.is_empty() => Some((u.clone(), p.unwrap_or_default())),
            _ => None,
        };
        Ok(Self {
            host: c.host.trim().to_owned(),
            port: c.port,
            credentials,
            client_id: c.client_id.clone(),
            topic_prefix: c.topic_prefix.clone(),
            discovery_prefix: c.discovery.then(|| c.discovery_prefix.clone()),
            tls: c.tls,
            ca_file: c.ca_file.clone(),
            clips: c.clips.enabled,
            names: Names::default(),
        })
    }
}

/// Connection state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MqttStatus {
    /// Connected to the broker.
    pub connected: bool,
    /// Last error, while not connected.
    pub error: Option<String>,
}

/// A running client.
pub struct MqttHandle {
    task: JoinHandle<()>,
    cancel: CancellationToken,
    /// Connection state.
    pub status: watch::Receiver<MqttStatus>,
}

impl MqttHandle {
    /// Publishes `offline`, disconnects and waits for the client to stop.
    pub async fn stop(self) {
        self.cancel.cancel();
        if tokio::time::timeout(Duration::from_secs(5), self.task)
            .await
            .is_err()
        {
            tracing::warn!("MQTT client did not stop in time");
        }
    }
}

/// Starts the client.
pub fn spawn_mqtt(
    settings: MqttSettings,
    view: Arc<dyn NvrView>,
    events: &EventBus,
    cancel: CancellationToken,
) -> MqttHandle {
    let topics = Topics {
        prefix: settings.topic_prefix.clone(),
    };
    let mut options = MqttOptions::new(&settings.client_id, &settings.host, settings.port);
    options
        .set_keep_alive(KEEP_ALIVE)
        .set_max_packet_size(MAX_INCOMING, MAX_OUTGOING)
        .set_request_channel_capacity(REQUEST_CAPACITY)
        .set_last_will(LastWill::new(
            topics.availability(),
            "offline",
            QoS::AtLeastOnce,
            true,
        ));
    if let Some((user, password)) = &settings.credentials {
        options.set_credentials(user, password.expose());
    }
    let tls_error = if settings.tls {
        match tls_config(settings.ca_file.as_deref()) {
            Ok(config) => {
                options.set_transport(Transport::tls_with_config(TlsConfiguration::Rustls(
                    Arc::new(config),
                )));
                None
            }
            Err(e) => Some(e),
        }
    } else {
        None
    };
    let (client, eventloop) = AsyncClient::new(options, REQUEST_CAPACITY);
    let (status_tx, status) = watch::channel(MqttStatus::default());
    if let Some(error) = tls_error {
        tracing::warn!(%error, "MQTT not started: TLS configuration");
        status_tx.send_replace(MqttStatus {
            connected: false,
            error: Some(error),
        });
        let wait = cancel.clone();
        return MqttHandle {
            task: tokio::spawn(async move {
                wait.cancelled().await;
                drop(status_tx);
            }),
            cancel,
            status,
        };
    }
    let client = Client {
        client,
        topics,
        settings,
        view,
        status: status_tx,
        announced: HashSet::new(),
        presence_labels: HashMap::new(),
        counters: HashMap::new(),
        counts: HashMap::new(),
        keep_counts: HashSet::new(),
        ptz_announced: HashSet::new(),
        ptz_moves_announced: HashSet::new(),
        sounds: HashMap::new(),
        objects_on: HashSet::new(),
        clips_making: HashMap::new(),
        person_counts: HashMap::new(),
        announced_people: HashSet::new(),
        dropped: 0,
    };
    MqttHandle {
        task: tokio::spawn(client.run(eventloop, events.subscribe(), cancel.clone())),
        cancel,
        status,
    }
}

/// TLS client configuration: the broker certificate is checked against
/// `ca_file` (PEM) if given, else against the system certificate authorities.
fn tls_config(ca_file: Option<&Path>) -> Result<ClientConfig, String> {
    let mut roots = RootCertStore::empty();
    match ca_file {
        Some(path) => {
            let certs = CertificateDer::pem_file_iter(path)
                .map_err(|e| format!("mqtt.ca_file {}: {e}", path.display()))?;
            for cert in certs {
                let cert = cert.map_err(|e| format!("mqtt.ca_file {}: {e}", path.display()))?;
                roots
                    .add(cert)
                    .map_err(|e| format!("mqtt.ca_file {}: {e}", path.display()))?;
            }
        }
        None => {
            let native = rustls_native_certs::load_native_certs();
            for cert in native.certs {
                // Unusable system certificates are skipped, as browsers do.
                let _ = roots.add(cert);
            }
        }
    }
    if roots.is_empty() {
        return Err("TLS : aucun certificat d'autorité utilisable".to_owned());
    }
    // rustls 0.23.48 deprecates `ring` (no post-quantum key exchange); kept
    // as is until moving to `aws-lc-rs`, a change of its own.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())
        .map(|b| b.with_root_certificates(roots).with_no_client_auth())
}

/// Topic names.
#[derive(Clone)]
pub(crate) struct Topics {
    prefix: String,
}

impl Topics {
    pub(crate) fn availability(&self) -> String {
        format!("{}/availability", self.prefix)
    }
    pub(crate) fn camera(&self, cam: &CameraId, what: &str) -> String {
        format!("{}/{cam}/{what}", self.prefix)
    }
    pub(crate) fn system(&self, what: &str) -> String {
        format!("{}/{what}", self.prefix)
    }
    /// Camera and line (topic level) of a
    /// `<p>/<camera>/line/<line>/presence/reset` command.
    fn presence_reset(&self, topic: &str) -> Option<(CameraId, String)> {
        let rest = topic.strip_prefix(&self.prefix)?.strip_prefix('/')?;
        let rest = rest.strip_suffix("/presence/reset")?;
        let (cam, label) = rest.split_once("/line/")?;
        if label.is_empty() || label.contains('/') {
            return None;
        }
        Some((CameraId::new(cam).ok()?, label.to_owned()))
    }

    /// Camera of a `<p>/<camera>/<command>` topic.
    fn camera_command(&self, topic: &str, command: &str) -> Option<CameraId> {
        let rest = topic.strip_prefix(&self.prefix)?.strip_prefix('/')?;
        let cam = rest.strip_suffix(command)?.strip_suffix('/')?;
        if cam.contains('/') {
            return None;
        }
        CameraId::new(cam).ok()
    }

    /// Camera of a `<p>/<camera>/ptz/preset/set` command.
    fn ptz_preset(&self, topic: &str) -> Option<CameraId> {
        self.camera_command(topic, "ptz/preset/set")
    }

    /// Camera and switch of a `<p>/<camera>/motion_detection/set`,
    /// `<p>/<camera>/audio/set`, `<p>/<camera>/active/set` or
    /// `<p>/<camera>/notifications/set` topic.
    fn command(&self, topic: &str) -> Option<(CameraId, Switch)> {
        let rest = topic.strip_prefix(&self.prefix)?.strip_prefix('/')?;
        let (cam, switch) = if let Some(cam) = rest.strip_suffix("/motion_detection/set") {
            (cam, Switch::Motion)
        } else if let Some(cam) = rest.strip_suffix("/active/set") {
            (cam, Switch::Active)
        } else if let Some(cam) = rest.strip_suffix("/notifications/set") {
            (cam, Switch::Notifications)
        } else {
            (rest.strip_suffix("/audio/set")?, Switch::Audio)
        };
        Some((CameraId::new(cam).ok()?, switch))
    }
}

/// Camera setting switched by an MQTT command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Switch {
    Motion,
    Audio,
    Active,
    Notifications,
}

fn on_off(v: bool) -> &'static str {
    if v { "ON" } else { "OFF" }
}

/// `ON` / `OFF` command payload.
fn parse_on_off(payload: &[u8]) -> Option<bool> {
    match payload.trim_ascii() {
        b"ON" | b"on" | b"true" | b"1" => Some(true),
        b"OFF" | b"off" | b"false" | b"0" => Some(false),
        _ => None,
    }
}

/// Published name of the recording mode of `c`.
fn record_mode_name(names: &Names, c: &CameraView) -> String {
    names.record_mode(c.recording.then_some(c.record_mode))
}

/// Recording mode asked by a `record_mode/set` command: an option of the
/// selector (in any language), or `continuous` / `motion` / `off`.
fn parse_record_mode(names: &Names, payload: &[u8]) -> Option<Option<RecordMode>> {
    let text = std::str::from_utf8(payload).ok()?.trim();
    match text.to_ascii_lowercase().as_str() {
        "continuous" => return Some(Some(RecordMode::Continuous)),
        "motion" => return Some(Some(RecordMode::Motion)),
        "off" => return Some(None),
        _ => {}
    }
    names.parse_record_mode(text)
}

/// What a manual event command asks for.
#[derive(Debug, PartialEq, Eq)]
enum ManualCommand {
    /// An event of so many seconds.
    Start(u32),
    /// The end of those running (`OFF`).
    End,
}

/// A manual event command: `ON` opens one for an hour at most (until
/// `OFF`), `OFF` ends those running, else [`event_seconds`].
fn event_command(payload: &[u8]) -> ManualCommand {
    let text = std::str::from_utf8(payload).unwrap_or("").trim();
    if text.eq_ignore_ascii_case("on") {
        ManualCommand::Start(MAX_MANUAL_EVENT_SECONDS)
    } else if text.eq_ignore_ascii_case("off") {
        ManualCommand::End
    } else {
        ManualCommand::Start(event_seconds(payload))
    }
}

/// Length of a manual event: a number of seconds (1 to an hour), else the
/// default (the `PRESS` of a Home Assistant button).
fn event_seconds(payload: &[u8]) -> u32 {
    std::str::from_utf8(payload)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .filter(|s| (1..=MAX_MANUAL_EVENT_SECONDS).contains(s))
        .unwrap_or(MANUAL_EVENT_SECONDS)
}

/// A score with 3 decimals (an `f32` would print as 0.8700000047683716).
fn round3(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 1000.0
}

/// Object kind as a topic level (`traffic light` → `traffic_light`): never
/// `/`, `+` nor `#`.
pub fn topic_label(label: &str) -> String {
    let level: String = label
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if level.is_empty() {
        "object".to_owned()
    } else {
        level
    }
}

fn event_json(e: &DetectionEvent) -> String {
    let objects: Vec<serde_json::Value> = e
        .objects
        .iter()
        .map(|o| {
            let mut v = serde_json::json!({ "label": o.label, "score": round3(o.score) });
            if let Some(b) = o.bbox {
                v["bbox"] = b.map(round3).to_vec().into();
            }
            if let Some(z) = &o.zone {
                v["zone"] = z.as_str().into();
            }
            if let Some(p) = &o.plate {
                v["plate"] = p.as_str().into();
            }
            if let Some(owner) = &o.plate_owner {
                v["plate_owner"] = owner.as_str().into();
            }
            if o.by_camera {
                v["by_camera"] = true.into();
            }
            if o.parked {
                v["parked"] = true.into();
            }
            v
        })
        .collect();
    let mut v = serde_json::json!({
        "id": e.id,
        "camera": e.camera.as_str(),
        "kind": e.kind.as_str(),
        "start_ms": e.start_ms,
        "end_ms": e.end_ms,
        "score": round3(e.score),
        "zones": e.zones,
        "objects": objects,
        "ongoing": e.end_ms.is_none(),
    });
    // The sentence of the vision model, once it is there.
    if let Some(d) = &e.description {
        v["description"] = d.as_str().into();
    }
    v.to_string()
}

/// JSON of a ready event clip (`<p>/<camera>/clip`).
fn clip_json(e: &DetectionEvent, url: &str, bytes: u64) -> String {
    let mut objects: Vec<&str> = e
        .objects
        .iter()
        .filter(|o| o.counts())
        .map(|o| o.label.as_str())
        .collect();
    objects.sort_unstable();
    objects.dedup();
    serde_json::json!({
        "id": e.id,
        "camera": e.camera.as_str(),
        "start_ms": e.start_ms,
        "end_ms": e.end_ms,
        "objects": objects,
        "clip_url": url,
        "bytes": bytes,
    })
    .to_string()
}

/// The message of a time-lapse video ready.
fn timelapse_json(t: &rustnvr_core::TimelapseReady) -> String {
    serde_json::json!({
        "camera": t.camera.as_str(),
        "rule": t.rule,
        "rule_name": t.rule_name,
        "video": t.video,
        "path": t.path,
        "url": t.url,
        "bytes": t.bytes,
    })
    .to_string()
}

/// Object sensors of a camera: topic level and the labels that turn it on
/// (same groups as the interface, `web/src/lib/objects.ts`, with the labels
/// of what cameras detect themselves: `vehicle`, `animal`).
const OBJECT_SENSORS: &[(&str, &[&str])] = &[
    ("person", &["person"]),
    (
        "vehicle",
        &[
            "vehicle",
            "car",
            "truck",
            "bus",
            "motorcycle",
            "bicycle",
            "boat",
            "train",
            "airplane",
        ],
    ),
    (
        "animal",
        &[
            "animal", "dog", "cat", "bird", "horse", "sheep", "cow", "bear", "elephant", "zebra",
            "giraffe",
        ],
    ),
];

/// Next state of an object sensor: the payloads to publish and whether it
/// stays ON. `ongoing`: the event goes on; `seen`: the object is on its
/// last picture analysed; `on`: the sensor is ON.
fn object_sensor_step(ongoing: bool, seen: bool, on: bool) -> (&'static [&'static str], bool) {
    match (ongoing, seen, on) {
        (true, true, false) => (&["ON"], true),
        (false, _, true) => (&["OFF"], false),
        // Recognized after the end of its event: a short ON then OFF.
        (false, true, false) => (&["ON", "OFF"], false),
        (_, _, on) => (&[], on),
    }
}

struct Client {
    client: AsyncClient,
    topics: Topics,
    settings: MqttSettings,
    view: Arc<dyn NvrView>,
    status: watch::Sender<MqttStatus>,
    /// Cameras whose discovery and state are published.
    announced: HashSet<CameraId>,
    /// Object sensors that are ON: camera and topic level of the sensor
    /// (`person`, `vehicle`, `animal`).
    objects_on: HashSet<(CameraId, &'static str)>,
    /// Event clips being made, per camera (absent: none).
    clips_making: HashMap<CameraId, usize>,
    /// Persons on the last picture analysed of the ongoing event, per camera
    /// (absent: 0), as published on `person_count`.
    person_counts: HashMap<CameraId, usize>,
    /// Topic levels of the presence lines announced, per camera.
    presence_labels: HashMap<CameraId, Vec<String>>,
    /// Counts of recognized objects announced, per camera.
    counters: HashMap<CameraId, Vec<Counter>>,
    /// Counts that are not 0: camera and topic level.
    counts: HashMap<(CameraId, String), usize>,
    /// Cameras whose counts keep their last value when the motion ends.
    keep_counts: HashSet<CameraId>,
    /// Cameras whose PTZ preset selector is announced.
    ptz_announced: HashSet<CameraId>,
    /// Cameras whose PTZ move buttons are announced.
    ptz_moves_announced: HashSet<CameraId>,
    /// Cameras whose message selector is announced: their sounds, and the
    /// name of the one chosen.
    sounds: HashMap<CameraId, (Vec<SoundView>, String)>,
    /// Enrolled people whose face binary sensor is announced (by id).
    announced_people: HashSet<i64>,
    /// Messages dropped because the queue was full (logged once per burst).
    dropped: u64,
}

impl Client {
    /// Queues a message; never waits (the queue is drained by the network task).
    fn publish(&mut self, topic: String, retain: bool, payload: impl Into<Vec<u8>>) {
        if self
            .client
            .try_publish(topic, QoS::AtLeastOnce, retain, payload)
            .is_err()
        {
            if self.dropped == 0 {
                tracing::warn!("MQTT queue full: messages dropped until the broker catches up");
            }
            self.dropped += 1;
        } else {
            self.dropped = 0;
        }
    }

    fn publish_camera(&mut self, c: &CameraView) {
        if let Some(prefix) = self.settings.discovery_prefix.clone() {
            for (topic, payload) in discovery::camera_configs(
                &prefix,
                &self.settings.client_id,
                &self.topics,
                c,
                self.settings.clips,
                &self.settings.names,
            ) {
                self.publish(topic, true, payload);
            }
        }
        let mode = record_mode_name(&self.settings.names, c);
        let t = &self.topics;
        let msgs = [
            (
                t.camera(&c.id, "status"),
                if c.online { "online" } else { "offline" },
            ),
            (t.camera(&c.id, "motion"), on_off(c.motion_active)),
            (
                t.camera(&c.id, "motion_detection"),
                on_off(c.motion_enabled),
            ),
            (t.camera(&c.id, "recording"), on_off(c.recording)),
            (t.camera(&c.id, "record_mode"), mode.as_str()),
            (t.camera(&c.id, "audio"), on_off(c.audio_enabled)),
            (t.camera(&c.id, "active"), on_off(c.active)),
            (t.camera(&c.id, "notifications"), on_off(c.notifications)),
        ];
        for (topic, payload) in msgs {
            self.publish(topic, true, payload);
        }
        if let Some(night) = c.night {
            let topic = self.topics.camera(&c.id, "night");
            self.publish(topic, true, on_off(night));
        }
        if c.person_detection {
            for (what, _) in OBJECT_SENSORS {
                let on = self.objects_on.contains(&(c.id.clone(), *what));
                let topic = self.topics.camera(&c.id, what);
                self.publish(topic, true, on_off(on));
            }
            let count = self.person_counts.get(&c.id).copied().unwrap_or(0);
            let topic = self.topics.camera(&c.id, "person_count");
            self.publish(topic, true, count.to_string());
        }
        if self.settings.clips {
            let making = self.clips_making.contains_key(&c.id);
            let topic = self.topics.camera(&c.id, "clip_pending");
            self.publish(topic, true, on_off(making));
        }
        self.publish_presence(c);
        self.publish_counters(c);
        self.publish_ptz(c);
        self.publish_sounds(c);
    }

    /// Announces the message selector of `c` and its play button (its
    /// sounds as options), or removes them when it has no loudspeaker.
    fn publish_sounds(&mut self, c: &CameraView) {
        if c.sounds.is_empty() {
            if self.sounds.remove(&c.id).is_some() {
                self.forget_sounds(&c.id);
            }
            return;
        }
        let options: Vec<String> = c
            .sounds
            .iter()
            .map(|s| sound_name(&self.settings.names, s))
            .collect();
        // The choice stays while its sound does.
        let chosen = self
            .sounds
            .get(&c.id)
            .map(|(_, chosen)| chosen.clone())
            .filter(|chosen| options.contains(chosen))
            .or_else(|| options.first().cloned())
            .unwrap_or_default();
        if let Some(prefix) = self.settings.discovery_prefix.clone() {
            for (topic, payload) in discovery::sound_configs(
                &prefix,
                &self.settings.client_id,
                &self.topics,
                c,
                &options,
                &self.settings.names,
            ) {
                self.publish(topic, true, payload);
            }
        }
        let topic = self.topics.camera(&c.id, "sound");
        self.publish(topic, true, chosen.clone());
        self.sounds.insert(c.id.clone(), (c.sounds.clone(), chosen));
    }

    /// `sound/set`: chooses the message the play button sends.
    fn choose_sound(&mut self, camera: &CameraId, payload: &str) {
        let Some((sounds, _)) = self.sounds.get(camera) else {
            tracing::warn!(%camera, "MQTT: ignored message choice (no loudspeaker)");
            return;
        };
        let Some(sound) = find_sound(&self.settings.names, sounds, payload) else {
            tracing::warn!(%camera, "MQTT: ignored message choice (unknown sound)");
            return;
        };
        let name = sound_name(&self.settings.names, sound);
        if let Some(entry) = self.sounds.get_mut(camera) {
            entry.1 = name.clone();
        }
        let topic = self.topics.camera(camera, "sound");
        self.publish(topic, true, name);
    }

    /// `sound/play`: plays the chosen message (`PRESS` or nothing), or the
    /// sound named in the payload.
    fn play_sound(&self, camera: &CameraId, payload: &str) {
        let Some((sounds, chosen)) = self.sounds.get(camera) else {
            tracing::warn!(%camera, "MQTT: ignored message (no loudspeaker)");
            return;
        };
        let payload = payload.trim();
        let wanted = if payload.is_empty() || payload.eq_ignore_ascii_case("PRESS") {
            chosen.as_str()
        } else {
            payload
        };
        let Some(sound) = find_sound(&self.settings.names, sounds, wanted) else {
            tracing::warn!(%camera, "MQTT: ignored message (unknown sound)");
            return;
        };
        let (camera, id) = (camera.clone(), sound.id.clone());
        let view = self.view.clone();
        tokio::spawn(async move {
            if let Err(e) = view.play_sound(camera.clone(), id.clone()).await {
                tracing::warn!(%camera, sound = %id, error = %e, "MQTT: message failed");
            }
        });
    }

    /// `sound/say`: says the text of the payload through the loudspeaker.
    fn say(&self, camera: &CameraId, payload: &str) {
        if !self.sounds.contains_key(camera) {
            tracing::warn!(%camera, "MQTT: ignored text to say (no loudspeaker)");
            return;
        }
        let text = payload.trim();
        if text.is_empty() {
            return;
        }
        let text: String = text.chars().take(MAX_SAY_CHARS).collect();
        let camera = camera.clone();
        let view = self.view.clone();
        tokio::spawn(async move {
            if let Err(e) = view.say(camera.clone(), text).await {
                tracing::warn!(%camera, error = %e, "MQTT: text to say failed");
            }
        });
    }

    /// Removes the message selector, the play button and the text of `id`.
    fn forget_sounds(&mut self, id: &CameraId) {
        if let Some(prefix) = self.settings.discovery_prefix.clone() {
            for topic in discovery::sound_config_topics(&prefix, &self.settings.client_id, id) {
                self.publish(topic, true, Vec::new());
            }
        }
        let topic = self.topics.camera(id, "sound");
        self.publish(topic, true, Vec::new());
    }

    /// Announces the PTZ preset selector of `c` (its presets as options) and
    /// its move buttons, or removes them when the camera has none.
    fn publish_ptz(&mut self, c: &CameraView) {
        let Some(prefix) = self.settings.discovery_prefix.clone() else {
            return;
        };
        if c.ptz {
            for (topic, payload) in discovery::ptz_move_configs(
                &prefix,
                &self.settings.client_id,
                &self.topics,
                c,
                &self.settings.names,
            ) {
                self.publish(topic, true, payload);
            }
            self.ptz_moves_announced.insert(c.id.clone());
        } else if self.ptz_moves_announced.remove(&c.id) {
            for topic in discovery::ptz_move_config_topics(&prefix, &self.settings.client_id, &c.id)
            {
                self.publish(topic, true, Vec::new());
            }
        }
        if c.ptz_presets.is_empty() {
            if self.ptz_announced.remove(&c.id) {
                let topic = discovery::ptz_config_topic(&prefix, &self.settings.client_id, &c.id);
                self.publish(topic, true, Vec::new());
            }
            return;
        }
        let (topic, payload) = discovery::ptz_config(
            &prefix,
            &self.settings.client_id,
            &self.topics,
            c,
            &self.settings.names,
        );
        self.publish(topic, true, payload);
        self.ptz_announced.insert(c.id.clone());
    }

    /// Announces one Home Assistant binary sensor per enrolled person (plus the
    /// "unknown face" one), and removes the sensors of people no longer
    /// enrolled. Called at connect and whenever the enrolment changes.
    async fn publish_people(&mut self) {
        let people = self.view.people().await;
        let wanted: HashSet<i64> = people.iter().map(|(id, _)| *id).collect();
        let prefix = self.settings.discovery_prefix.clone();
        // Remove the sensors of people gone since last time.
        let gone: Vec<i64> = self
            .announced_people
            .iter()
            .filter(|id| !wanted.contains(id))
            .copied()
            .collect();
        for id in gone {
            if let Some(prefix) = &prefix {
                let topic = discovery::face_config_topic(prefix, &self.settings.client_id, id);
                self.publish(topic, true, Vec::new());
            }
            // Clear the retained state and attributes too.
            self.publish(
                self.topics.system(&format!("face/person/{id}")),
                true,
                Vec::new(),
            );
            self.publish(
                self.topics.system(&format!("face/person/{id}/last")),
                true,
                Vec::new(),
            );
            self.announced_people.remove(&id);
        }
        // Announce the current people (and the unknown sensor). Only when
        // discovery is on; the state topics are published on recognition.
        if let Some(prefix) = &prefix {
            for (topic, payload) in discovery::face_configs(
                prefix,
                &self.settings.client_id,
                &self.topics,
                &self.settings.names,
                &people,
            ) {
                self.publish(topic, true, payload);
            }
        }
        self.announced_people = wanted;
    }

    /// Announces the presence lines of `c` with their counts, and removes
    /// those that no longer count.
    fn publish_presence(&mut self, c: &CameraView) {
        let labels: Vec<String> = c.presence.iter().map(|(l, _)| topic_label(l)).collect();
        let before = self.presence_labels.remove(&c.id).unwrap_or_default();
        let prefix = self.settings.discovery_prefix.clone();
        for label in before.iter().filter(|l| !labels.contains(l)) {
            if let Some(prefix) = &prefix {
                for topic in discovery::presence_config_topics(
                    prefix,
                    &self.settings.client_id,
                    &c.id,
                    label,
                ) {
                    self.publish(topic, true, Vec::new());
                }
            }
            let topic = self.topics.camera(&c.id, &format!("line/{label}/present"));
            self.publish(topic, true, Vec::new());
        }
        for (line, present) in &c.presence {
            if let Some(prefix) = &prefix {
                for (topic, payload) in discovery::presence_configs(
                    prefix,
                    &self.settings.client_id,
                    &self.topics,
                    c,
                    line,
                    &self.settings.names,
                ) {
                    self.publish(topic, true, payload);
                }
            }
            let topic = self
                .topics
                .camera(&c.id, &format!("line/{}/present", topic_label(line)));
            self.publish(topic, true, present.to_string());
        }
        if !labels.is_empty() {
            self.presence_labels.insert(c.id.clone(), labels);
        }
    }

    /// Announces the counts of recognized objects of `c` with their values,
    /// and removes those it no longer has. Persons of the whole picture are
    /// `person_count`.
    fn publish_counters(&mut self, c: &CameraView) {
        if c.keep_counts {
            self.keep_counts.insert(c.id.clone());
        } else {
            self.keep_counts.remove(&c.id);
        }
        let wanted: Vec<Counter> = c
            .counters
            .iter()
            .filter(|(zone, label)| zone.is_some() || label != "person")
            .map(|(zone, label)| Counter::new(zone.as_deref(), label))
            .collect();
        let before = self.counters.remove(&c.id).unwrap_or_default();
        let prefix = self.settings.discovery_prefix.clone();
        for gone in before
            .iter()
            .filter(|b| !wanted.iter().any(|w| w.level == b.level))
        {
            if let Some(prefix) = &prefix {
                let topic = discovery::counter_config_topic(
                    prefix,
                    &self.settings.client_id,
                    &c.id,
                    &gone.level,
                );
                self.publish(topic, true, Vec::new());
            }
            self.counts.remove(&(c.id.clone(), gone.level.clone()));
            let topic = self.topics.camera(&c.id, &gone.level);
            self.publish(topic, true, Vec::new());
        }
        for counter in &wanted {
            if let Some(prefix) = &prefix {
                let (topic, payload) = discovery::counter_config(
                    prefix,
                    &self.settings.client_id,
                    &self.topics,
                    c,
                    counter,
                    &self.settings.names,
                );
                self.publish(topic, true, payload);
            }
            let key = (c.id.clone(), counter.level.clone());
            let n = self.counts.get(&key).copied().unwrap_or(0);
            let topic = self.topics.camera(&c.id, &counter.level);
            self.publish(topic, true, n.to_string());
        }
        if !wanted.is_empty() {
            self.counters.insert(c.id.clone(), wanted);
        }
    }

    /// The counts of the camera of `e`, by object and by zone, on the last
    /// picture analysed (objects of the AI, not those the camera reports);
    /// 0 once the event ended. A camera keeping its counts keeps them at
    /// the end, and while an event has no object yet.
    fn update_counts(&mut self, e: &DetectionEvent) {
        let Some(counters) = self.counters.get(&e.camera).cloned() else {
            return;
        };
        let keep = self.keep_counts.contains(&e.camera);
        let Some(values) = counts_of(&counters, e, keep) else {
            return;
        };
        for (counter, n) in counters.into_iter().zip(values) {
            let key = (e.camera.clone(), counter.level.clone());
            if self.counts.get(&key).copied().unwrap_or(0) != n {
                if n == 0 {
                    self.counts.remove(&key);
                } else {
                    self.counts.insert(key, n);
                }
                let topic = self.topics.camera(&e.camera, &counter.level);
                self.publish(topic, true, n.to_string());
            }
        }
    }

    /// Removes a deleted camera: empty retained messages clear the broker.
    fn forget_camera(&mut self, id: &CameraId) {
        if self.sounds.remove(id).is_some() {
            self.forget_sounds(id);
        }
        if self.ptz_announced.remove(id)
            && let Some(prefix) = self.settings.discovery_prefix.clone()
        {
            let topic = discovery::ptz_config_topic(&prefix, &self.settings.client_id, id);
            self.publish(topic, true, Vec::new());
        }
        if self.ptz_moves_announced.remove(id)
            && let Some(prefix) = self.settings.discovery_prefix.clone()
        {
            for topic in discovery::ptz_move_config_topics(&prefix, &self.settings.client_id, id) {
                self.publish(topic, true, Vec::new());
            }
        }
        self.keep_counts.remove(id);
        self.counts.retain(|(camera, _), _| camera != id);
        for counter in self.counters.remove(id).unwrap_or_default() {
            if let Some(prefix) = self.settings.discovery_prefix.clone() {
                let topic = discovery::counter_config_topic(
                    &prefix,
                    &self.settings.client_id,
                    id,
                    &counter.level,
                );
                self.publish(topic, true, Vec::new());
            }
            let topic = self.topics.camera(id, &counter.level);
            self.publish(topic, true, Vec::new());
        }
        for label in self.presence_labels.remove(id).unwrap_or_default() {
            if let Some(prefix) = self.settings.discovery_prefix.clone() {
                for topic in
                    discovery::presence_config_topics(&prefix, &self.settings.client_id, id, &label)
                {
                    self.publish(topic, true, Vec::new());
                }
            }
            let topic = self.topics.camera(id, &format!("line/{label}/present"));
            self.publish(topic, true, Vec::new());
        }
        if let Some(prefix) = self.settings.discovery_prefix.clone() {
            for topic in discovery::camera_config_topics(&prefix, &self.settings.client_id, id) {
                self.publish(topic, true, Vec::new());
            }
        }
        for what in [
            "status",
            "motion",
            "motion_detection",
            "recording",
            "record_mode",
            "snapshot",
            "capture",
            "audio",
            "active",
            "notifications",
            "night",
            "person",
            "person_count",
            "vehicle",
            "animal",
            "clip",
            "clip_pending",
            "timelapse",
        ] {
            let topic = self.topics.camera(id, what);
            self.publish(topic, true, Vec::new());
        }
    }

    /// Publishes cameras added since the last call and removes deleted ones.
    /// Object sensors (« person », « vehicle », « animal »): ON while an
    /// event with such a recognized object is ongoing; an object recognized
    /// after the end of its event gives a short ON then OFF (enough to
    /// trigger automations).
    fn update_objects(&mut self, e: &DetectionEvent) {
        // How many: on the last picture analysed, 0 once the event ended.
        // (A person the camera detected itself is one of those the AI
        // counts, or the only one known.)
        let count = if e.end_ms.is_none() {
            let counted = e
                .objects
                .iter()
                .filter(|o| o.label == "person" && !o.by_camera)
                .count();
            let by_camera = e.objects.iter().any(|o| o.label == "person" && o.by_camera);
            if counted == 0 && by_camera {
                1
            } else {
                counted
            }
        } else {
            0
        };
        // A camera keeping its counts keeps this one too.
        let kept =
            self.keep_counts.contains(&e.camera) && (e.end_ms.is_some() || e.objects.is_empty());
        if !kept && self.person_counts.get(&e.camera).copied().unwrap_or(0) != count {
            if count == 0 {
                self.person_counts.remove(&e.camera);
            } else {
                self.person_counts.insert(e.camera.clone(), count);
            }
            let topic = self.topics.camera(&e.camera, "person_count");
            self.publish(topic, true, count.to_string());
        }
        for (what, labels) in OBJECT_SENSORS {
            // Not for a parked vehicle: nothing arrived.
            let seen = e
                .objects
                .iter()
                .any(|o| o.counts() && labels.contains(&o.label.as_str()));
            let key = (e.camera.clone(), *what);
            let on = self.objects_on.contains(&key);
            let (payloads, now_on) = object_sensor_step(e.end_ms.is_none(), seen, on);
            if now_on {
                self.objects_on.insert(key);
            } else {
                self.objects_on.remove(&key);
            }
            for payload in payloads {
                let topic = self.topics.camera(&e.camera, what);
                self.publish(topic, true, *payload);
            }
        }
    }

    /// « Clip en cours » ON while a clip of the camera is being made; the
    /// ready clip on `clip` (retained: the last one).
    fn update_clip(&mut self, event: &DetectionEvent, state: &EventClipState) {
        let before = self.clips_making.get(&event.camera).copied().unwrap_or(0);
        let after = match state {
            EventClipState::Making => before + 1,
            EventClipState::Ready { .. } | EventClipState::Failed => before.saturating_sub(1),
        };
        if after == 0 {
            self.clips_making.remove(&event.camera);
        } else {
            self.clips_making.insert(event.camera.clone(), after);
        }
        if let EventClipState::Ready { url, bytes } = state {
            let topic = self.topics.camera(&event.camera, "clip");
            self.publish(topic, true, clip_json(event, url, *bytes));
        }
        if (before == 0) != (after == 0) {
            let topic = self.topics.camera(&event.camera, "clip_pending");
            self.publish(topic, true, on_off(after > 0));
        }
    }

    async fn sync_cameras(&mut self, full: bool) {
        let cameras = self.view.cameras().await;
        let current: HashSet<CameraId> = cameras.iter().map(|c| c.id.clone()).collect();
        let gone: Vec<CameraId> = self.announced.difference(&current).cloned().collect();
        for id in gone {
            self.forget_camera(&id);
        }
        for c in &cameras {
            if full || !self.announced.contains(&c.id) {
                self.publish_camera(c);
            } else {
                // Names or recording may have changed.
                if let Some(prefix) = self.settings.discovery_prefix.clone() {
                    for (topic, payload) in discovery::camera_configs(
                        &prefix,
                        &self.settings.client_id,
                        &self.topics,
                        c,
                        self.settings.clips,
                        &self.settings.names,
                    ) {
                        self.publish(topic, true, payload);
                    }
                }
                let topic = self.topics.camera(&c.id, "recording");
                self.publish(topic, true, on_off(c.recording));
                let topic = self.topics.camera(&c.id, "record_mode");
                self.publish(topic, true, record_mode_name(&self.settings.names, c));
                let topic = self.topics.camera(&c.id, "audio");
                self.publish(topic, true, on_off(c.audio_enabled));
                let topic = self.topics.camera(&c.id, "active");
                self.publish(topic, true, on_off(c.active));
                let topic = self.topics.camera(&c.id, "notifications");
                self.publish(topic, true, on_off(c.notifications));
                if let Some(night) = c.night {
                    let topic = self.topics.camera(&c.id, "night");
                    self.publish(topic, true, on_off(night));
                }
                self.publish_presence(c);
                self.publish_counters(c);
                self.publish_ptz(c);
                self.publish_sounds(c);
            }
        }
        self.announced = current;
    }

    async fn publish_system(&mut self) {
        let s = self.view.system().await;
        let topic = self.topics.system("cameras_online");
        self.publish(topic, true, s.cameras_online.to_string());
        if let Some(p) = s.disk_used_percent {
            let topic = self.topics.system("disk_used_percent");
            self.publish(topic, true, format!("{p:.1}"));
        }
        let topic = self.topics.system("disk_low");
        self.publish(topic, true, on_off(s.low_space));
        let topic = self.topics.system("storage_problem");
        self.publish(topic, true, on_off(s.storage_problem));
        let topic = self.topics.system("backup_problem");
        self.publish(topic, true, on_off(s.backup_problem));
        if let Some(at) = s
            .last_backup_ms
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        {
            let topic = self.topics.system("last_backup");
            self.publish(
                topic,
                true,
                at.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
            );
        }
        let topic = self.topics.system("detection");
        self.publish(topic, true, on_off(!s.detection_paused));
    }

    async fn on_connected(&mut self) {
        tracing::info!(broker = %format!("{}:{}", self.settings.host, self.settings.port), "MQTT connected");
        self.status.send_replace(MqttStatus {
            connected: true,
            error: None,
        });
        let topic = self.topics.availability();
        self.publish(topic, true, "online");
        if let Some(prefix) = self.settings.discovery_prefix.clone() {
            for (topic, payload) in discovery::nvr_configs(
                &prefix,
                &self.settings.client_id,
                &self.topics,
                &self.settings.names,
            ) {
                self.publish(topic, true, payload);
            }
        }
        self.sync_cameras(true).await;
        self.publish_system().await;
        // The sensors of the people enrolled are published again (a fresh
        // broker may have lost them), and those of anyone removed while
        // RustNVR or MQTT was off are cleared.
        self.announced_people.extend(self.view.known_people().await);
        self.publish_people().await;
        for command in [
            "motion_detection/set",
            "audio/set",
            "active/set",
            "notifications/set",
            "line/+/presence/reset",
            "ptz/preset/set",
            "ptz/move",
            "sound/set",
            "sound/play",
            "sound/say",
            "record_mode/set",
            "event/create",
            "capture/take",
            "reboot",
        ] {
            let topic = format!("{}/+/{command}", self.topics.prefix);
            if self.client.try_subscribe(topic, QoS::AtLeastOnce).is_err() {
                tracing::warn!("MQTT: cannot subscribe to commands");
            }
        }
        for command in ["detection/set", "backup/run"] {
            let topic = self.topics.system(command);
            if self.client.try_subscribe(topic, QoS::AtLeastOnce).is_err() {
                tracing::warn!("MQTT: cannot subscribe to commands");
            }
        }
    }

    fn on_command(&mut self, topic: &str, payload: &[u8]) {
        if topic == self.topics.system("backup/run") {
            let view = self.view.clone();
            tokio::spawn(async move {
                if let Err(e) = view.run_backups().await {
                    tracing::warn!(error = %e, "MQTT: backup command failed");
                }
            });
            return;
        }
        if topic == self.topics.system("detection/set") {
            let Some(on) = parse_on_off(payload) else {
                tracing::warn!("MQTT: ignored detection command (expected ON or OFF)");
                return;
            };
            let view = self.view.clone();
            tokio::spawn(async move {
                if let Err(e) = view.set_detection_paused(!on).await {
                    tracing::warn!(error = %e, "MQTT: detection command failed");
                }
            });
            return;
        }
        if let Some(camera) = self.topics.camera_command(topic, "record_mode/set") {
            let Some(mode) = parse_record_mode(&self.settings.names, payload) else {
                tracing::warn!(%camera, options = ?self.settings.names.record_options(), "MQTT: ignored recording mode");
                return;
            };
            let view = self.view.clone();
            tokio::spawn(async move {
                if let Err(e) = view.set_record_mode(camera.clone(), mode).await {
                    tracing::warn!(%camera, error = %e, "MQTT: recording mode command failed");
                }
            });
            return;
        }
        if let Some(camera) = self.topics.camera_command(topic, "event/create") {
            let command = event_command(payload);
            let view = self.view.clone();
            tokio::spawn(async move {
                let done = match command {
                    ManualCommand::Start(seconds) => {
                        view.manual_event(camera.clone(), seconds).await.map(|_| ())
                    }
                    ManualCommand::End => view.end_manual_events(camera.clone()).await.map(|_| ()),
                };
                if let Err(e) = done {
                    tracing::warn!(%camera, error = %e, "MQTT: manual event failed");
                }
            });
            return;
        }
        if let Some(camera) = self.topics.camera_command(topic, "reboot") {
            let view = self.view.clone();
            tokio::spawn(async move {
                if let Err(e) = view.reboot_camera(camera.clone()).await {
                    tracing::warn!(%camera, error = %e, "MQTT: camera restart failed");
                }
            });
            return;
        }
        if let Some(camera) = self.topics.camera_command(topic, "capture/take") {
            let view = self.view.clone();
            let client = self.client.clone();
            let topic = self.topics.camera(&camera, "capture");
            tokio::spawn(async move {
                match view.capture(camera.clone()).await {
                    Ok(jpeg) => {
                        if client
                            .publish(topic, QoS::AtLeastOnce, true, jpeg)
                            .await
                            .is_err()
                        {
                            tracing::warn!(%camera, "MQTT: capture not sent (client stopped)");
                        }
                    }
                    Err(e) => tracing::warn!(%camera, error = %e, "MQTT: capture failed"),
                }
            });
            return;
        }
        if let Some(camera) = self.topics.camera_command(topic, "ptz/move") {
            let Some(step) = PtzStep::parse(payload) else {
                tracing::warn!(%camera, "MQTT: ignored PTZ move (expected left, right, up, down, zoom_in or zoom_out)");
                return;
            };
            let view = self.view.clone();
            tokio::spawn(async move {
                if let Err(e) = view.ptz_step(camera.clone(), step).await {
                    tracing::warn!(%camera, ?step, error = %e, "MQTT: PTZ move failed");
                }
            });
            return;
        }
        if let Some(camera) = self.topics.camera_command(topic, "sound/set") {
            self.choose_sound(&camera, &String::from_utf8_lossy(payload));
            return;
        }
        if let Some(camera) = self.topics.camera_command(topic, "sound/play") {
            self.play_sound(&camera, &String::from_utf8_lossy(payload));
            return;
        }
        if let Some(camera) = self.topics.camera_command(topic, "sound/say") {
            self.say(&camera, &String::from_utf8_lossy(payload));
            return;
        }
        if let Some(camera) = self.topics.ptz_preset(topic) {
            let name = String::from_utf8_lossy(payload).trim().to_owned();
            let view = self.view.clone();
            tokio::spawn(async move {
                if let Err(e) = view.ptz_goto(camera.clone(), name.clone()).await {
                    tracing::warn!(%camera, preset = %name, error = %e, "MQTT: PTZ preset failed");
                }
            });
            return;
        }
        if let Some((camera, label)) = self.topics.presence_reset(topic) {
            let view = self.view.clone();
            tokio::spawn(async move {
                if let Err(e) = view.reset_presence(camera.clone(), label.clone()).await {
                    tracing::warn!(%camera, line = %label, error = %e, "MQTT: presence reset failed");
                }
            });
            return;
        }
        let Some((camera, switch)) = self.topics.command(topic) else {
            return;
        };
        let Some(enabled) = parse_on_off(payload) else {
            tracing::warn!(%camera, "MQTT: ignored command (expected ON or OFF)");
            return;
        };
        let view = self.view.clone();
        // Applying it may take a moment: never block the network task.
        tokio::spawn(async move {
            let result = match switch {
                Switch::Motion => view.set_motion_enabled(camera.clone(), enabled).await,
                Switch::Audio => view.set_audio_enabled(camera.clone(), enabled).await,
                Switch::Active => view.set_camera_active(camera.clone(), enabled).await,
                Switch::Notifications => view.set_notifications(camera.clone(), enabled).await,
            };
            if let Err(e) = result {
                tracing::warn!(%camera, ?switch, error = %e, "MQTT: command failed");
            }
        });
    }

    async fn on_event(&mut self, event: NvrEvent) {
        match event {
            NvrEvent::StreamState {
                camera,
                role: StreamRole::Main,
                state,
            } => {
                let topic = self.topics.camera(&camera, "status");
                let online = if state.is_streaming() {
                    "online"
                } else {
                    "offline"
                };
                self.publish(topic, true, online);
            }
            NvrEvent::Detection(e) => {
                // A manual event is no motion; what the camera detects
                // itself is.
                if matches!(e.kind, EventKind::Motion | EventKind::Camera) {
                    let topic = self.topics.camera(&e.camera, "motion");
                    self.publish(topic, true, on_off(e.end_ms.is_none()));
                }
                self.update_objects(&e);
                self.update_counts(&e);
                let topic = self.topics.camera(&e.camera, "event");
                self.publish(topic, false, event_json(&e));
            }
            NvrEvent::Snapshot { camera, jpeg } => {
                let topic = self.topics.camera(&camera, "snapshot");
                self.publish(topic, true, jpeg.to_vec());
            }
            NvrEvent::Crossing {
                camera,
                line,
                forward,
                at_ms,
                today,
                object,
                ..
            } => {
                let level = topic_label(&line);
                let topic = self.topics.camera(&camera, "crossing");
                let body = serde_json::json!({
                    "line": line,
                    "direction": if forward { "forward" } else { "backward" },
                    "at_ms": at_ms,
                    "today": today,
                    "object": object,
                });
                self.publish(topic, false, body.to_string());
                let topic = self.topics.camera(&camera, &format!("line/{level}/today"));
                self.publish(topic, true, today.to_string());
            }
            NvrEvent::ObjectSnapshot {
                camera,
                label,
                jpeg,
            } => {
                let topic = self
                    .topics
                    .camera(&camera, &format!("{}/snapshot", topic_label(&label)));
                self.publish(topic, true, jpeg.to_vec());
            }
            NvrEvent::MotionSettingsChanged { camera, enabled } => {
                let topic = self.topics.camera(&camera, "motion_detection");
                self.publish(topic, true, on_off(enabled));
                // Lines counting the presence may have changed.
                self.sync_cameras(false).await;
            }
            NvrEvent::CamerasChanged => {
                self.sync_cameras(false).await;
                // Detection may have been paused or resumed.
                self.publish_system().await;
            }
            NvrEvent::Presence {
                camera,
                line,
                present,
            } => {
                let topic = self
                    .topics
                    .camera(&camera, &format!("line/{}/present", topic_label(&line)));
                self.publish(topic, true, present.to_string());
            }
            NvrEvent::StorageState { .. } | NvrEvent::BackupState { .. } => {
                self.publish_system().await;
            }
            NvrEvent::EventClip { event, state } => self.update_clip(&event, &state),
            // A time-lapse video ready: `<p>/<camera>/timelapse` (retained:
            // the last one).
            NvrEvent::Timelapse(t) => {
                let topic = self.topics.camera(&t.camera, "timelapse");
                self.publish(topic, true, timelapse_json(&t));
            }
            // A journey between cameras, once ended: `<p>/journey`.
            NvrEvent::Journey(j) if j.ended => {
                let topic = self.topics.system("journey");
                self.publish(topic, false, journey_json(&j).to_string());
            }
            // A face recognized at the end of an event: set the matching
            // binary sensor ON (Home Assistant turns it off after `off_delay`)
            // and publish the details as JSON attributes.
            NvrEvent::Face {
                camera,
                event_id,
                person,
                name,
                score,
                at_ms,
            } => {
                match person {
                    Some(id) => {
                        let last = serde_json::json!({
                            "name": name,
                            "camera": camera,
                            "event_id": event_id,
                            "score": score,
                            "at_ms": at_ms,
                        });
                        self.publish(
                            self.topics.system(&format!("face/person/{id}/last")),
                            true,
                            last.to_string(),
                        );
                        self.publish(
                            self.topics.system(&format!("face/person/{id}")),
                            true,
                            "ON",
                        );
                    }
                    None => {
                        let last = serde_json::json!({
                            "camera": camera,
                            "event_id": event_id,
                            "score": score,
                            "at_ms": at_ms,
                        });
                        self.publish(self.topics.system("face/unknown/last"), true, last.to_string());
                        self.publish(self.topics.system("face/unknown"), true, "ON");
                    }
                }
            }
            NvrEvent::FacesChanged => self.publish_people().await,
            NvrEvent::StreamState { .. }
            | NvrEvent::SegmentFinished(_)
            | NvrEvent::SegmentsDeleted { .. }
            | NvrEvent::RecorderError { .. }
            | NvrEvent::PictureState { .. }
            | NvrEvent::Journey(_)
            // The description comes with the event itself (`event`).
            | NvrEvent::Described { .. } => {}
        }
    }

    async fn run(
        mut self,
        mut eventloop: EventLoop,
        mut events: tokio::sync::broadcast::Receiver<NvrEvent>,
        cancel: CancellationToken,
    ) {
        let mut retry = FIRST_RETRY;
        let mut ticker = tokio::time::interval(SYSTEM_PERIOD);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                polled = eventloop.poll() => match polled {
                    Ok(Event::Incoming(Packet::ConnAck(_))) => {
                        retry = FIRST_RETRY;
                        self.on_connected().await;
                    }
                    Ok(Event::Incoming(Packet::Publish(p))) => self.on_command(&p.topic, &p.payload),
                    Ok(_) => {}
                    Err(e) => {
                        let message = e.to_string();
                        if self.status.borrow().error.as_deref() != Some(message.as_str()) {
                            tracing::warn!(broker = %format!("{}:{}", self.settings.host, self.settings.port), error = %message, retry_in_s = retry.as_secs(), "MQTT connection failed");
                        }
                        self.status.send_replace(MqttStatus { connected: false, error: Some(message) });
                        tokio::select! {
                            _ = cancel.cancelled() => break,
                            _ = tokio::time::sleep(retry) => {}
                        }
                        retry = (retry * 2).min(MAX_RETRY);
                    }
                },
                event = events.recv() => match event {
                    Ok(e) => {
                        if self.status.borrow().connected {
                            self.on_event(e).await;
                        }
                    }
                    // Missed events: publish the whole state again.
                    Err(RecvError::Lagged(_)) => {
                        if self.status.borrow().connected {
                            self.sync_cameras(true).await;
                        }
                    }
                    Err(RecvError::Closed) => break,
                },
                _ = ticker.tick() => {
                    if self.status.borrow().connected {
                        self.publish_system().await;
                    }
                }
            }
        }
        // Clean shutdown: say goodbye (the last will covers crashes).
        if self.status.borrow().connected {
            let topic = self.topics.availability();
            self.publish(topic, true, "offline");
            let _ = self.client.try_disconnect();
            let _ = tokio::time::timeout(Duration::from_secs(2), async {
                while eventloop.poll().await.is_ok() {}
            })
            .await;
        }
        self.status.send_replace(MqttStatus::default());
    }
}

/// JSON of an ended journey between cameras (`<p>/journey`).
fn journey_json(j: &rustnvr_core::journey::JourneyUpdate) -> serde_json::Value {
    serde_json::json!({
        "id": j.id,
        "label": j.label,
        "direction": j.direction,
        "cameras": j.steps.iter().map(|s| s.camera.as_str()).collect::<Vec<_>>(),
        "events": j.steps.iter().map(|s| s.event).collect::<Vec<_>>(),
        "start_ms": j.steps.first().map(|s| s.start_ms),
        "end_ms": j.steps.iter().filter_map(|s| s.end_ms).max(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journey_json_lists_the_cameras() {
        use rustnvr_core::journey::{JourneyDirection, JourneyStep, JourneyUpdate};
        let step = |event: i64, camera: &str, start_ms: i64| JourneyStep {
            event,
            camera: CameraId::new(camera).expect("id"),
            start_ms,
            end_ms: Some(start_ms + 4_000),
        };
        let j = JourneyUpdate {
            id: 7,
            label: "person".into(),
            steps: vec![step(7, "sonnette", 1_000), step(9, "entree", 8_000)],
            direction: Some(JourneyDirection::Arrival),
            ended: true,
        };
        let v = journey_json(&j);
        assert_eq!(v["cameras"], serde_json::json!(["sonnette", "entree"]));
        assert_eq!(v["direction"], "arrival");
        assert_eq!(
            (v["start_ms"].as_i64(), v["end_ms"].as_i64()),
            (Some(1_000), Some(12_000))
        );
    }

    #[test]
    fn object_kinds_make_safe_topic_levels() {
        assert_eq!(topic_label("person"), "person");
        assert_eq!(topic_label("Traffic Light"), "traffic_light");
        assert_eq!(topic_label("a/b+#"), "a_b__");
        assert_eq!(topic_label(" "), "object");
    }

    #[test]
    fn event_json_has_rounded_scores_and_objects() {
        let e = DetectionEvent {
            id: 1,
            camera: CameraId::new("jardin").expect("id"),
            kind: rustnvr_core::EventKind::Motion,
            start_ms: 10,
            end_ms: None,
            score: 0.060_104_17,
            zones: vec![],
            has_thumbnail: true,
            objects: vec![rustnvr_core::DetectedObject {
                label: "person".into(),
                score: 0.87,
                bbox: Some([0.25, 0.25, 0.5, 0.75]),
                zone: Some("Allée".into()),
                plate: None,
                plate_owner: None,
                by_camera: false,
                parked: false,
            }],
            journey: None,
            description: None,
            person: None,
            person_score: None,
        };
        // Values, not text: the key order of serde_json depends on its
        // features (`preserve_order`, enabled by the Claude SDK).
        let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).expect("json");
        assert_eq!(
            json(&event_json(&e)),
            json(
                r#"{"camera":"jardin","end_ms":null,"id":1,"kind":"motion","objects":[{"bbox":[0.25,0.25,0.5,0.75],"label":"person","score":0.87,"zone":"Allée"}],"ongoing":true,"score":0.06,"start_ms":10,"zones":[]}"#
            )
        );
        let ended = DetectionEvent {
            end_ms: Some(9_000),
            objects: vec![e.objects[0].clone(), e.objects[0].clone()],
            ..e
        };
        assert_eq!(
            json(&clip_json(
                &ended,
                "http://nvr:8080/api/v1/clips/ab.mp4",
                1234
            )),
            json(
                r#"{"bytes":1234,"camera":"jardin","clip_url":"http://nvr:8080/api/v1/clips/ab.mp4","end_ms":9000,"id":1,"objects":["person"],"start_ms":10}"#
            )
        );
        let t = rustnvr_core::TimelapseReady {
            camera: CameraId::new("jardin").expect("id"),
            rule: "nuit".into(),
            rule_name: "Nuit".into(),
            video: "2026-W50".into(),
            path: "/api/v1/cameras/jardin/timelapse-rules/nuit/2026-W50".into(),
            url: None,
            bytes: 99,
        };
        assert_eq!(
            json(&timelapse_json(&t)),
            json(
                r#"{"bytes":99,"camera":"jardin","path":"/api/v1/cameras/jardin/timelapse-rules/nuit/2026-W50","rule":"nuit","rule_name":"Nuit","url":null,"video":"2026-W50"}"#
            )
        );
    }

    #[test]
    fn parses_command_topics() {
        let t = Topics {
            prefix: "home/nvr".into(),
        };
        assert_eq!(
            t.presence_reset("home/nvr/garage/line/porte/presence/reset"),
            Some((CameraId::new("garage").expect("id"), "porte".to_owned()))
        );
        assert!(
            t.presence_reset("home/nvr/garage/line//presence/reset")
                .is_none()
        );
        assert!(
            t.presence_reset("home/nvr/garage/motion_detection/set")
                .is_none()
        );
        assert_eq!(
            t.ptz_preset("home/nvr/garage/ptz/preset/set")
                .map(|c| c.to_string()),
            Some("garage".to_owned())
        );
        assert!(t.ptz_preset("home/nvr/a/b/ptz/preset/set").is_none());
        assert!(t.ptz_preset("home/nvr/garage/audio/set").is_none());
        assert!(t.ptz_preset("home/nvr/ptz/preset/set").is_none());
        assert_eq!(
            t.camera_command("home/nvr/garage/ptz/move", "ptz/move")
                .map(|c| c.to_string()),
            Some("garage".to_owned())
        );
        assert_eq!(PtzStep::parse(b"left"), Some(PtzStep::Left));
        assert_eq!(PtzStep::parse(b" ZOOM_IN\n"), Some(PtzStep::ZoomIn));
        assert_eq!(PtzStep::parse(b"sideways"), None);
        assert_eq!(PtzStep::Down.velocity(), (0.0, -0.5, 0.0));
        assert_eq!(
            t.camera_command("home/nvr/garage/event/create", "event/create")
                .map(|c| c.to_string()),
            Some("garage".to_owned())
        );
        assert!(
            t.camera_command("home/nvr/garage/xevent/create", "event/create")
                .is_none()
        );
        assert!(
            t.camera_command("home/nvr/detection/set", "record_mode/set")
                .is_none()
        );
        let parse = |topic: &str| t.command(topic).map(|(c, s)| (c.to_string(), s));
        assert_eq!(
            parse("home/nvr/jardin/motion_detection/set"),
            Some(("jardin".into(), Switch::Motion))
        );
        assert_eq!(
            parse("home/nvr/jardin/audio/set"),
            Some(("jardin".into(), Switch::Audio))
        );
        assert_eq!(
            parse("home/nvr/jardin/active/set"),
            Some(("jardin".into(), Switch::Active))
        );
        assert_eq!(
            parse("home/nvr/jardin/notifications/set"),
            Some(("jardin".into(), Switch::Notifications))
        );
        assert!(parse("home/nvr/jardin/notifications").is_none());
        assert!(parse("home/nvr/jardin/motion").is_none());
        assert!(parse("home/nvr/jardin/audio").is_none());
        assert!(parse("home/nvr/jardin/active").is_none());
        assert!(parse("other/jardin/motion_detection/set").is_none());
        assert!(parse("home/nvr/a/b/motion_detection/set").is_none());
    }

    #[test]
    fn parses_command_payloads() {
        assert_eq!(parse_on_off(b"ON\n"), Some(true));
        assert_eq!(parse_on_off(b"off"), Some(false));
        assert_eq!(parse_on_off(b"PRESS"), None);
        let names = Names::french();
        assert_eq!(
            parse_record_mode(&names, "Sur mouvement".as_bytes()),
            Some(Some(RecordMode::Motion))
        );
        assert_eq!(parse_record_mode(&names, "Arrêté".as_bytes()), Some(None));
        assert_eq!(
            parse_record_mode(&names, b" Continuous "),
            Some(Some(RecordMode::Continuous))
        );
        assert_eq!(parse_record_mode(&names, b"off"), Some(None));
        assert_eq!(parse_record_mode(&names, b"jamais"), None);
        assert_eq!(event_seconds(b"PRESS"), MANUAL_EVENT_SECONDS);
        assert_eq!(event_seconds(b"90"), 90);
        assert_eq!(event_seconds(b"0"), MANUAL_EVENT_SECONDS);
        assert_eq!(event_seconds(b"99999"), MANUAL_EVENT_SECONDS);
        assert_eq!(
            event_command(b"ON"),
            ManualCommand::Start(MAX_MANUAL_EVENT_SECONDS)
        );
        assert_eq!(event_command(b" off "), ManualCommand::End);
        assert_eq!(event_command(b"90"), ManualCommand::Start(90));
        assert_eq!(
            event_command(b"PRESS"),
            ManualCommand::Start(MANUAL_EVENT_SECONDS)
        );
        let mut cam = CameraView {
            id: CameraId::new("jardin").expect("id"),
            name: "Jardin".into(),
            online: true,
            recording: true,
            record_mode: RecordMode::Motion,
            motion_enabled: true,
            motion_active: false,
            audio_enabled: false,
            active: true,
            notifications: true,
            onvif: false,
            night: None,
            device: None,
            person_detection: false,
            presence: Vec::new(),
            ptz_presets: Vec::new(),
            ptz: false,
            sounds: Vec::new(),
            speech: false,
            counters: Vec::new(),
            keep_counts: false,
        };
        assert_eq!(record_mode_name(&names, &cam), "Sur mouvement");
        cam.recording = false;
        assert_eq!(record_mode_name(&names, &cam), "Arrêté");
        // What is published is accepted back.
        for (_, mode) in RECORD_MODE_KEYS {
            let name = names.record_mode(mode);
            assert_eq!(parse_record_mode(&names, name.as_bytes()), Some(mode));
        }
    }

    #[test]
    fn counts_follow_the_last_picture() {
        use rustnvr_core::DetectedObject;
        let object = |label: &str, zone: Option<&str>, camera: bool| DetectedObject {
            label: label.into(),
            score: 0.8,
            bbox: Some([0.1, 0.5, 0.2, 0.9]),
            zone: zone.map(str::to_owned),
            plate: None,
            plate_owner: None,
            by_camera: camera,
            parked: false,
        };
        let counters = [
            Counter::new(None, "car"),
            Counter::new(Some("Allée"), "car"),
            Counter::new(Some("Allée"), "dog"),
        ];
        assert_eq!(counters[1].level, "zone/all_e/count/car");
        let e = DetectionEvent {
            id: 1,
            camera: CameraId::new("jardin").expect("id"),
            kind: rustnvr_core::EventKind::Motion,
            start_ms: 10,
            end_ms: None,
            score: 0.1,
            zones: vec![],
            has_thumbnail: true,
            objects: vec![
                object("car", Some("Allée"), false),
                object("car", None, false),
                object("dog", None, true),
            ],
            journey: None,
            description: None,
            person: None,
            person_score: None,
        };
        // A dog the camera reports itself is not counted (no box, no zone).
        assert_eq!(counts_of(&counters, &e, false), Some(vec![2, 1, 0]));
        assert_eq!(counts_of(&counters, &e, true), Some(vec![2, 1, 0]));
        let ended = DetectionEvent {
            end_ms: Some(20),
            ..e.clone()
        };
        assert_eq!(counts_of(&counters, &ended, false), Some(vec![0, 0, 0]));
        assert_eq!(
            counts_of(&counters, &ended, true),
            None,
            "kept when the event ends"
        );
        let empty = DetectionEvent {
            objects: vec![object("person", None, true)],
            ..e
        };
        assert_eq!(counts_of(&counters, &empty, false), Some(vec![0, 0, 0]));
        assert_eq!(
            counts_of(&counters, &empty, true),
            None,
            "kept until objects are recognized"
        );
    }

    #[test]
    fn object_sensors_follow_the_event() {
        // Seen during the event: ON, stays ON, OFF at its end.
        assert_eq!(object_sensor_step(true, true, false), (&["ON"][..], true));
        assert_eq!(object_sensor_step(true, false, true), (&[][..], true));
        assert_eq!(
            object_sensor_step(false, false, true),
            (&["OFF"][..], false)
        );
        // Recognized after the end: a pulse.
        assert_eq!(
            object_sensor_step(false, true, false),
            (&["ON", "OFF"][..], false)
        );
        assert_eq!(object_sensor_step(true, false, false), (&[][..], false));
        let group = |label: &str| {
            OBJECT_SENSORS
                .iter()
                .find(|(_, labels)| labels.contains(&label))
                .map(|(what, _)| *what)
        };
        assert_eq!(group("person"), Some("person"));
        assert_eq!(group("truck"), Some("vehicle"));
        assert_eq!(group("bicycle"), Some("vehicle"));
        assert_eq!(group("cat"), Some("animal"));
        assert_eq!(group("backpack"), None);
    }

    #[test]
    fn resolves_credentials() {
        let c = MqttConfig {
            enabled: true,
            username: Some("ha".into()),
            password_env: Some("PW".into()),
            ..MqttConfig::default()
        };
        let s = MqttSettings::from_config(&c, |_| Some("secret".into())).expect("settings");
        let (u, p) = s.credentials.expect("credentials");
        assert_eq!((u.as_str(), p.expose()), ("ha", "secret"));
        assert_eq!(s.discovery_prefix.as_deref(), Some("homeassistant"));
        assert!(MqttSettings::from_config(&c, |_| None).is_err());
    }

    #[test]
    fn sounds_are_found_by_any_of_their_names() {
        let names = Names::french();
        let sounds = vec![
            SoundView {
                id: "builtin-chime".into(),
                name: "Chime".into(),
                builtin: true,
            },
            SoundView {
                id: "colis".into(),
                name: "Colis".into(),
                builtin: false,
            },
        ];
        assert_eq!(sound_name(&names, &sounds[0]), "Carillon");
        assert_eq!(sound_name(&names, &sounds[1]), "Colis");
        for wanted in ["Carillon", " carillon ", "Chime", "builtin-chime"] {
            assert_eq!(
                find_sound(&names, &sounds, wanted).map(|s| s.id.as_str()),
                Some("builtin-chime")
            );
        }
        assert_eq!(
            find_sound(&names, &sounds, "COLIS").map(|s| s.id.as_str()),
            Some("colis")
        );
        assert!(find_sound(&names, &sounds, "sirène").is_none());
    }
}
