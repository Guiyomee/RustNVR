//! Camera and storage management from the API.
//!
//! The API crate does not know how cameras are started or settings stored:
//! the application implements [`NvrControl`] and registers it with
//! [`crate::ApiState::set_control`]. Without it, management routes answer 503.

use rustnvr_core::config::{
    AiConfig, MotionConfig, RecordMode, RecordingConfig, RemoteConfig, RtspTransport,
};
use rustnvr_core::{DetectedObject, MotionSettings, RtspTarget, Secret};
use rustnvr_stream::SessionOptions;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;

/// Boxed future returned by [`NvrControl`] methods.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One RTSP stream as entered in the interface.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamInput {
    /// `rtsp://` URL, without credentials.
    pub url: String,
    /// User name.
    #[serde(default)]
    pub username: Option<String>,
    /// Password. On update, `null`/absent keeps the stored password only when
    /// the address and user are unchanged; otherwise the request is rejected
    /// so it is typed again (an empty string means no password).
    #[serde(default)]
    pub password: Option<Secret>,
    /// RTP transport.
    #[serde(default)]
    pub transport: RtspTransport,
}

/// A camera as entered in the interface.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraInput {
    /// Identifier (creation only; taken from the URL on update).
    #[serde(default)]
    pub id: Option<String>,
    /// Display name.
    pub name: String,
    /// Connect and record this camera.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Continuous recording of the main stream.
    #[serde(default = "yes")]
    pub record: bool,
    /// Main stream (recorded); absent for a USB camera.
    #[serde(default)]
    pub main: Option<StreamInput>,
    /// A USB webcam instead of RTSP streams.
    #[serde(default)]
    pub usb: Option<rustnvr_core::config::UsbConfig>,
    /// Optional sub stream (live view).
    #[serde(default)]
    pub sub: Option<StreamInput>,
    /// Where to record (`local` and/or destination ids).
    #[serde(default = "local_only")]
    pub record_destinations: Vec<String>,
    /// Continuous or motion-triggered recording.
    #[serde(default)]
    pub record_mode: RecordMode,
    /// Per-camera retention, in days (`null`: only the destination's).
    #[serde(default)]
    pub retention_days: Option<u32>,
    /// Per-camera size limit per destination, in GB.
    #[serde(default)]
    pub max_size_gb: Option<u32>,
    /// Record the sound; absent keeps the current choice (on for a new camera).
    #[serde(default)]
    pub record_audio: Option<bool>,
    /// Port of the ONVIF service, for PTZ (`null`: none).
    #[serde(default)]
    pub onvif_port: Option<u16>,
    /// User name RTSP clients must give for this camera, instead of the
    /// general one of the republication (`null` or empty: the general one).
    #[serde(default)]
    pub restream_username: Option<String>,
    /// Its password; absent keeps the stored one.
    #[serde(default)]
    pub restream_password: Option<Secret>,
    /// Creation only: the camera this one is a copy of. The new camera takes
    /// its detection settings and the viewer accounts that see it; its
    /// passwords are never copied.
    #[serde(default)]
    pub copy_from: Option<String>,
    /// With `copy_from`: also take its zones, privacy masks and crossing
    /// lines (drawn on its picture, so left out by default).
    #[serde(default)]
    pub copy_zones: bool,
}

/// A storage destination as entered in the interface. For `local`, only the
/// retention fields are used.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DestinationInput {
    /// Identifier (creation only).
    #[serde(default)]
    pub id: Option<String>,
    /// Display name.
    #[serde(default)]
    pub name: Option<String>,
    /// Directory on the mounted share.
    #[serde(default)]
    pub path: Option<String>,
    /// Require a mounted filesystem other than the system disk.
    #[serde(default = "yes")]
    pub require_mount: bool,
    /// Retention in days (`null`: no age limit).
    #[serde(default)]
    pub retention_days: Option<u32>,
    /// Maximum size in GB (`null`: no size limit).
    #[serde(default)]
    pub max_size_gb: Option<u32>,
    /// Free space to keep (GB).
    #[serde(default)]
    pub min_free_gb: Option<u32>,
    /// S3 or SFTP upload; a secret left out is kept from the previous settings
    /// only when the address is unchanged (same S3 endpoint/region/bucket/key,
    /// or same SFTP host/port/user); otherwise the request is rejected so it
    /// is sent again.
    #[serde(default)]
    pub remote: Option<RemoteConfig>,
}

fn yes() -> bool {
    true
}

fn local_only() -> Vec<String> {
    vec![rustnvr_core::config::LOCAL_DESTINATION.to_owned()]
}

/// Why a management operation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlError {
    /// The input is invalid; the message is shown to the user.
    Invalid(String),
    /// No such camera.
    NotFound(String),
    /// The identifier is already used.
    Conflict(String),
    /// The camera is declared in the configuration file and cannot be changed from the API.
    ReadOnly(String),
    /// Storage or startup failure.
    Internal(String),
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ControlError::Invalid(m)
            | ControlError::NotFound(m)
            | ControlError::Conflict(m)
            | ControlError::ReadOnly(m)
            | ControlError::Internal(m) => f.write_str(m),
        }
    }
}

/// Implemented by the application to manage cameras and storage at run time.
pub trait NvrControl: Send + Sync {
    /// Adds and starts a camera.
    fn create(&self, input: CameraInput) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Replaces a managed camera's settings and restarts it.
    fn update(&self, id: String, input: CameraInput) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Stops and removes a managed camera. Its recordings stay on disk.
    fn delete(&self, id: String) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Main stream endpoint and options of a camera, to test its connection.
    fn target(&self, id: String) -> BoxFuture<'_, Option<(RtspTarget, SessionOptions)>>;
    /// Adds a storage destination.
    fn create_destination(
        &self,
        input: DestinationInput,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Changes a destination added from the interface, or the retention of `local`.
    fn update_destination(
        &self,
        id: String,
        input: DestinationInput,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Removes a destination that no camera records to. Its files are not deleted.
    fn delete_destination(&self, id: String) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Motion detection settings of a camera (defaults if never set).
    fn motion(&self, id: String) -> BoxFuture<'_, Result<MotionSettings, ControlError>>;
    /// Stores and applies the motion detection settings of a camera
    /// (detection restarts; the camera stream is not interrupted).
    fn set_motion(
        &self,
        id: String,
        settings: MotionSettings,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Switches the recording of the sound of a camera (stored with the
    /// camera). Off applies at once; on starts with the next key frame.
    fn set_audio(&self, id: String, enabled: bool) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Pauses a camera (stopped: no connection, recording, detection or
    /// live view) or resumes it. Kept in memory only: every camera runs
    /// again when RustNVR restarts. Any camera, `config.toml` ones included.
    fn set_camera_paused(
        &self,
        id: String,
        paused: bool,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Pauses motion detection on every camera, or resumes it (kept across
    /// restarts; the settings of each camera do not change).
    fn set_detection_paused(&self, paused: bool) -> BoxFuture<'_, Result<(), ControlError>>;
    /// MQTT settings (never the password) and connection state.
    fn mqtt(&self) -> BoxFuture<'_, MqttView>;
    /// Stores the MQTT settings and reconnects.
    fn set_mqtt(&self, input: MqttInput) -> BoxFuture<'_, Result<(), ControlError>>;
    /// General settings in effect.
    fn settings(&self) -> BoxFuture<'_, SettingsView>;
    /// Stores (`settings.ui.toml`) and applies the language of RustNVR
    /// itself (`None`: not chosen): Home Assistant names are announced again.
    fn set_language(&self, language: Option<String>) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Stores and applies general settings (cameras restart if recording
    /// settings changed, detections if detection settings changed).
    fn set_settings(&self, input: SettingsInput) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Object recognition settings and state.
    fn ai(&self) -> BoxFuture<'_, AiView>;
    /// Checks, stores (`ai.ui.toml`) and applies object recognition settings,
    /// without restarting.
    fn set_ai(&self, settings: AiConfig) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Analyses a current picture of `camera` with the running provider.
    fn ai_test(&self, camera: String) -> BoxFuture<'_, Result<AiTestResult, ControlError>>;
    /// Asks the vision model of `[ai.vision]` to describe event `id` now,
    /// from its picture; stores the sentence and returns it.
    fn describe_event(&self, id: i64) -> BoxFuture<'_, Result<String, ControlError>> {
        let _ = id;
        Box::pin(async {
            Err(ControlError::Invalid(
                "no vision model in this build".into(),
            ))
        })
    }
    /// Corrects the recognized person of event `id` (`POST /events/{id}/person`,
    /// administrators): `person` `None` clears the label; `Some(name)` sets it
    /// to that person. When `enroll` and a face is found on the event picture,
    /// that face is also enrolled under the person (re-enrolment on an explicit
    /// correction). Error if no such event, or `enroll` with no usable face.
    fn set_event_person(
        &self,
        id: i64,
        person: Option<String>,
        enroll: bool,
    ) -> BoxFuture<'_, Result<(), ControlError>> {
        let _ = (id, person, enroll);
        Box::pin(async {
            Err(ControlError::Invalid(
                "face recognition not available in this build".into(),
            ))
        })
    }
    /// The models a vision service offers (`POST /ai/vision/models`), for
    /// the settings to choose from.
    fn vision_models(
        &self,
        input: VisionModelsInput,
    ) -> BoxFuture<'_, Result<Vec<String>, ControlError>> {
        let _ = input;
        Box::pin(async {
            Err(ControlError::Invalid(
                "no vision model in this build".into(),
            ))
        })
    }
    /// Checks a CodeProject.AI / DeepStack server (not stored) with a test
    /// pattern.
    fn ai_probe(&self, input: AiProbeInput) -> BoxFuture<'_, AiProbeResult>;
    /// Downloads a model of the built-in recognition (checked by its SHA-256)
    /// into the data directory, unless it is already there.
    fn ai_download_model(&self, id: String) -> BoxFuture<'_, Result<AiModelView, ControlError>>;
    /// Webhooks in effect.
    fn webhooks(&self) -> BoxFuture<'_, Vec<rustnvr_core::config::WebhookConfig>>;
    /// Checks, stores (`webhooks.ui.toml`) and applies the webhooks.
    fn set_webhooks(
        &self,
        hooks: Vec<rustnvr_core::config::WebhookConfig>,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Calls `hook` once with a sample event.
    fn test_webhook(
        &self,
        hook: rustnvr_core::config::WebhookConfig,
    ) -> BoxFuture<'_, WebhookTestResult>;
    /// Starts an event of `seconds` (1 to 3600) on `camera`, as the MQTT
    /// command does; its identifier.
    fn manual_event(
        &self,
        camera: String,
        seconds: u32,
    ) -> BoxFuture<'_, Result<i64, ControlError>>;
    /// Settings of the MCP server in effect.
    fn mcp(&self) -> BoxFuture<'_, rustnvr_core::config::McpConfig>;
    /// Checks and stores (`mcp.ui.toml`) the settings of the MCP server.
    fn set_mcp(
        &self,
        settings: rustnvr_core::config::McpConfig,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Checks the watched repository for a newer version now.
    fn check_updates(&self) -> BoxFuture<'_, crate::dto::UpdateStatus>;
    /// Makes the time-lapse of `camera` for the local `day` (`YYYY-MM-DD`)
    /// now, in the background (an existing one is replaced).
    fn make_timelapse(
        &self,
        camera: String,
        day: String,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Stops the time-lapse of `camera` for `day` if it is waiting or being
    /// made; whether one was.
    fn stop_timelapse(&self, camera: String, day: String) -> BoxFuture<'_, bool>;
    /// Makes the video `name` (a period, `crate::timelapse::period_name`) of
    /// the time-lapse rule `rule` of `camera` now, in the background, from
    /// the days of that period up to yesterday. Stopped with
    /// [`Self::stop_timelapse`] and `crate::timelapse::rule_job`.
    fn make_timelapse_rule(
        &self,
        camera: String,
        rule: String,
        name: String,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Makes the video `name` of `camera` once with the settings of `rule`
    /// (on demand, kept as `rustnvr_core::timelapse::ON_DEMAND_ID`).
    fn make_timelapse_once(
        &self,
        camera: String,
        rule: rustnvr_core::timelapse::TimelapseRule,
        name: String,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Turns the check for new versions on or off (`updates.ui.toml`), then
    /// checks.
    fn set_updates(
        &self,
        check: bool,
    ) -> BoxFuture<'_, Result<crate::dto::UpdateStatus, ControlError>>;
    /// Who is inside according to each line counting the presence:
    /// camera, line, count.
    fn presence(&self) -> BoxFuture<'_, Vec<(String, String, u64)>>;
    /// Days with kept pictures (`ai.keep_pictures`), the most recent first.
    fn captures(&self) -> BoxFuture<'_, Result<Vec<CaptureDay>, ControlError>>;
    /// Kept pictures of `camera` on `day`.
    fn capture_pictures(
        &self,
        camera: String,
        day: String,
    ) -> BoxFuture<'_, Result<Vec<CapturePicture>, ControlError>>;
    /// The JPEG of a kept picture.
    fn capture_picture(
        &self,
        camera: String,
        day: String,
        file: String,
    ) -> BoxFuture<'_, Result<Vec<u8>, ControlError>>;
    /// Deletes the kept pictures of `camera` on `day` (only `file` when
    /// given); how many.
    fn delete_captures(
        &self,
        camera: String,
        day: String,
        file: Option<String>,
    ) -> BoxFuture<'_, Result<usize, ControlError>>;
    /// Counts the kept pictures of `selection`, and deletes them when
    /// `delete` (`POST /ai/captures/delete` and its preview).
    fn select_captures(
        &self,
        selection: CaptureSelection,
        delete: bool,
    ) -> BoxFuture<'_, Result<CapturesSelected, ControlError>>;
    /// Analyses again the kept pictures of `camera` on `day` (only `file`
    /// when given) with the current recognition settings.
    fn replay(
        &self,
        camera: String,
        day: String,
        file: Option<String>,
    ) -> BoxFuture<'_, Result<ReplayResult, ControlError>>;
    /// Scans the kept pictures of `request` for faces and groups the ones that
    /// look alike (`POST /ai/faces/scan`; built-in face recognition).
    fn scan_faces(
        &self,
        request: FaceScanRequest,
    ) -> BoxFuture<'_, Result<FaceScanResult, ControlError>>;
    /// The enrolled people, newest first (`GET /ai/faces/people`).
    fn people(&self) -> BoxFuture<'_, Result<Vec<Person>, ControlError>>;
    /// The reference faces of a person (`GET /ai/faces/people/{id}`); error if
    /// no such person.
    fn person_faces(&self, id: i64) -> BoxFuture<'_, Result<Vec<PersonFace>, ControlError>>;
    /// Enrolls faces from a scan under a new or existing person
    /// (`POST /ai/faces/people`).
    fn enroll(&self, request: EnrollRequest) -> BoxFuture<'_, Result<Enrolled, ControlError>>;
    /// Renames a person (`PUT /ai/faces/people/{id}`); error if no such person.
    fn rename_person(&self, id: i64, name: String) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Deletes a person and all their faces (`DELETE /ai/faces/people/{id}`);
    /// with `forget_events`, their name on the past events too.
    fn delete_person(
        &self,
        id: i64,
        forget_events: bool,
    ) -> BoxFuture<'_, Result<FaceRemoval, ControlError>>;
    /// Removes one reference face (`DELETE /ai/faces/faces/{id}`).
    fn delete_face(&self, id: i64) -> BoxFuture<'_, Result<FaceRemoval, ControlError>>;
    /// The JPEG bytes of a reference face's thumbnail
    /// (`GET /ai/faces/thumb/{id}`); error if no such face.
    fn face_thumbnail(&self, id: i64) -> BoxFuture<'_, Result<Vec<u8>, ControlError>>;
    /// Starts the presence count of a line again from zero.
    fn reset_presence(
        &self,
        camera: String,
        line: String,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// A backup of the configuration (files and detection settings),
    /// encrypted with `passphrase`.
    fn backup(&self, passphrase: String) -> BoxFuture<'_, Result<Vec<u8>, ControlError>>;
    /// Opens a backup and tells what restoring it would do.
    fn backup_inspect(
        &self,
        data: Vec<u8>,
        passphrase: String,
    ) -> BoxFuture<'_, Result<BackupPreview, ControlError>>;
    /// Restores the files `files` of a backup, and its detection settings
    /// when `motion`; used from the next start of the server.
    fn backup_restore(
        &self,
        data: Vec<u8>,
        passphrase: String,
        files: Vec<String>,
        motion: bool,
    ) -> BoxFuture<'_, Result<BackupRestored, ControlError>>;
    /// The automatic backups: settings, folder, files.
    fn auto_backup(&self) -> BoxFuture<'_, Result<AutoBackupView, ControlError>>;
    /// Stores the settings of the automatic backups.
    fn set_auto_backup(
        &self,
        input: AutoBackupInput,
    ) -> BoxFuture<'_, Result<AutoBackupView, ControlError>>;
    /// Makes an automatic backup now (with the stored settings, even off).
    fn run_auto_backup(&self) -> BoxFuture<'_, Result<AutoBackupRun, ControlError>>;
    /// The presets of a motorised camera (ONVIF PTZ); fails when the camera
    /// has no ONVIF service configured or announces no PTZ.
    fn ptz_presets(&self, camera: String) -> BoxFuture<'_, Result<Vec<PtzPreset>, ControlError>>;
    /// The record of a camera read through ONVIF (maker, model, firmware,
    /// serial number), kept from the last reading unless `fresh`.
    fn camera_device(
        &self,
        camera: String,
        fresh: bool,
    ) -> BoxFuture<'_, Result<CameraDevice, ControlError>>;
    /// What a camera detects itself, read from its ONVIF events (its port
    /// must be set), kept from the last reading unless `fresh`.
    fn onvif_detections(
        &self,
        camera: String,
        fresh: bool,
    ) -> BoxFuture<'_, Result<OnvifDetections, ControlError>>;
    /// Restarts a camera through ONVIF (its port must be set); the message
    /// the camera gives.
    fn reboot_camera(&self, camera: String) -> BoxFuture<'_, Result<String, ControlError>>;
    /// The photo the camera gives through ONVIF (`GetSnapshotUri`), privacy
    /// masks applied, as events use it with `camera_photo`: a JPEG, at most
    /// `width` wide (0: the camera's size; `None`: the camera's setting).
    fn camera_photo(
        &self,
        camera: String,
        width: Option<u32>,
    ) -> BoxFuture<'_, Result<Vec<u8>, ControlError>>;
    /// Moves a motorised camera, or changes its presets.
    fn ptz_command(
        &self,
        camera: String,
        command: PtzCommand,
    ) -> BoxFuture<'_, Result<(), ControlError>>;
    /// State of the text to speech, for the language of RustNVR.
    fn speech(&self) -> BoxFuture<'_, SpeechStatus>;
    /// Starts downloading the text to speech (engine and voice of the
    /// language of RustNVR) in the background; refused while one runs.
    fn install_speech(&self) -> BoxFuture<'_, Result<(), ControlError>>;
    /// Says `text` (one line) in the language of RustNVR: the sample rate
    /// and the sound (mono, 16 bits).
    fn synthesize(&self, text: String) -> BoxFuture<'_, Result<(u32, Vec<i16>), ControlError>>;
}

/// The text to speech (`GET /speech`): Piper and one voice, downloaded on
/// demand.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SpeechStatus {
    /// It can run on this machine (Linux x86-64 or ARM 64 bits).
    pub supported: bool,
    /// The engine and the voice of the language of RustNVR are there.
    pub installed: bool,
    /// Being downloaded.
    pub installing: bool,
    /// Name of the voice for the language of RustNVR.
    pub voice: String,
    /// Language of that voice (`fr`, `en`, `da`; English for the others).
    pub voice_language: String,
    /// Licences of the engine and of the voice.
    pub license: String,
    /// What installing downloads now, in bytes (0 when installed).
    pub download_bytes: u64,
    /// Why the last installation failed.
    pub error: Option<String>,
}

/// What a camera detects itself, read from its ONVIF events (`GET
/// /cameras/{id}/onvif/detections`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OnvifDetections {
    /// When it was read, in milliseconds since the Unix epoch.
    pub read_ms: i64,
    /// The detection topics: those the camera lists, in its order, then
    /// those it sends without listing them.
    pub detections: Vec<OnvifDetection>,
    /// How many other topics it lists or sends (settings changed, storage,
    /// processor load…), not shown.
    pub other_topics: usize,
    /// The subscription that turns the chosen detections into events;
    /// `None` while none is chosen (or the camera is paused).
    pub listening: Option<OnvifListening>,
}

/// The subscription of RustNVR to the events of a camera, for the
/// detections chosen on it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OnvifListening {
    /// Subscribed, receiving the events.
    pub connected: bool,
    /// Since when it is in this state (milliseconds since the Unix epoch).
    pub since_ms: i64,
    /// Why it is not connected (it tries again).
    pub error: Option<String>,
    /// The chosen detections active now (topics).
    pub active: Vec<String>,
}

/// A detection topic of a camera.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OnvifDetection {
    /// Topic, without prefixes (`RuleEngine/MyRuleDetector/PeopleDetect`).
    pub topic: String,
    /// `motion`, `motion_alarm`, `person`, `vehicle`, `animal`, `face`,
    /// `visitor`, `package` or `other`.
    pub kind: String,
    /// Listed by the camera; `false`: sent without being listed.
    pub announced: bool,
    /// The state the camera sent when read (`None`: none sent).
    pub state: Option<bool>,
}

/// The record of a camera, as it gives it through ONVIF (`GET
/// /cameras/{id}/device`); absent fields: not given by the camera.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CameraDevice {
    /// Maker.
    pub manufacturer: Option<String>,
    /// Model.
    pub model: Option<String>,
    /// Firmware version.
    pub firmware: Option<String>,
    /// Serial number.
    pub serial: Option<String>,
    /// Hardware reference.
    pub hardware: Option<String>,
}

/// A position stored on a motorised camera.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PtzPreset {
    /// Its token (`POST …/ptz/presets/{token}/goto`).
    pub token: String,
    /// Its name.
    pub name: String,
}

/// Speeds of a continuous move, each from -1 to 1 (absent: 0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PtzMove {
    /// Left (< 0) or right (> 0).
    #[serde(default)]
    pub pan: f32,
    /// Down (< 0) or up (> 0).
    #[serde(default)]
    pub tilt: f32,
    /// Out (< 0) or in (> 0).
    #[serde(default)]
    pub zoom: f32,
}

/// What to do with a motorised camera.
#[derive(Clone, Debug, PartialEq)]
pub enum PtzCommand {
    /// Moves until [`PtzCommand::Stop`] (or a few seconds at most).
    Move(PtzMove),
    /// Stops moving.
    Stop,
    /// Goes to a preset (its token).
    Goto(String),
    /// Stores the current position as a new preset with this name.
    SetPreset(String),
    /// Deletes a preset (its token).
    RemovePreset(String),
}

/// Object recognition settings and state (`GET /api/v1/ai`).
#[derive(Clone, Debug, Serialize)]
pub struct AiView {
    /// Settings in effect, as in `[ai]` (API keys are only referenced by the
    /// name of their environment variable).
    pub settings: AiConfig,
    /// Provider running (`onnx`, `deepstack_http`), if any.
    pub active: Option<String>,
    /// Where its analyses run (`CPU`, `GPU`…): `CPU · ONNX Runtime`,
    /// `CPU · tract` or `GPU Intel · OpenVINO` for the built-in recognition,
    /// as last reported by CodeProject.AI, unknown otherwise.
    pub device: Option<String>,
    /// The OpenVINO package (`id` `openvino`), so that the built-in
    /// recognition computes on an Intel graphics chip; `None` when this
    /// build cannot use it (no built-in recognition, not x86-64).
    pub openvino: Option<AiModelView>,
    /// The Intel graphics chip RustNVR sees, if any (built-in recognition
    /// on x86-64 only).
    pub intel_chip: Option<IntelChipView>,
    /// The settings ask for the Intel graphics chip and it is installed,
    /// but another library is loaded: it takes effect at the next start.
    pub device_restart_needed: bool,
    /// OpenVINO or Intel's driver was downloaded by an older RustNVR: it
    /// works, and `POST /ai/models/openvino` fetches the newer versions.
    pub openvino_update: bool,
    /// The CUDA package (`id` `cuda`), so that the built-in recognition
    /// computes on an NVIDIA card; `None` when this build cannot use it.
    pub cuda: Option<AiModelView>,
    /// The NVIDIA card RustNVR sees, if any (built-in recognition on x86-64
    /// only).
    pub nvidia_card: Option<NvidiaCardView>,
    /// The CUDA package was downloaded by an older RustNVR:
    /// `POST /ai/models/cuda` fetches the newer one.
    pub cuda_update: bool,
    /// Why the configured provider is not running.
    pub error: Option<String>,
    /// Analyses of events that failed in a row while it runs (0 after a
    /// success); from 3, the « IA » notifications report it.
    pub failures: u32,
    /// Error of the last of these failures.
    pub failure: Option<String>,
    /// The built-in recognition is compiled in.
    pub onnx_available: bool,
    /// Motion detection can run (database and FFmpeg): recognition needs it.
    pub detection_ready: bool,
    /// The settings come from the interface (`ai.ui.toml`).
    pub managed: bool,
    /// Models of the built-in recognition that can be downloaded.
    pub models: Vec<AiModelView>,
    /// The two models of plate reading (`settings.plates`): detector, then
    /// reader; both must be downloaded.
    pub plate_models: Vec<AiModelView>,
    /// The two models of face recognition (`crate` `faces`): detector (YuNet),
    /// then fingerprint (SFace); both must be downloaded for the face scan.
    pub face_models: Vec<AiModelView>,
    /// The recognition on a Google Coral is compiled in.
    pub edgetpu_available: bool,
    /// Models for the Coral that can be downloaded.
    pub edgetpu_models: Vec<AiModelView>,
    /// TensorFlow Lite and libedgetpu as loaded (`TensorFlow Lite 2.17.1
    /// (path), libedgetpu … (path)`).
    pub edgetpu_runtime: Option<String>,
    /// Why they cannot be loaded.
    pub edgetpu_runtime_error: Option<String>,
    /// Corals plugged in, as this process sees them.
    pub corals: Vec<CoralView>,
    /// An API key of the vision model (`settings.vision`) is stored (it is
    /// never sent back: a `PUT` without `api_key` keeps it, `""` removes it).
    pub vision_key_set: bool,
    /// The vision model is set up and ready.
    pub vision_active: bool,
    /// Why the vision model set up is not ready.
    pub vision_error: Option<String>,
}

/// A Google Coral seen by RustNVR (`GET /api/v1/ai`).
#[derive(Clone, Debug, Serialize)]
pub struct CoralView {
    /// `usb` or `pci`.
    pub bus: String,
    /// `/dev/bus/usb/002/003` or `/dev/apex_0`.
    pub path: String,
    /// This process may open it (read and write).
    pub accessible: bool,
    /// USB: already started once (`18d1:9302`; `1a6e:089a` before its first
    /// use). PCIe: always.
    pub initialized: bool,
}

/// Answer of a webhook to `POST /api/v1/webhooks/test`.
#[derive(Clone, Debug, Serialize)]
pub struct WebhookTestResult {
    /// HTTP status answered, if the address answered.
    pub status: Option<u16>,
    /// Time taken.
    pub ms: u64,
    /// Why the call failed (no answer, error status).
    pub error: Option<String>,
}

/// An Intel graphics chip and its compute driver (`GET /api/v1/ai`).
#[derive(Clone, Debug, Serialize)]
pub struct IntelChipView {
    /// PCI id, `8086:1912` (HD Graphics 530).
    pub pci_id: String,
    /// Branch of Intel's driver it needs: `legacy` (generations 8 to 11),
    /// `current` (12 and later), `None` for a chip neither knows.
    pub branch: Option<String>,
    /// RustNVR may open its render node (`/dev/dri/renderD…`).
    pub usable: bool,
    /// Where its OpenCL driver comes from: `system` (installed on the
    /// machine), `downloaded` (by RustNVR) or `missing`.
    pub driver: String,
    /// The OpenCL loader `libOpenCL.so.1` is installed.
    pub opencl_loader: bool,
}

/// An NVIDIA card (`GET /api/v1/ai`).
#[derive(Clone, Debug, Serialize)]
pub struct NvidiaCardView {
    /// Its devices (`/dev/nvidiactl`, `/dev/nvidia0`) are there.
    pub usable: bool,
    /// The driver's `libcuda.so.1` is found.
    pub driver: bool,
}

/// A downloadable model (`GET /api/v1/ai`, `POST /api/v1/ai/models/{id}`).
#[derive(Clone, Debug, Serialize)]
pub struct AiModelView {
    /// Identifier (`yolox_nano`).
    pub id: String,
    /// Name shown.
    pub name: String,
    /// Size of the file.
    pub bytes: u64,
    /// Licence of the model.
    pub license: String,
    /// What to expect (speed, accuracy).
    pub hint: String,
    /// Where it is (or will be) on the server.
    pub path: String,
    /// The file is there.
    pub downloaded: bool,
}

/// One object found by `POST /api/v1/ai/test`.
#[derive(Clone, Debug, Serialize)]
pub struct AiTestObject {
    /// What was found.
    #[serde(flatten)]
    pub object: DetectedObject,
    /// It passes the filters (confidence, labels, camera objects).
    pub kept: bool,
}

/// Server checked by `POST /api/v1/ai/probe`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiProbeInput {
    /// Base address (`http://127.0.0.1:32168`).
    pub url: String,
    /// Environment variable holding the API key, if any.
    #[serde(default)]
    pub api_key_env: Option<String>,
}

/// Vision service asked for its models by `POST /api/v1/ai/vision/models`
/// (not stored).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisionModelsInput {
    /// Kind of service.
    pub provider: rustnvr_core::config::VisionProvider,
    /// Base address; absent: the usual one of the service.
    #[serde(default)]
    pub url: Option<String>,
    /// API key typed in (not stored); absent: the stored one, for the same
    /// service and address.
    #[serde(default)]
    pub api_key: Option<rustnvr_core::Secret>,
    /// Environment variable holding the key.
    #[serde(default)]
    pub api_key_env: Option<String>,
}

/// Answer of `POST /api/v1/ai/vision/models`.
#[derive(Clone, Debug, Serialize)]
pub struct VisionModelsView {
    /// Model names; for Ollama, those that see pictures.
    pub models: Vec<String>,
}

/// Answer of `POST /api/v1/ai/probe`.
#[derive(Clone, Debug, Serialize)]
pub struct AiProbeResult {
    /// The server answered and its object detection works.
    pub ok: bool,
    /// Time taken.
    pub ms: u64,
    /// Where the detection ran (`CPU`, `GPU`…), when the server tells.
    pub device: Option<String>,
    /// Why it failed, in French (never the address).
    pub error: Option<String>,
}

/// Result of `POST /api/v1/ai/test?camera=…`.
#[derive(Clone, Debug, Serialize)]
pub struct AiTestResult {
    /// Duration of the analysis.
    pub ms: u64,
    /// Where it ran (`CPU`, `GPU`…), when the provider tells.
    pub device: Option<String>,
    /// Everything found, most confident first.
    pub objects: Vec<AiTestObject>,
    /// The analysed picture, as a `data:image/jpeg;base64,…` URL.
    pub image: String,
}

/// General settings sent by the interface (`PUT /api/v1/settings`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsInput {
    /// `[recording]`.
    pub recording: RecordingConfig,
    /// `[motion]`.
    pub motion: MotionConfig,
    /// `live.transcode`.
    pub live_transcode: bool,
    /// `live.max_bitrate_kbps`.
    pub live_max_bitrate_kbps: u32,
    /// `live.hwaccel`; absent keeps the current one.
    #[serde(default)]
    pub live_hwaccel: Option<rustnvr_core::config::HwAccelMode>,
    /// `storage.low_space_percent`.
    pub low_space_percent: u8,
    /// `storage.default_destination`; absent keeps the current one.
    #[serde(default)]
    pub default_destination: Option<String>,
    /// `[restream]` (RTSP republication); absent keeps the current one.
    #[serde(default)]
    pub restream: Option<RestreamInput>,
}

/// RTSP republication settings sent by the interface.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestreamInput {
    /// Serve the cameras over RTSP.
    pub enabled: bool,
    /// Listening address.
    pub listen: String,
    /// Most clients at a time.
    pub max_clients: u32,
    /// Most clients at a time from one address; absent keeps the current one.
    #[serde(default)]
    pub max_clients_per_address: Option<u32>,
    /// Listen on the network without credentials.
    #[serde(default)]
    pub allow_unauthenticated_remote: bool,
    /// User name asked to RTSP clients (`null` or empty: none).
    #[serde(default)]
    pub username: Option<String>,
    /// New password; absent or `null` keeps the stored one, `""` removes it.
    #[serde(default)]
    pub password: Option<Secret>,
}

/// RTSP republication settings shown by the interface. Never contains the
/// password.
#[derive(Clone, Debug, Serialize)]
pub struct RestreamView {
    /// Serve the cameras over RTSP.
    pub enabled: bool,
    /// Listening address.
    pub listen: String,
    /// Most clients at a time.
    pub max_clients: u32,
    /// Most clients at a time from one address.
    pub max_clients_per_address: u32,
    /// Listen on the network without credentials.
    pub allow_unauthenticated_remote: bool,
    /// User name asked to RTSP clients.
    pub username: Option<String>,
    /// Whether a password is configured (directly or through an environment
    /// variable).
    pub has_password: bool,
}

/// General settings shown by the interface (`GET /api/v1/settings`).
#[derive(Clone, Debug, Serialize)]
pub struct SettingsView {
    /// `[recording]`.
    pub recording: RecordingConfig,
    /// `[motion]`.
    pub motion: MotionConfig,
    /// `live.transcode`.
    pub live_transcode: bool,
    /// `live.max_bitrate_kbps`.
    pub live_max_bitrate_kbps: u32,
    /// `live.hwaccel` (state of the card: `GET /system`, `hwaccel`).
    pub live_hwaccel: rustnvr_core::config::HwAccelMode,
    /// `storage.low_space_percent`.
    pub low_space_percent: u8,
    /// `storage.default_destination`: destination of cameras whose recording
    /// is enabled without choosing one.
    pub default_destination: String,
    /// `[restream]`: RTSP republication of the cameras.
    pub restream: RestreamView,
    /// Why the republication is enabled but not served (address in use…).
    pub restream_error: Option<String>,
    /// Read-only here: `live.ffmpeg`.
    pub ffmpeg: String,
    /// Settings were changed from the interface (`settings.ui.toml`).
    pub managed: bool,
}

/// MQTT settings sent by the interface (`PUT /api/v1/mqtt`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MqttInput {
    /// Connect to the broker.
    pub enabled: bool,
    /// Broker host.
    pub host: String,
    /// Broker port.
    pub port: u16,
    /// Encrypt the connection (TLS).
    #[serde(default)]
    pub tls: bool,
    /// PEM file of the broker's certificate authority, on the server.
    #[serde(default)]
    pub ca_file: Option<String>,
    /// User name.
    #[serde(default)]
    pub username: Option<String>,
    /// New password; `""` removes it. Absent or `null` keeps the stored one
    /// only when the broker is unchanged (same host, port, user, with TLS
    /// still on and the same CA file); otherwise the request is rejected so
    /// it is typed again.
    #[serde(default)]
    pub password: Option<Secret>,
    /// MQTT client identifier.
    pub client_id: String,
    /// Root of RustNVR topics.
    pub topic_prefix: String,
    /// Publish Home Assistant discovery messages.
    pub discovery: bool,
    /// Home Assistant discovery prefix.
    pub discovery_prefix: String,
    /// Event clips; absent keeps the current ones.
    #[serde(default)]
    pub clips: Option<rustnvr_core::config::EventClipConfig>,
}

/// MQTT settings and state shown by the interface. Never contains the password.
#[derive(Clone, Debug, Default, Serialize)]
pub struct MqttView {
    /// Connect to the broker.
    pub enabled: bool,
    /// Broker host.
    pub host: String,
    /// Broker port.
    pub port: u16,
    /// TLS.
    pub tls: bool,
    /// Certificate authority file, if any.
    pub ca_file: Option<String>,
    /// User name.
    pub username: Option<String>,
    /// Whether a password is configured (directly or through an environment variable).
    pub has_password: bool,
    /// MQTT client identifier.
    pub client_id: String,
    /// Root of RustNVR topics.
    pub topic_prefix: String,
    /// Home Assistant discovery.
    pub discovery: bool,
    /// Home Assistant discovery prefix.
    pub discovery_prefix: String,
    /// Event clips for Home Assistant and the JSON webhooks.
    pub clips: rustnvr_core::config::EventClipConfig,
    /// Settings come from the web interface (`mqtt.ui.toml`) rather than `config.toml`.
    pub managed: bool,
    /// Connected to the broker.
    pub connected: bool,
    /// Last connection error, if not connected.
    pub error: Option<String>,
}

/// A file of a backup compared with the current one.
#[derive(Clone, Debug, Serialize)]
pub struct BackupFile {
    /// File name (`config.toml`, `cameras.ui.toml`…).
    pub name: String,
    /// `same`, `changed`, `new` (only in the backup) or `not_in_backup`
    /// (kept as it is).
    pub state: &'static str,
    /// Why restoring this file (alone, with the current others) would not
    /// load, e.g. a model file missing here.
    pub problem: Option<String>,
}

/// A camera of the configuration once a backup is restored.
#[derive(Clone, Debug, Serialize)]
pub struct BackupCamera {
    /// Identifier.
    pub id: String,
    /// Display name.
    pub name: String,
}

/// What restoring a backup would do (`POST /api/v1/backup/inspect`).
#[derive(Clone, Debug, Serialize)]
pub struct BackupPreview {
    /// When the backup was made, in milliseconds since the Unix epoch.
    pub created_ms: i64,
    /// Version of RustNVR that made it.
    pub rustnvr: String,
    /// Each file.
    pub files: Vec<BackupFile>,
    /// Cameras once every file of the backup is restored.
    pub cameras: Vec<BackupCamera>,
    /// Cameras whose detection settings (zones, lines, masks) are in it.
    pub motion: Vec<String>,
    /// Whether the settings of the video wall are in it.
    pub wall: bool,
    /// Arrows between cameras (journeys) in it.
    pub journeys: usize,
    /// Why the restored configuration would not load (empty when it would).
    pub problems: Vec<String>,
}

/// What a restore did (`POST /api/v1/backup/restore`).
#[derive(Clone, Debug, Serialize)]
pub struct BackupRestored {
    /// Files written.
    pub files: Vec<String>,
    /// Cameras whose detection settings were restored.
    pub motion: usize,
    /// Whether the settings of the video wall were restored.
    pub wall: bool,
    /// Arrows between cameras restored.
    pub journeys: usize,
    /// Always true: the server uses them from its next start.
    pub restart_needed: bool,
}

/// Automatic backups of the configuration (`GET /api/v1/backup/auto`).
#[derive(Clone, Debug, Serialize)]
pub struct AutoBackupView {
    /// They are made.
    pub enabled: bool,
    /// Storage destination written to (`local` or a share), empty if none.
    pub destination: String,
    /// A new one once the last one is this many days old.
    pub every_days: u32,
    /// Backups kept (the oldest are deleted).
    pub keep: u32,
    /// A passphrase is stored (it is never shown).
    pub has_passphrase: bool,
    /// Folder they are written to.
    pub folder: Option<String>,
    /// Why that folder cannot be used now.
    pub folder_problem: Option<String>,
    /// Backups in that folder, newest first.
    pub backups: Vec<AutoBackupFile>,
    /// Last attempt since the server started.
    pub last: Option<AutoBackupRun>,
    /// When the next one is due (milliseconds since the Unix epoch), while
    /// enabled.
    pub next_ms: Option<i64>,
}

/// One automatic backup.
#[derive(Clone, Debug, Serialize)]
pub struct AutoBackupFile {
    /// File name (`rustnvr-config-20261121-033000.rnvrbak`).
    pub name: String,
    /// Size in bytes.
    pub bytes: u64,
    /// When it was written (milliseconds since the Unix epoch).
    pub created_ms: i64,
}

/// One attempt at an automatic backup.
#[derive(Clone, Debug, Serialize)]
pub struct AutoBackupRun {
    /// When (milliseconds since the Unix epoch).
    pub at_ms: i64,
    /// File written, when it worked.
    pub file: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
}

/// `PUT /api/v1/backup/auto` body.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoBackupInput {
    /// Make them.
    pub enabled: bool,
    /// Storage destination written to.
    #[serde(default)]
    pub destination: String,
    /// Days between two backups (1 to 30).
    pub every_days: u32,
    /// Backups kept (1 to 52).
    pub keep: u32,
    /// New passphrase; absent or empty: the stored one is kept.
    #[serde(default)]
    pub passphrase: Option<String>,
}

/// Kept pictures of one camera on one day (`GET /api/v1/ai/captures`).
#[derive(Clone, Debug, Serialize)]
pub struct CaptureDay {
    /// Camera identifier.
    pub camera: String,
    /// `YYYY-MM-DD` (UTC).
    pub day: String,
    /// Pictures.
    pub count: usize,
    /// Size on disk.
    pub bytes: u64,
}

/// A kept picture and what the recognition found in it.
#[derive(Clone, Debug, Serialize)]
pub struct CapturePicture {
    /// File name (`GET /api/v1/ai/captures/{camera}/{day}/{file}`).
    pub file: String,
    /// When it was analysed.
    pub at_ms: i64,
    /// Event and picture number within it, if it was an event picture.
    pub event: Option<i64>,
    /// Picture number within the event.
    pub picture: Option<u32>,
    /// Crossing line it was checking, if any.
    pub line: Option<String>,
    /// Recognition used.
    pub provider: String,
    /// Time taken.
    pub ms: u64,
    /// Objects found.
    pub found: Vec<rustnvr_core::DetectedObject>,
    /// Labels that counted for the camera (objects, zones, line).
    pub kept: Vec<String>,
}

/// Kept pictures a bulk deletion takes (`POST /api/v1/ai/captures/delete`
/// and `…/delete/preview`): those analysed in `[from_ms, to_ms)` matching
/// every filter given.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureSelection {
    /// One camera (`null`: all of them).
    #[serde(default)]
    pub camera: Option<String>,
    /// Analysed at or after (ms; default: the oldest).
    #[serde(default)]
    pub from_ms: Option<i64>,
    /// Analysed before (ms; default: now).
    #[serde(default)]
    pub to_ms: Option<i64>,
    /// `none`: nothing counted for the camera (the noise); `some`: something
    /// did; `null`: both.
    #[serde(default)]
    pub kept: Option<String>,
    /// Only the pictures where one of these labels counted.
    #[serde(default)]
    pub objects: Option<Vec<String>>,
}

/// What a bulk deletion of kept pictures found or did.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct CapturesSelected {
    /// Pictures taken (deleted, or to be deleted for the preview).
    pub count: usize,
    /// Their size, `.json` included.
    pub bytes: u64,
    /// Whether they were deleted (`false` for the preview).
    pub deleted: bool,
}

/// A kept picture analysed again (`POST /api/v1/ai/replay`).
#[derive(Clone, Debug, Serialize)]
pub struct ReplayPicture {
    /// The picture as kept (what was found then).
    pub before: CapturePicture,
    /// Objects found now, with the current recognition settings.
    pub found: Vec<rustnvr_core::DetectedObject>,
    /// Labels that count now (current objects, zones, line).
    pub kept: Vec<String>,
    /// Time taken now.
    pub ms: u64,
    /// The labels that count differ from then.
    pub changed: bool,
}

/// The recognition replayed on the kept pictures of a day.
#[derive(Clone, Debug, Serialize)]
pub struct ReplayResult {
    /// Recognition used now.
    pub provider: String,
    /// Every picture replayed, in time order.
    pub pictures: Vec<ReplayPicture>,
    /// Pictures whose counted labels changed.
    pub changed: usize,
    /// Pictures of the day left out (beyond the limit).
    pub skipped: usize,
}

/// What a face scan should look at (`POST /api/v1/ai/faces/scan`): the kept
/// pictures of a camera (all when `null`) analysed in `[from_ms, to_ms)`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceScanRequest {
    /// One camera (`null`: all of them).
    #[serde(default)]
    pub camera: Option<String>,
    /// Pictures taken at or after (ms; default: the oldest).
    #[serde(default)]
    pub from_ms: Option<i64>,
    /// Pictures taken before (ms; default: now).
    #[serde(default)]
    pub to_ms: Option<i64>,
    /// Cosine similarity at or above which two faces are grouped together
    /// (`null`: the default, `rustnvr_ai::faces::SAME_PERSON_COSINE`). 0..=1.
    #[serde(default)]
    pub similarity: Option<f32>,
    /// Minimum detection confidence to keep a face (`null`: the default,
    /// `rustnvr_ai::faces::SCORE_THRESHOLD`). 0..=1.
    #[serde(default)]
    pub min_score: Option<f32>,
    /// Minimum face side as a fraction of the picture's shorter side (`null`:
    /// the default, `rustnvr_ai::faces::MIN_FACE_FRACTION`). 0..=1.
    #[serde(default)]
    pub min_face: Option<f32>,
}

/// One face found by a scan, pointing at the kept picture it is in so the
/// interface can show it (`GET /api/v1/ai/captures/{camera}/{day}/{file}`).
/// Also the input of an enrolment (`EnrollRequest`): the client sends back the
/// faces it picked.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ScannedFace {
    /// Camera of the picture.
    pub camera: String,
    /// `YYYY-MM-DD` (UTC) folder of the picture.
    pub day: String,
    /// File name of the kept picture.
    pub file: String,
    /// When the picture was taken (ms since the Unix epoch).
    pub at_ms: i64,
    /// Face box as fractions of the picture, `[x0, y0, x1, y1]`.
    pub bbox: [f32; 4],
    /// Detection confidence, 0..=1.
    pub score: f32,
}

/// A group of faces that look like the same person.
#[derive(Clone, Debug, Serialize)]
pub struct FaceGroup {
    /// The face to show for the group (biggest, most confident).
    pub representative: ScannedFace,
    /// Every face in the group, the most confident first.
    pub faces: Vec<ScannedFace>,
}

/// What a face scan found (`POST /api/v1/ai/faces/scan`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct FaceScanResult {
    /// Pictures looked at.
    pub pictures: usize,
    /// Faces found in all.
    pub faces: usize,
    /// The groups, the largest first.
    pub groups: Vec<FaceGroup>,
    /// Whether the scan stopped at its limit.
    pub truncated: bool,
}

/// An enrolled person of the face recognition (`GET /api/v1/ai/faces/people`).
#[derive(Clone, Debug, Serialize)]
pub struct Person {
    /// Identifier.
    pub id: i64,
    /// Name, as typed.
    pub name: String,
    /// When the person was created (ms since the Unix epoch).
    pub created_ms: i64,
    /// How many reference faces they have.
    pub faces: i64,
    /// Path of a thumbnail to show them (`/ai/faces/thumb/{id}`), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
}

/// What removing a person or a face did (`DELETE /ai/faces/…`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FaceRemoval {
    /// Past events the name was erased from.
    pub events_cleared: u64,
    /// Thumbnail files not deleted yet (storage unreachable…): tried again
    /// until they are.
    pub thumbnails_left: usize,
}

/// One reference face of a person (`GET /api/v1/ai/faces/people/{id}`).
#[derive(Clone, Debug, Serialize)]
pub struct PersonFace {
    /// Identifier of the face.
    pub id: i64,
    /// Path of its thumbnail (`/ai/faces/thumb/{id}`).
    pub thumbnail: String,
    /// Camera the face came from.
    pub camera: String,
    /// `YYYY-MM-DD` (UTC) of the source picture.
    pub day: String,
    /// File name of the source kept picture.
    pub file: String,
    /// When the source picture was taken (ms since the Unix epoch).
    pub at_ms: i64,
}

/// Enrolls a person from faces picked in a scan
/// (`POST /api/v1/ai/faces/people`). The server re-reads each source picture,
/// re-detects the face at `bbox`, computes its embedding and cuts a thumbnail.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollRequest {
    /// Name to give the person; or, with `person`, ignored.
    #[serde(default)]
    pub name: Option<String>,
    /// Add to this existing person instead of creating one.
    #[serde(default)]
    pub person: Option<i64>,
    /// The faces to learn, as returned by the scan (`camera`, `day`, `file`,
    /// `at_ms`, `bbox`; `score` ignored).
    pub faces: Vec<ScannedFace>,
}

/// What an enrolment added (`POST /api/v1/ai/faces/people`).
#[derive(Clone, Debug, Serialize)]
pub struct Enrolled {
    /// The person, with their new face count.
    pub person: Person,
    /// How many of the requested faces were actually learned (a face the
    /// detector no longer finds at `bbox` is skipped).
    pub added: usize,
    /// The ids of the reference faces just created, so the interface can undo a
    /// wrong assignment (each removed with `DELETE /ai/faces/faces/{id}`).
    pub face_ids: Vec<i64>,
}

/// A person renamed (`PUT /api/v1/ai/faces/people/{id}`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenamePerson {
    /// The new name.
    pub name: String,
}
