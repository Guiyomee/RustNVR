//! TOML configuration, validated as a whole at startup.
//!
//! Durations are plain integers whose unit is part of the field name
//! (`_seconds`, `_millis`) so that the file is unambiguous without a
//! duration-parsing dependency.

use crate::camera::CameraId;
use crate::rtsp::{RtspTarget, RtspTargetError};
use crate::secret::Secret;
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Root of the configuration file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Where data is stored.
    #[serde(default)]
    pub storage: StorageConfig,
    /// Recording settings shared by all cameras.
    #[serde(default)]
    pub recording: RecordingConfig,
    /// Reconnection policy shared by all streams.
    #[serde(default)]
    pub reconnect: ReconnectConfig,
    /// Periodic metrics reporting.
    #[serde(default)]
    pub metrics: MetricsConfig,
    /// Web interface and HTTP API.
    #[serde(default)]
    pub web: WebConfig,
    /// Live view options.
    #[serde(default)]
    pub live: LiveConfig,
    /// RTSP republication of the cameras (disabled by default).
    #[serde(default)]
    pub restream: RestreamConfig,
    /// Motion detection (shared settings; each camera is configured in the web interface).
    #[serde(default)]
    pub motion: MotionConfig,
    /// MQTT client and Home Assistant discovery.
    #[serde(default)]
    pub mqtt: MqttConfig,
    /// Optional object recognition on event pictures (disabled by default).
    #[serde(default)]
    pub ai: AiConfig,
    /// Check for new versions on a Git forge (disabled by default).
    #[serde(default)]
    pub updates: UpdatesConfig,
    /// Addresses called on detection events (`[[webhooks]]`).
    #[serde(default)]
    pub webhooks: Vec<WebhookConfig>,
    /// Built-in MCP server for AI assistants (disabled by default).
    #[serde(default)]
    pub mcp: McpConfig,
    /// Cameras, declared as `[[cameras]]` tables (plus those added from the
    /// web interface, see [`MANAGED_CAMERAS_FILE`]).
    #[serde(default)]
    pub cameras: Vec<CameraConfig>,
    /// File holding the cameras managed from the web interface, next to the
    /// configuration file. `None` when the configuration did not come from a file.
    #[serde(skip)]
    pub managed_cameras_file: Option<PathBuf>,
    /// File holding the storage settings changed from the web interface.
    #[serde(skip)]
    pub managed_storage_file: Option<PathBuf>,
    /// File holding the MQTT settings changed from the web interface.
    #[serde(skip)]
    pub managed_mqtt_file: Option<PathBuf>,
    /// File holding the AI settings changed from the web interface.
    #[serde(skip)]
    pub managed_ai_file: Option<PathBuf>,
    /// File holding the update settings changed from the web interface.
    #[serde(skip)]
    pub managed_updates_file: Option<PathBuf>,
    /// File holding the webhooks changed from the web interface.
    #[serde(skip)]
    pub managed_webhooks_file: Option<PathBuf>,
    /// File holding the MCP settings changed from the web interface.
    #[serde(skip)]
    pub managed_mcp_file: Option<PathBuf>,
    /// File holding the general settings changed from the web interface.
    #[serde(skip)]
    pub managed_settings_file: Option<PathBuf>,
    /// The configuration file itself (`None` when it did not come from a file).
    #[serde(skip)]
    pub config_file: Option<PathBuf>,
}

/// Name of the file, next to the configuration file, holding the general
/// settings changed in the web interface; its sections replace those of the
/// configuration file.
pub const MANAGED_SETTINGS_FILE: &str = "settings.ui.toml";

/// Environment variable replacing `web.listen` (e.g. `0.0.0.0:8082`), so that
/// a container on the host network can use another port without editing
/// `config.toml`.
pub const LISTEN_ENV: &str = "RUSTNVR_WEB_LISTEN";

/// Contents of [`MANAGED_SETTINGS_FILE`].
#[derive(Debug, Clone, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedSettings {
    /// Replaces `[recording]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<RecordingConfig>,
    /// Replaces `[motion]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<MotionConfig>,
    /// Replaces `live.transcode`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_transcode: Option<bool>,
    /// Replaces `live.max_bitrate_kbps`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_max_bitrate_kbps: Option<u32>,
    /// Replaces `live.hwaccel`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_hwaccel: Option<HwAccelMode>,
    /// Replaces `[restream]`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "stored_restream"
    )]
    pub restream: Option<RestreamConfig>,
    /// Replaces `storage.low_space_percent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_space_percent: Option<u8>,
    /// Replaces `storage.default_destination`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_destination: Option<String>,
    /// Replaces `web.language`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

impl ManagedSettings {
    /// Applies these settings over a configuration.
    pub fn apply(&self, c: &mut Config) {
        if let Some(r) = &self.recording {
            c.recording = r.clone();
        }
        if let Some(m) = &self.motion {
            c.motion = m.clone();
        }
        if let Some(t) = self.live_transcode {
            c.live.transcode = t;
        }
        if let Some(b) = self.live_max_bitrate_kbps {
            c.live.max_bitrate_kbps = b;
        }
        if let Some(h) = self.live_hwaccel {
            c.live.hwaccel = h;
        }
        if let Some(r) = &self.restream {
            c.restream = r.clone();
        }
        if let Some(p) = self.low_space_percent {
            c.storage.low_space_percent = p;
        }
        if let Some(d) = &self.default_destination {
            c.storage.default_destination = d.clone();
        }
        if let Some(l) = &self.language {
            c.web.language = Some(l.clone());
        }
    }
}

/// Whether `code` names a language like the translation files do: `da`,
/// `pt-br`, `zh-hant`… (lowercase letters, an optional region or script).
pub fn valid_language_code(code: &str) -> bool {
    let (lang, rest) = match code.split_once('-') {
        Some((lang, rest)) => (lang, Some(rest)),
        None => (code, None),
    };
    (2..=3).contains(&lang.len())
        && lang.bytes().all(|b| b.is_ascii_lowercase())
        && rest.is_none_or(|r| {
            (2..=8).contains(&r.len())
                && r.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Name of the file, next to the configuration file, where cameras added from
/// the web interface are stored. It contains camera passwords: RustNVR writes
/// it readable by its owner only.
pub const MANAGED_CAMERAS_FILE: &str = "cameras.ui.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedCamerasFile {
    #[serde(default)]
    cameras: Vec<CameraConfig>,
}

/// Storage locations.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    /// Root directory of recordings on the local disk (destination
    /// [`LOCAL_DESTINATION`]). Created if missing.
    #[serde(default = "default_recordings_dir")]
    pub recordings_dir: PathBuf,
    /// Local recordings older than this many days are deleted.
    #[serde(default)]
    pub retention_days: Option<u32>,
    /// The oldest local recordings are deleted beyond this size (GB = 10^9 bytes).
    #[serde(default)]
    pub max_size_gb: Option<u32>,
    /// Free space kept on the local disk (GB), deleting the oldest recordings if needed.
    #[serde(default)]
    pub min_free_gb: Option<u32>,
    /// A destination is reported short of space above this usage (percent).
    #[serde(default = "default_low_space_percent")]
    pub low_space_percent: u8,
    /// Destination used when recording is enabled on a camera without
    /// choosing one (`local` by default). An unknown id falls back to `local`.
    #[serde(default = "default_destination_id")]
    pub default_destination: String,
    /// Other places where cameras can record, typically a NAS share mounted
    /// in Linux (SMB/CIFS or NFS), declared as `[[storage.destinations]]`
    /// (plus those added from the web interface, see [`MANAGED_STORAGE_FILE`]).
    #[serde(default)]
    pub destinations: Vec<DestinationConfig>,
    /// Database and event thumbnails, on the local disk. Default:
    /// `<recordings_dir>/.rustnvr`.
    #[serde(default)]
    pub data_dir: Option<PathBuf>,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            recordings_dir: default_recordings_dir(),
            retention_days: None,
            max_size_gb: None,
            min_free_gb: None,
            low_space_percent: default_low_space_percent(),
            default_destination: default_destination_id(),
            destinations: Vec::new(),
            data_dir: None,
        }
    }
}

fn default_low_space_percent() -> u8 {
    90
}

fn default_destination_id() -> String {
    "local".to_owned()
}

fn default_recordings_dir() -> PathBuf {
    PathBuf::from("recordings")
}

impl StorageConfig {
    /// Directory of the database and event thumbnails.
    pub fn data_dir(&self) -> PathBuf {
        self.data_dir
            .clone()
            .unwrap_or_else(|| self.recordings_dir.join(".rustnvr"))
    }

    /// Retention of the local recordings.
    pub fn local_retention(&self) -> RetentionConfig {
        RetentionConfig {
            retention_days: self.retention_days,
            max_size_gb: self.max_size_gb,
            min_free_gb: self.min_free_gb,
        }
    }
}

/// How long recordings are kept on a destination. Without any limit,
/// recordings are never deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetentionConfig {
    /// Delete segments older than this many days.
    #[serde(default)]
    pub retention_days: Option<u32>,
    /// Delete the oldest segments when recordings exceed this size (GB = 10^9 bytes).
    #[serde(default)]
    pub max_size_gb: Option<u32>,
    /// Keep at least this much free space (GB) on the filesystem, deleting
    /// the oldest segments if needed (checked every minute). Destinations only.
    #[serde(default)]
    pub min_free_gb: Option<u32>,
}

impl RetentionConfig {
    /// Invalid values, prefixed with `what`.
    pub fn problems(&self, what: &str) -> Vec<String> {
        let mut p = Vec::new();
        if self.retention_days.is_some_and(|d| d == 0 || d > 3650) {
            p.push(format!("{what}: retention_days must be between 1 and 3650"));
        }
        if self.max_size_gb == Some(0) {
            p.push(format!("{what}: max_size_gb must be at least 1"));
        }
        if self.min_free_gb == Some(0) {
            p.push(format!("{what}: min_free_gb must be at least 1"));
        }
        p
    }
}

/// Name of the file, next to the configuration file, where storage settings
/// changed from the web interface are kept (destinations and retention).
pub const MANAGED_STORAGE_FILE: &str = "storage.ui.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedStorageFile {
    /// Retention of the local disk, overriding `[storage]` of the configuration file.
    #[serde(default)]
    local: Option<RetentionConfig>,
    #[serde(default)]
    destinations: Vec<DestinationConfig>,
}

/// Identifier of the local recordings directory as a destination.
pub const LOCAL_DESTINATION: &str = "local";

/// A recording destination other than the local disk.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DestinationConfig {
    /// Identifier used by cameras (`record.destinations`), `[a-z0-9_-]`.
    pub id: String,
    /// Display name.
    #[serde(default)]
    pub name: Option<String>,
    /// Directory on the mounted share (e.g. `/mnt/nas/rustnvr`). Never created
    /// by RustNVR: it must exist on the mounted filesystem.
    pub path: PathBuf,
    /// Refuse to write unless `path` is on a mounted filesystem other than the
    /// system disk. Protects against writing into the empty mount point of an
    /// unmounted share (which would silently fill the system disk).
    #[serde(default = "default_true")]
    pub require_mount: bool,
    /// Recordings older than this many days are deleted from this destination.
    #[serde(default)]
    pub retention_days: Option<u32>,
    /// The oldest recordings are deleted beyond this size (GB = 10^9 bytes).
    #[serde(default)]
    pub max_size_gb: Option<u32>,
    /// Free space kept on the share (GB), deleting the oldest recordings if needed.
    #[serde(default)]
    pub min_free_gb: Option<u32>,
    /// Upload finished segments to S3 or SFTP. `path` is then the local outbox
    /// where they wait to be sent (deleted once sent).
    #[serde(default)]
    pub remote: Option<RemoteConfig>,
    /// True when added from the web interface ([`MANAGED_STORAGE_FILE`]).
    #[serde(skip)]
    pub managed: bool,
}

impl DestinationConfig {
    /// Retention on this destination.
    pub fn retention(&self) -> RetentionConfig {
        RetentionConfig {
            retention_days: self.retention_days,
            max_size_gb: self.max_size_gb,
            min_free_gb: self.min_free_gb,
        }
    }

    /// Problems of this destination alone (uniqueness is checked by the configuration).
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        if crate::camera::CameraId::new(self.id.as_str()).is_err() {
            p.push(format!(
                "storage destination {:?}: id must use [a-z0-9_-]",
                self.id
            ));
        }
        if self.id == LOCAL_DESTINATION {
            p.push(format!(
                "storage destination id {LOCAL_DESTINATION:?} is reserved for the local disk"
            ));
        }
        if !self.path.is_absolute() {
            p.push(format!(
                "storage destination {:?}: path must be absolute",
                self.id
            ));
        }
        p.extend(
            self.retention()
                .problems(&format!("storage destination {:?}", self.id)),
        );
        if let Some(r) = &self.remote {
            p.extend(
                r.problems()
                    .into_iter()
                    .map(|m| format!("storage destination {:?}: {m}", self.id)),
            );
        }
        p
    }
}

/// Remote storage of a destination.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RemoteConfig {
    /// S3-compatible object storage.
    S3(S3Config),
    /// SFTP server.
    Sftp(SftpConfig),
}

/// S3-compatible bucket (Amazon S3, MinIO, Backblaze B2, Wasabi…).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3Config {
    /// Endpoint URL of an S3-compatible service; absent for Amazon S3.
    #[serde(default)]
    pub endpoint: Option<String>,
    /// Region.
    #[serde(default = "default_s3_region")]
    pub region: String,
    /// Bucket.
    pub bucket: String,
    /// Key prefix.
    #[serde(default)]
    pub prefix: String,
    /// Access key identifier.
    pub access_key_id: String,
    /// Secret access key. Prefer `secret_access_key_env`.
    #[serde(default)]
    pub secret_access_key: Option<Secret>,
    /// Environment variable holding the secret access key.
    #[serde(default)]
    pub secret_access_key_env: Option<String>,
}

fn default_s3_region() -> String {
    "us-east-1".to_owned()
}

/// SFTP server.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SftpConfig {
    /// Host name or address.
    pub host: String,
    /// SSH port.
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    /// User name.
    pub username: String,
    /// Password. Prefer `password_env`, or a key.
    #[serde(default)]
    pub password: Option<Secret>,
    /// Environment variable holding the password.
    #[serde(default)]
    pub password_env: Option<String>,
    /// Private key file (OpenSSH format, not passphrase-protected).
    #[serde(default)]
    pub private_key: Option<PathBuf>,
    /// Remote directory (created if needed).
    #[serde(default)]
    pub remote_dir: String,
    /// Expected server key fingerprint (`SHA256:…`); without it, the key
    /// of the first connection is kept and required afterwards.
    #[serde(default)]
    pub host_key: Option<String>,
}

fn default_ssh_port() -> u16 {
    22
}

impl RemoteConfig {
    /// Short name: `s3` or `sftp`.
    pub fn kind(&self) -> &'static str {
        match self {
            RemoteConfig::S3(_) => "s3",
            RemoteConfig::Sftp(_) => "sftp",
        }
    }

    fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        match self {
            RemoteConfig::S3(s) => {
                if s.bucket.trim().is_empty() {
                    p.push("S3 bucket is required".to_owned());
                }
                if s.access_key_id.trim().is_empty() {
                    p.push("S3 access_key_id is required".to_owned());
                }
                if s.secret_access_key.is_some() == s.secret_access_key_env.is_some() {
                    p.push(
                        "set exactly one of S3 secret_access_key and secret_access_key_env"
                            .to_owned(),
                    );
                }
                if s.endpoint
                    .as_ref()
                    .is_some_and(|e| !(e.starts_with("https://") || e.starts_with("http://")))
                {
                    p.push("S3 endpoint must start with https:// (or http://)".to_owned());
                }
            }
            RemoteConfig::Sftp(s) => {
                if s.host.trim().is_empty() || s.username.trim().is_empty() {
                    p.push("SFTP host and username are required".to_owned());
                }
                let methods = usize::from(s.password.is_some())
                    + usize::from(s.password_env.is_some())
                    + usize::from(s.private_key.is_some());
                if methods != 1 {
                    p.push(
                        "set exactly one of SFTP password, password_env and private_key".to_owned(),
                    );
                }
                if s.host_key
                    .as_ref()
                    .is_some_and(|k| !k.starts_with("SHA256:"))
                {
                    p.push("SFTP host_key must be a SHA256:… fingerprint".to_owned());
                }
            }
        }
        p
    }
}

/// Recording settings.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct RecordingConfig {
    /// Target segment (file) duration. Segments are cut on the first key
    /// frame after this duration, so actual durations depend on the GOP length.
    pub segment_seconds: u32,
    /// Target fMP4 fragment duration: the maximum media lost on a crash.
    pub fragment_millis: u32,
    /// Capacity, in frames, of the queue between ingestion and the recorder.
    /// When full, frames are dropped for the recorder only and the current
    /// segment is closed.
    pub queue_frames: usize,
    /// A timestamp jump larger than this starts a new segment.
    pub max_timestamp_jump_seconds: u32,
    /// Delay before retrying after a write error (e.g. disk full). Doubles on
    /// consecutive failures, up to 16 times this value.
    pub retry_after_error_seconds: u32,
    /// Motion-triggered recording: video kept before each event (from the
    /// previous key frame, so up to one group of pictures more).
    pub pre_roll_seconds: u32,
    /// Motion-triggered recording: video kept after each event.
    pub post_roll_seconds: u32,
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self {
            segment_seconds: 60,
            fragment_millis: 1000,
            queue_frames: 256,
            max_timestamp_jump_seconds: 10,
            retry_after_error_seconds: 5,
            pre_roll_seconds: 5,
            post_roll_seconds: 5,
        }
    }
}

impl RecordingConfig {
    /// Every invalid value (empty when valid).
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        let mut check = |ok: bool, msg: &str| {
            if !ok {
                p.push(msg.to_owned());
            }
        };
        check(
            (5..=3600).contains(&self.segment_seconds),
            "recording.segment_seconds must be between 5 and 3600",
        );
        check(
            (100..=10_000).contains(&self.fragment_millis),
            "recording.fragment_millis must be between 100 and 10000",
        );
        check(
            u64::from(self.fragment_millis) < u64::from(self.segment_seconds) * 1000,
            "recording.fragment_millis must be shorter than recording.segment_seconds",
        );
        check(
            (8..=8192).contains(&self.queue_frames),
            "recording.queue_frames must be between 8 and 8192",
        );
        check(
            (1..=300).contains(&self.max_timestamp_jump_seconds),
            "recording.max_timestamp_jump_seconds must be between 1 and 300",
        );
        check(
            (1..=600).contains(&self.retry_after_error_seconds),
            "recording.retry_after_error_seconds must be between 1 and 600",
        );
        check(
            self.pre_roll_seconds <= 60,
            "recording.pre_roll_seconds must be at most 60",
        );
        check(
            self.post_roll_seconds <= 600,
            "recording.post_roll_seconds must be at most 600",
        );
        p
    }

    /// Segment duration.
    pub fn segment_duration(&self) -> Duration {
        Duration::from_secs(self.segment_seconds.into())
    }
    /// Fragment duration.
    pub fn fragment_duration(&self) -> Duration {
        Duration::from_millis(self.fragment_millis.into())
    }
    /// Maximum timestamp jump.
    pub fn max_timestamp_jump(&self) -> Duration {
        Duration::from_secs(self.max_timestamp_jump_seconds.into())
    }
    /// Video kept before motion events.
    pub fn pre_roll(&self) -> Duration {
        Duration::from_secs(self.pre_roll_seconds.into())
    }
    /// Video kept after motion events.
    pub fn post_roll(&self) -> Duration {
        Duration::from_secs(self.post_roll_seconds.into())
    }
    /// Initial retry delay after a write error.
    pub fn retry_after_error(&self) -> Duration {
        Duration::from_secs(self.retry_after_error_seconds.into())
    }
}

/// Exponential backoff between connection attempts.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReconnectConfig {
    /// First retry delay.
    pub initial_millis: u32,
    /// Maximum retry delay.
    pub max_seconds: u32,
    /// A session that lasted at least this long resets the backoff.
    pub stable_after_seconds: u32,
}

impl Default for ReconnectConfig {
    fn default() -> Self {
        Self {
            initial_millis: 1000,
            max_seconds: 30,
            stable_after_seconds: 30,
        }
    }
}

/// Periodic metrics reporting in the logs.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MetricsConfig {
    /// Interval between metrics log lines; 0 disables them.
    pub log_interval_seconds: u32,
}

impl Default for MetricsConfig {
    fn default() -> Self {
        Self {
            log_interval_seconds: 60,
        }
    }
}

/// Live view in the browser.
///
/// The live view forwards the camera stream unchanged when the browser can
/// decode it. Otherwise (typically H.265 in Firefox) the browser may ask for an
/// H.264 conversion made by FFmpeg: it runs only while someone watches, once
/// per camera stream whatever the number of viewers, and never touches
/// recording.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct LiveConfig {
    /// Allow on-demand H.264 conversion for browsers that cannot decode the camera codec.
    pub transcode: bool,
    /// FFmpeg executable used for conversion.
    pub ffmpeg: String,
    /// Bit rate cap of the converted stream.
    pub max_bitrate_kbps: u32,
    /// H.264 conversions (live, playback, exports) on the graphics card.
    pub hwaccel: HwAccelMode,
}

/// Use of the graphics card for the H.264 conversions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HwAccelMode {
    /// The card (VAAPI: Intel Quick Sync, AMD) when one passes a test
    /// conversion at startup; the processor otherwise.
    #[default]
    Auto,
    /// Always the processor.
    Off,
}

impl LiveConfig {
    /// Every invalid value (empty when valid).
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        if !(100..=20_000).contains(&self.max_bitrate_kbps) {
            p.push("live.max_bitrate_kbps must be between 100 and 20000".to_owned());
        }
        if self.ffmpeg.trim().is_empty() {
            p.push("live.ffmpeg must not be empty".to_owned());
        }
        p
    }
}

impl Default for LiveConfig {
    fn default() -> Self {
        Self {
            transcode: true,
            ffmpeg: "ffmpeg".to_owned(),
            max_bitrate_kbps: 2000,
            hwaccel: HwAccelMode::Auto,
        }
    }
}

/// RTSP republication: other programs (Home Assistant, Frigate, VLC…) read
/// the cameras from RustNVR (`rtsp://host:8554/<camera>`, and
/// `/<camera>/sub` for the sub stream) instead of opening their own
/// connection to them.
///
/// The frames already received are sent as they are (no conversion), as RTP
/// inside the RTSP connection. There is no authentication: for that reason
/// the default address is loopback, and listening on another address needs
/// an explicit agreement.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RestreamConfig {
    /// Serve the cameras over RTSP.
    pub enabled: bool,
    /// Listening address, e.g. `127.0.0.1:8554` or `0.0.0.0:8554`.
    pub listen: String,
    /// Most clients served at a time.
    pub max_clients: u32,
    /// Most clients served at a time from one address.
    pub max_clients_per_address: u32,
    /// Allow listening on a non-loopback address without credentials:
    /// anyone who can reach it can watch the cameras.
    pub allow_unauthenticated_remote: bool,
    /// User name asked to RTSP clients (with a password). A camera may have
    /// its own (`restream = { username = …, password = … }` on the camera).
    pub username: Option<String>,
    /// Password. Prefer `password_env`.
    pub password: Option<Secret>,
    /// Environment variable holding the password.
    pub password_env: Option<String>,
}

impl Default for RestreamConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen: "127.0.0.1:8554".to_owned(),
            max_clients: 16,
            max_clients_per_address: 8,
            allow_unauthenticated_remote: false,
            username: None,
            password: None,
            password_env: None,
        }
    }
}

/// Credentials of the RTSP republication from their three fields: both a
/// user name and a non-empty password, or neither.
fn restream_credentials(
    what: &str,
    username: Option<&str>,
    password: Option<&Secret>,
    password_env: Option<&str>,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Option<(String, Secret)>, String> {
    let password = match (password, password_env) {
        (Some(_), Some(_)) => {
            return Err(format!(
                "{what}: password and password_env are mutually exclusive"
            ));
        }
        (Some(p), None) => Some(p.clone()),
        (None, Some(var)) => Some(Secret::new(env(var).ok_or_else(|| {
            format!("{what}: password_env: environment variable {var:?} is not set")
        })?)),
        (None, None) => None,
    };
    match (username, password) {
        (None, None) => Ok(None),
        (Some(u), Some(p)) if !u.is_empty() && !p.is_empty() => {
            // The user name travels in `user:password` and in quotes.
            if u.contains([':', '"']) || u.chars().any(char::is_control) {
                return Err(format!("{what}: username must not contain : or \""));
            }
            Ok(Some((u.to_owned(), p)))
        }
        _ => Err(format!(
            "{what}: username and a non-empty password must be set together"
        )),
    }
}

impl RestreamConfig {
    /// Parsed listening address.
    pub fn listen_addr(&self) -> Result<std::net::SocketAddr, String> {
        self.listen.trim().parse().map_err(|_| {
            format!(
                "restream.listen {:?} is not an address like 127.0.0.1:8554",
                self.listen
            )
        })
    }

    /// What RTSP clients must present, or `None` without authentication.
    pub fn credentials(
        &self,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<(String, Secret)>, String> {
        restream_credentials(
            "restream",
            self.username.as_deref(),
            self.password.as_ref(),
            self.password_env.as_deref(),
            env,
        )
    }

    /// Every invalid value (empty when valid).
    pub fn problems(&self, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let mut p = Vec::new();
        if !(1..=256).contains(&self.max_clients) {
            p.push("restream.max_clients must be between 1 and 256".to_owned());
        }
        if !(1..=self.max_clients.max(1)).contains(&self.max_clients_per_address) {
            p.push(
                "restream.max_clients_per_address must be between 1 and restream.max_clients"
                    .to_owned(),
            );
        }
        let credentials = self.credentials(env).map_err(|e| p.push(e)).ok().flatten();
        match self.listen_addr() {
            Err(e) => p.push(e),
            Ok(addr)
                if self.enabled
                    && !addr.ip().is_loopback()
                    && credentials.is_none()
                    && !self.allow_unauthenticated_remote =>
            {
                p.push(format!(
                    "restream.listen {addr} is reachable from the network but RTSP clients \
                     are asked for no password: set restream.username and \
                     restream.password_env, or restream.allow_unauthenticated_remote = true \
                     to accept that anyone who can reach this address watches the cameras"
                ));
            }
            Ok(_) => {}
        }
        p
    }
}

/// What `settings.ui.toml` keeps of `[restream]`: its password too (the file
/// is readable by its owner only).
fn stored_restream<S: serde::Serializer>(
    restream: &Option<RestreamConfig>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(serde::Serialize)]
    struct Stored<'a> {
        enabled: bool,
        listen: &'a str,
        max_clients: u32,
        max_clients_per_address: u32,
        allow_unauthenticated_remote: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        username: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        password: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        password_env: Option<&'a str>,
    }
    serde::Serialize::serialize(
        &restream.as_ref().map(|r| Stored {
            enabled: r.enabled,
            listen: &r.listen,
            max_clients: r.max_clients,
            max_clients_per_address: r.max_clients_per_address,
            allow_unauthenticated_remote: r.allow_unauthenticated_remote,
            username: r.username.as_deref(),
            password: r.password.as_ref().map(Secret::expose),
            password_env: r.password_env.as_deref(),
        }),
        serializer,
    )
}

/// Credentials RTSP clients must present for one camera, instead of those
/// of `[restream]` (`restream = { username = "…", password_env = "…" }`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraRestreamConfig {
    /// User name.
    pub username: String,
    /// Password. Prefer `password_env`.
    #[serde(default)]
    pub password: Option<Secret>,
    /// Environment variable holding the password.
    #[serde(default)]
    pub password_env: Option<String>,
}

impl CameraRestreamConfig {
    /// The user name and password of this camera.
    pub fn credentials(
        &self,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<(String, Secret), String> {
        restream_credentials(
            "restream",
            Some(&self.username),
            self.password.as_ref(),
            self.password_env.as_deref(),
            env,
        )?
        .ok_or_else(|| "restream: username and a non-empty password must be set together".into())
    }
}

/// Motion detection, shared by all cameras.
///
/// Detection is enabled per camera in the web interface (it is off by
/// default). FFmpeg (`live.ffmpeg`) decodes the camera's sub stream (or main
/// stream without one) into a small grey picture analysed a few times per
/// second; recording is never touched.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct MotionConfig {
    /// Pictures analysed per second.
    pub fps: u32,
    /// Width of the analysed picture in pixels (the height keeps the aspect ratio).
    pub width: u32,
    /// An event ends after this many seconds without motion.
    pub post_seconds: u32,
    /// Longer events are split.
    pub max_event_seconds: u32,
    /// Events (and their thumbnails) older than this are deleted.
    pub events_retention_days: u32,
}

impl Default for MotionConfig {
    fn default() -> Self {
        Self {
            fps: 5,
            width: 320,
            post_seconds: 10,
            max_event_seconds: 600,
            events_retention_days: 30,
        }
    }
}

impl MotionConfig {
    /// Every invalid value (empty when valid).
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        if !(1..=15).contains(&self.fps) {
            p.push("motion.fps must be between 1 and 15".to_owned());
        }
        if !(160..=640).contains(&self.width) {
            p.push("motion.width must be between 160 and 640".to_owned());
        }
        if !(1..=300).contains(&self.post_seconds) {
            p.push("motion.post_seconds must be between 1 and 300".to_owned());
        }
        if !(30..=3600).contains(&self.max_event_seconds) {
            p.push("motion.max_event_seconds must be between 30 and 3600".to_owned());
        }
        if !(1..=3650).contains(&self.events_retention_days) {
            p.push("motion.events_retention_days must be between 1 and 3650".to_owned());
        }
        p
    }
}

/// Name of the file, next to the configuration file, holding the MQTT
/// settings entered in the web interface. When it exists it replaces `[mqtt]`
/// of the configuration file. It may contain the broker password: RustNVR
/// writes it readable by its owner only.
pub const MANAGED_MQTT_FILE: &str = "mqtt.ui.toml";

/// Name of the file, next to the configuration file, holding the AI settings
/// entered in the web interface; it replaces `[ai]` of the configuration.
pub const MANAGED_AI_FILE: &str = "ai.ui.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedAiFile {
    ai: AiConfig,
}

/// Name of the file, next to the configuration file, holding the update
/// settings entered in the web interface; it replaces `[updates]`.
pub const MANAGED_UPDATES_FILE: &str = "updates.ui.toml";

/// Name of the file, next to the configuration file, holding the MCP
/// settings entered in the web interface; it replaces `[mcp]`.
pub const MANAGED_MCP_FILE: &str = "mcp.ui.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedMcpFile {
    mcp: McpConfig,
}

/// Most tools that can be turned off one by one.
pub const MCP_MAX_DISABLED_TOOLS: usize = 64;
/// Smallest and largest side of the pictures the MCP server returns.
pub const MCP_IMAGE_PX: std::ops::RangeInclusive<u32> = 256..=1920;

/// What an MCP client may do at most, whatever its account allows.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum McpLevel {
    /// Look only: cameras, events, pictures, recordings.
    #[default]
    Read,
    /// Also act: pause, move a camera, bookmark, protect, export.
    Act,
    /// Also administer: logs, detection and recognition settings, deletions.
    Admin,
}

/// The built-in MCP server (Model Context Protocol) for AI assistants
/// (`[mcp]`, or `mcp.ui.toml`). Off by default.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    /// Answer on `/api/v1/mcp`.
    #[serde(default)]
    pub enabled: bool,
    /// Highest level of the tools offered.
    #[serde(default)]
    pub level: McpLevel,
    /// Tools turned off by name.
    #[serde(default)]
    pub disabled_tools: Vec<String>,
    /// Largest side of the pictures returned, in pixels.
    #[serde(default = "default_mcp_image_px")]
    pub max_image_px: u32,
}

fn default_mcp_image_px() -> u32 {
    1280
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            level: McpLevel::Read,
            disabled_tools: Vec::new(),
            max_image_px: default_mcp_image_px(),
        }
    }
}

impl McpConfig {
    /// What is wrong with these settings (French, for the interface).
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !MCP_IMAGE_PX.contains(&self.max_image_px) {
            out.push(format!(
                "mcp.max_image_px : de {} à {} pixels",
                MCP_IMAGE_PX.start(),
                MCP_IMAGE_PX.end()
            ));
        }
        if self.disabled_tools.len() > MCP_MAX_DISABLED_TOOLS {
            out.push(format!(
                "mcp.disabled_tools : {MCP_MAX_DISABLED_TOOLS} outils au plus"
            ));
        }
        let mut seen = HashSet::new();
        for name in &self.disabled_tools {
            let valid = !name.is_empty()
                && name.len() <= 64
                && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
            if !valid {
                out.push(format!(
                    "mcp.disabled_tools : nom d'outil invalide {name:?}"
                ));
            } else if !seen.insert(name.as_str()) {
                out.push(format!("mcp.disabled_tools : {name:?} figure deux fois"));
            }
        }
        out
    }
}

/// Name of the file, next to the configuration file, holding the automatic
/// backups chosen in the web interface ([`AutoBackupConfig`]). Read by the
/// application only: it is not a section of `config.toml`.
pub const MANAGED_BACKUP_FILE: &str = "backup.ui.toml";

/// Longest wait between two automatic backups (days).
pub const AUTO_BACKUP_MAX_DAYS: u32 = 30;
/// Most automatic backups kept.
pub const AUTO_BACKUP_MAX_KEEP: u32 = 52;

/// Automatic backups of the configuration, encrypted like the backups of
/// Paramètres → Sauvegarde, written to a storage destination.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct AutoBackupConfig {
    /// Make them.
    #[serde(default)]
    pub enabled: bool,
    /// Identifier of the storage destination written to (`local` or a
    /// share; not a remote destination, whose directory is an outbox).
    #[serde(default)]
    pub destination: String,
    /// A new backup once the last one is this many days old.
    #[serde(default = "default_auto_backup_days")]
    pub every_days: u32,
    /// Backups kept (the oldest are deleted).
    #[serde(default = "default_auto_backup_keep")]
    pub keep: u32,
    /// Passphrase they are encrypted with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<String>,
}

fn default_auto_backup_days() -> u32 {
    7
}

fn default_auto_backup_keep() -> u32 {
    4
}

impl Default for AutoBackupConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            destination: String::new(),
            every_days: default_auto_backup_days(),
            keep: default_auto_backup_keep(),
            passphrase: None,
        }
    }
}

impl AutoBackupConfig {
    /// What is wrong with these settings (French, for the interface);
    /// `min_passphrase`: shortest passphrase accepted.
    pub fn problems(&self, min_passphrase: usize) -> Vec<String> {
        let mut out = Vec::new();
        if !(1..=AUTO_BACKUP_MAX_DAYS).contains(&self.every_days) {
            out.push(format!("fréquence : de 1 à {AUTO_BACKUP_MAX_DAYS} jours"));
        }
        if !(1..=AUTO_BACKUP_MAX_KEEP).contains(&self.keep) {
            out.push(format!(
                "sauvegardes gardées : de 1 à {AUTO_BACKUP_MAX_KEEP}"
            ));
        }
        if self.enabled {
            if self.destination.is_empty() {
                out.push("choisissez où écrire les sauvegardes".to_owned());
            }
            if self
                .passphrase
                .as_deref()
                .is_none_or(|p| p.chars().count() < min_passphrase)
            {
                out.push(format!(
                    "phrase secrète : {min_passphrase} caractères au moins"
                ));
            }
        }
        out
    }
}

/// Name of the file, next to the configuration file, holding the backup
/// jobs set in the web interface (Paramètres → Sauvegarde), the passphrase
/// and the master key of the backups. Owner only.
pub const MANAGED_BACKUP_JOBS_FILE: &str = "backups.ui.toml";
/// Name of the file, next to the configuration file, holding the settings of
/// the receiver of backups (Réception des sauvegardes): whether it is
/// enabled, its folder and its origins. Owner only.
pub const MANAGED_VAULT_FILE: &str = "vault.ui.toml";
/// Name of the file, next to the configuration file, holding the online
/// services configured for rclone in the web interface (`RCLONE_CONFIG` of
/// the `rclone rcd` RustNVR runs). rclone's own format, owner only.
pub const MANAGED_RCLONE_FILE: &str = "rclone.ui.conf";
/// Longest name of an rclone service.
pub const RCLONE_REMOTE_MAX: usize = 40;

/// A name of an rclone service RustNVR accepts: letters, digits, `_`, `-`.
pub fn valid_rclone_remote(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= RCLONE_REMOTE_MAX
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A folder in an rclone service: empty (its root) or relative, plain,
/// `/`-separated.
pub fn valid_rclone_path(path: &str) -> bool {
    path.is_empty()
        || !(path.contains('\\')
            || path.contains('\0')
            || path.contains(':')
            || path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == ".."))
}

/// Longest name of a backup job.
pub const BACKUP_JOB_NAME_MAX: usize = 60;
/// Longest identifier of an origin (`[a-z0-9-]`, no `_`).
pub const ORIGIN_ID_MAX: usize = 60;
/// Longest name of an origin, shown in the interface.
pub const ORIGIN_NAME_MAX: usize = 60;
/// Largest quota of an origin, in gigabytes.
pub const ORIGIN_QUOTA_MAX: u64 = 1_000_000;
/// Longest origin retention in days.
pub const ORIGIN_KEEP_MAX: u32 = 3650;
/// Whether `id` may name an origin of the receiver: `[a-z0-9-]` (no `_`:
/// `<origin>__<camera>` names a received camera), starting with a letter or
/// a digit, and not `origins` (a route of the receiver).
pub fn valid_origin_id(id: &str) -> bool {
    id.len() <= ORIGIN_ID_MAX
        && id
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && id != "origins"
}

/// The backup jobs and what they share.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct BackupJobsConfig {
    /// Name of this installation in the destinations (`[a-z0-9_-]`): several
    /// RustNVR may share a bucket.
    #[serde(default = "default_backup_origin")]
    pub origin: String,
    /// Random identifier of this installation, written in the manifest of
    /// each destination: two RustNVR never write under the same origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    /// Passphrase wrapping the master key and sealing the configuration
    /// backups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<String>,
    /// The master key (base64), kept so that backups run unattended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_key: Option<String>,
    /// The jobs.
    #[serde(default)]
    pub jobs: Vec<BackupJob>,
}

impl Default for BackupJobsConfig {
    fn default() -> Self {
        Self {
            origin: default_backup_origin(),
            installation: None,
            passphrase: None,
            master_key: None,
            jobs: Vec::new(),
        }
    }
}

/// The settings of the receiver of backups: whether it is enabled, its
/// folder and its origins.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct VaultConfig {
    /// Receiving backups from other RustNVR.
    #[serde(default)]
    pub enabled: bool,
    /// Where received files are written (default `<data_dir>/received`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// The origins allowed to send, each with its quota and retention.
    #[serde(default)]
    pub origins: Vec<VaultOrigin>,
}

/// One origin allowed to send backups to this receiver.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct VaultOrigin {
    /// Identifier (`[a-z0-9-]`, no `_`): used in the paths of the received
    /// files and in its pairing code.
    pub id: String,
    /// Name shown in the interface.
    pub name: String,
    /// The secret once given to the sender (`rnvr1.<id>.<base64url 32 o>`);
    /// only its SHA-256 is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_hash: Option<String>,
    /// Quota in gigabytes; `None`: no quota beyond the disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_gb: Option<u64>,
    /// The receiver refuses deletions of files younger than this many days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_keep_days: Option<u32>,
    /// Files older than this many days are deleted by the receiver itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_keep_days: Option<u32>,
    /// The received videos are shown in consultation (read-only cameras).
    #[serde(default)]
    pub show: bool,
}

impl VaultConfig {
    /// What is wrong with these settings (French, for the interface).
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for o in &self.origins {
            let what = format!("origine « {} »", o.name);
            if !valid_origin_id(o.id.as_str()) {
                out.push(format!(
                    "{what} : identifiant en lettres minuscules, chiffres et - seulement"
                ));
            }
            if !seen.insert(o.id.as_str()) {
                out.push(format!("{what} : identifiant « {} » en double", o.id));
            }
            let name = o.name.trim().chars().count();
            if name == 0 || name > ORIGIN_NAME_MAX {
                out.push(format!("{what} : nom de 1 à {ORIGIN_NAME_MAX} caractères"));
            }
            if let Some(gb) = o.quota_gb
                && !(1..=ORIGIN_QUOTA_MAX).contains(&gb)
            {
                out.push(format!("{what} : quota de 1 à {ORIGIN_QUOTA_MAX} Go"));
            }
            for (days, label) in [
                (o.min_keep_days, "garde minimale"),
                (o.max_keep_days, "garde maximale"),
            ] {
                if let Some(d) = days
                    && !(1..=ORIGIN_KEEP_MAX).contains(&d)
                {
                    out.push(format!("{what} : {label} de 1 à {ORIGIN_KEEP_MAX} jours"));
                }
            }
            if let (Some(min), Some(max)) = (o.min_keep_days, o.max_keep_days)
                && min > max
            {
                out.push(format!(
                    "{what} : la garde minimale dépasse la garde maximale"
                ));
            }
        }
        out
    }
}

/// Whether `ip` is a private address: RFC 1918, 127/8, 100.64/10, ::1,
/// fc00::/7.
pub fn private_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || a == 10
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 100 && (64..=127).contains(&b))
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || v6.to_ipv4_mapped().is_some_and(|v4| private_ip(v4.into()))
        }
    }
}

/// The origin named by a pairing code `rnvr1.<origin>.<secret>`.
pub fn rustnvr_code_origin(code: &str) -> Option<&str> {
    let rest = code.trim().strip_prefix("rnvr1.")?;
    let (origin, secret) = rest.split_once('.')?;
    (valid_origin_id(origin) && secret.len() >= 40).then_some(origin)
}

/// Why `url` cannot be the address of a receiving RustNVR (French), or
/// `None`: `https://`, or `http://` to a private address (an IP literal or
/// `localhost`), without user, password, query or fragment.
pub fn rustnvr_url_problem(url: &str) -> Option<String> {
    let Ok(u) = url::Url::parse(url.trim()) else {
        return Some("adresse illisible (https://nom-ou-ip:port)".to_owned());
    };
    if !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Some("adresse sans identifiant, mot de passe ni paramètres".to_owned());
    }
    let private = match u.host() {
        Some(url::Host::Ipv4(ip)) => private_ip(ip.into()),
        Some(url::Host::Ipv6(ip)) => private_ip(ip.into()),
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => return Some("adresse sans nom de machine".to_owned()),
    };
    match u.scheme() {
        "https" => None,
        "http" if private => None,
        "http" => Some(
            "http:// seulement vers une adresse privée (réseau local) : utilisez https://"
                .to_owned(),
        ),
        _ => Some("l'adresse commence par https://".to_owned()),
    }
}

/// The host name made an identifier (`rustnvr` without one).
pub fn default_backup_origin() -> String {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let mut id: String = host
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    id = id.trim_matches('-').to_owned();
    if crate::camera::CameraId::new(id.as_str()).is_err() {
        id = "rustnvr".to_owned();
    }
    id
}

/// One backup job: what, where, when, for how long.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct BackupJob {
    /// Identifier (`[a-z0-9_-]`).
    pub id: String,
    /// Name shown.
    pub name: String,
    /// Running.
    #[serde(default)]
    pub enabled: bool,
    /// Where it writes.
    pub target: BackupTargetConfig,
    /// What it saves.
    pub contents: BackupContents,
    /// Cameras whose recordings are saved; `None`: all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cameras: Option<Vec<String>>,
    /// Only the segments overlapping an event.
    #[serde(default)]
    pub only_events: bool,
    /// As soon as files are written, or in a time window.
    pub mode: BackupMode,
    /// The window of [`BackupMode::Scheduled`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<BackupSchedule>,
    /// How long the backup keeps what the server deleted.
    pub retention: BackupRetention,
    /// Largest size of the backup (GB = 10^9 bytes), the oldest recordings
    /// deleted beyond.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size_gb: Option<u32>,
    /// Compression before sending.
    #[serde(default)]
    pub compression: Compression,
    /// Encrypted before sending (always for S3).
    #[serde(default = "default_true")]
    pub encrypt: bool,
    /// Highest upload rate (kilobytes per second).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_kbps: Option<u32>,
    /// Configuration backups kept.
    #[serde(default = "default_keep_configs")]
    pub keep_configs: u32,
    /// `None`: a configuration backup at each change; `Some(n)`: at most
    /// one every `n` days, even without change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_every_days: Option<u32>,
    /// Database copies kept.
    #[serde(default = "default_keep_databases")]
    pub keep_databases: u32,
    /// A database copy every this many hours.
    #[serde(default = "default_database_every_hours")]
    pub database_every_hours: u32,
    /// Alert after this many hours without a successful pass.
    #[serde(default = "default_alert_after_hours")]
    pub alert_after_hours: u32,
    /// A few files read back and decoded every this many days.
    #[serde(default = "default_verify_every_days")]
    pub verify_every_days: u32,
    /// Taken over from the automatic backup of the configuration
    /// (`backup.ui.toml`): writes in `.rustnvr-backups` under the old names.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
}

fn default_keep_configs() -> u32 {
    30
}

fn default_keep_databases() -> u32 {
    14
}

fn default_database_every_hours() -> u32 {
    24
}

fn default_alert_after_hours() -> u32 {
    24
}

fn default_verify_every_days() -> u32 {
    7
}

/// Where a backup job writes.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum BackupTargetConfig {
    /// A storage destination (`local` or a mounted share).
    Folder {
        /// Its identifier.
        destination: String,
    },
    /// An S3-compatible bucket.
    S3(BackupS3),
    /// Another RustNVR, by HTTPS, with an origin token.
    Rustnvr {
        /// Address of the receiver (`https://…`).
        url: String,
        /// Pairing token of an origin, sealed in the file.
        #[serde(
            default,
            serialize_with = "expose_secret",
            skip_serializing_if = "Option::is_none"
        )]
        token: Option<Secret>,
    },
    /// An online service configured for rclone (Google Drive, OneDrive…).
    Rclone {
        /// Name of the service in `rclone.ui.conf` (without `:`).
        remote: String,
        /// Folder in it (empty: its root).
        #[serde(default)]
        path: String,
    },
}

/// An S3-compatible bucket of a backup job.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct BackupS3 {
    /// Endpoint of an S3-compatible service; absent for Amazon S3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Region.
    #[serde(default = "default_s3_region")]
    pub region: String,
    /// Bucket.
    pub bucket: String,
    /// Key prefix.
    #[serde(default)]
    pub prefix: String,
    /// Access key identifier.
    pub access_key_id: String,
    /// Secret access key (sealed in the file with the program key).
    #[serde(
        default,
        serialize_with = "expose_secret",
        skip_serializing_if = "Option::is_none"
    )]
    pub secret_access_key: Option<Secret>,
}

/// Writes a secret into a file of the interface (owner only, sealed when a
/// program key is set); nowhere else.
fn expose_secret<S: serde::Serializer>(secret: &Option<Secret>, s: S) -> Result<S::Ok, S::Error> {
    match secret {
        Some(v) => s.serialize_str(v.expose()),
        None => s.serialize_none(),
    }
}

/// What a backup job saves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct BackupContents {
    /// The configuration (encrypted with the passphrase).
    #[serde(default)]
    pub config: bool,
    /// A copy of the database (events, accounts, settings).
    #[serde(default)]
    pub database: bool,
    /// The recordings.
    #[serde(default)]
    pub videos: bool,
    /// Event thumbnails and time-lapses.
    #[serde(default)]
    pub images: bool,
}

impl BackupContents {
    /// Whether nothing is chosen.
    pub fn is_empty(&self) -> bool {
        !(self.config || self.database || self.videos || self.images)
    }
}

/// When a backup job sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupMode {
    /// Each file as soon as it is finished.
    Instant,
    /// In a time window.
    Scheduled,
}

/// Days and hours a scheduled job runs (local time).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct BackupSchedule {
    /// Days, 1 = Monday … 7 = Sunday.
    pub days: Vec<u8>,
    /// From this hour (0 to 23)…
    pub start_hour: u8,
    /// … to this one; not after `start_hour`: across midnight.
    pub end_hour: u8,
}

/// How long a backup keeps what the server deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum BackupRetention {
    /// Deletes what the retention of the server deletes.
    Follow,
    /// Keeps this many days, whatever the server keeps.
    Days {
        /// Days.
        days: u32,
    },
    /// Never deletes (except beyond `max_size_gb`).
    Forever,
}

/// Compression before sending.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    /// None.
    Off,
    /// What compresses: configuration and database (not video nor JPEG,
    /// already compressed).
    #[default]
    Auto,
    /// Everything, video included (a few percent for more CPU).
    Strong,
}

impl BackupJobsConfig {
    /// What is wrong with these settings (French, for the interface);
    /// `min_passphrase`: shortest passphrase accepted.
    pub fn problems(&self, min_passphrase: usize) -> Vec<String> {
        let mut out = Vec::new();
        if crate::camera::CameraId::new(self.origin.as_str()).is_err() {
            out.push(
                "nom de l'installation : lettres minuscules, chiffres, _ et - seulement".to_owned(),
            );
        }
        let mut seen = std::collections::HashSet::new();
        let mut needs_passphrase = false;
        for j in &self.jobs {
            let what = format!("sauvegarde « {} »", j.name);
            if crate::camera::CameraId::new(j.id.as_str()).is_err() {
                out.push(format!(
                    "{what} : identifiant en lettres minuscules, chiffres, _ et -"
                ));
            }
            if !seen.insert(j.id.as_str()) {
                out.push(format!("{what} : identifiant « {} » en double", j.id));
            }
            let name = j.name.trim().chars().count();
            if name == 0 || name > BACKUP_JOB_NAME_MAX {
                out.push(format!(
                    "{what} : nom de 1 à {BACKUP_JOB_NAME_MAX} caractères"
                ));
            }
            if j.contents.is_empty() {
                out.push(format!("{what} : choisissez ce qu'elle sauvegarde"));
            }
            match (&j.mode, &j.schedule) {
                (BackupMode::Scheduled, None) => {
                    out.push(format!("{what} : choisissez les jours et les heures"));
                }
                (BackupMode::Scheduled, Some(s)) => {
                    if s.days.is_empty() || s.days.iter().any(|d| !(1..=7).contains(d)) {
                        out.push(format!(
                            "{what} : jours de 1 (lundi) à 7 (dimanche), un au moins"
                        ));
                    }
                    if s.start_hour > 23 || s.end_hour > 23 {
                        out.push(format!("{what} : heures de 0 à 23"));
                    }
                }
                (BackupMode::Instant, _) => {}
            }
            let mut range = |v: u32, lo: u32, hi: u32, label: &str| {
                if !(lo..=hi).contains(&v) {
                    out.push(format!("{what} : {label} de {lo} à {hi}"));
                }
            };
            range(j.keep_configs, 1, 365, "configurations gardées");
            range(j.keep_databases, 1, 365, "copies de la base gardées");
            range(
                j.database_every_hours,
                1,
                168,
                "copie de la base toutes les (heures)",
            );
            range(j.alert_after_hours, 1, 720, "alerte après (heures)");
            range(j.verify_every_days, 1, 30, "vérification tous les (jours)");
            if let Some(d) = j.config_every_days {
                range(d, 1, 30, "configuration tous les (jours)");
            }
            if let BackupRetention::Days { days } = j.retention {
                range(days, 1, 3650, "durée de conservation (jours)");
            }
            if let Some(gb) = j.max_size_gb {
                range(gb, 1, 1_000_000, "taille maximale (Go)");
            }
            if let Some(k) = j.max_kbps {
                range(k, 1, 10_000_000, "débit maximal (Ko/s)");
            }
            match &j.target {
                BackupTargetConfig::Folder { destination } => {
                    if destination.trim().is_empty() {
                        out.push(format!("{what} : choisissez le stockage où écrire"));
                    }
                }
                BackupTargetConfig::S3(s3) => {
                    if !j.encrypt {
                        out.push(format!(
                            "{what} : une sauvegarde chez un prestataire est toujours chiffrée"
                        ));
                    }
                    if s3.bucket.trim().is_empty() {
                        out.push(format!("{what} : nom du seau (bucket) obligatoire"));
                    }
                    if s3.access_key_id.trim().is_empty() {
                        out.push(format!(
                            "{what} : identifiant de la clé d'accès obligatoire"
                        ));
                    }
                    if s3
                        .secret_access_key
                        .as_ref()
                        .is_none_or(|k| k.expose().is_empty())
                    {
                        out.push(format!("{what} : clé secrète obligatoire"));
                    }
                    if s3
                        .endpoint
                        .as_deref()
                        .is_some_and(|e| !(e.starts_with("https://") || e.starts_with("http://")))
                    {
                        out.push(format!(
                            "{what} : l'adresse du service commence par https://"
                        ));
                    }
                }
                BackupTargetConfig::Rustnvr { url, token } => {
                    if !j.encrypt {
                        out.push(format!(
                            "{what} : vers un autre RustNVR, la configuration et la base sont toujours chiffrées"
                        ));
                    }
                    if let Some(p) = rustnvr_url_problem(url) {
                        out.push(format!("{what} : {p}"));
                    }
                    if token.as_ref().is_none_or(|t| t.expose().trim().is_empty()) {
                        out.push(format!("{what} : code de l'origine obligatoire"));
                    } else if token
                        .as_ref()
                        .is_some_and(|t| rustnvr_code_origin(t.expose()).is_none())
                    {
                        out.push(format!("{what} : code de l'origine mal recopié (rnvr1.…)"));
                    }
                }
                BackupTargetConfig::Rclone { remote, path } => {
                    if !j.encrypt {
                        out.push(format!(
                            "{what} : une sauvegarde vers un service en ligne est toujours chiffrée"
                        ));
                    }
                    if !valid_rclone_remote(remote) {
                        out.push(format!(
                            "{what} : choisissez le service en ligne (lettres, chiffres, _ et -)"
                        ));
                    }
                    if !valid_rclone_path(path) {
                        out.push(format!(
                            "{what} : dossier du service refusé (relatif, sans « .. » ni « : »)"
                        ));
                    }
                }
            }
            if j.enabled && (j.encrypt || j.contents.config) {
                needs_passphrase = true;
            }
        }
        if needs_passphrase
            && self
                .passphrase
                .as_deref()
                .is_none_or(|p| p.chars().count() < min_passphrase)
        {
            out.push(format!(
                "phrase secrète : {min_passphrase} caractères au moins"
            ));
        }
        out
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedUpdatesFile {
    updates: UpdatesConfig,
}

/// Name of the file, next to the configuration file, holding the webhooks
/// entered in the web interface; it replaces `[[webhooks]]`. Readable by its
/// owner only (addresses often carry a token).
pub const MANAGED_WEBHOOKS_FILE: &str = "webhooks.ui.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedWebhooksFile {
    #[serde(default)]
    webhooks: Vec<WebhookConfig>,
}

/// What a webhook is called for.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, serde::Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum WebhookEvent {
    /// Motion detected: sent once the picture of the event is taken.
    Motion,
    /// Objects recognized (optional AI), with the boxes drawn.
    Objects,
    /// The event ended.
    End,
    /// A crossing line was crossed (with the object seen at the line, for
    /// lines limited to objects).
    Crossing,
    /// A recording destination became unusable (share not mounted, not
    /// writable…) or usable again. Not limited by cameras nor objects.
    Storage,
    /// A backup job went into alert (no successful backup for too long,
    /// deletions blocked, cannot start) or back to normal. Not limited by
    /// cameras nor objects.
    Backup,
    /// A camera has sent no picture for a minute (offline), or is back
    /// after that. Limited by cameras, not by objects.
    Camera,
    /// The recording of a camera failed (disk full, write error…), then a
    /// segment of it was written again. Limited by cameras, not by objects.
    Recording,
    /// Object recognition failed several times in a row (provider not
    /// answering, model unreadable), then worked again. Not limited by
    /// cameras nor objects.
    Ai,
    /// The video clip of an ended event is ready (`[mqtt.clips]`), with its
    /// address. JSON webhooks only (Discord, ntfy and Telegram send their
    /// own clip, whose message is the one chosen for this kind). Limited by
    /// cameras and objects.
    Clip,
    /// A video of a time-lapse rule is ready, with its address. JSON
    /// webhooks only. Limited by cameras, not by objects.
    Timelapse,
    /// The vision model described an event (`ai.vision`): its sentence,
    /// with the picture the model was given. Limited by cameras and
    /// objects.
    Description,
    /// A face was recognized during an event (live face recognition, issue
    /// #47): a known person, or an unknown face. Limited by cameras, not by
    /// objects. Honours the camera's « Notifications » switch.
    Face,
}

fn default_webhook_events() -> Vec<WebhookEvent> {
    vec![WebhookEvent::Motion, WebhookEvent::Objects]
}

/// Longest custom title or text of a webhook message (characters).
pub const WEBHOOK_TEMPLATE_CHARS: usize = 500;
/// Longest wait between two notifications of a camera (minutes: a day).
pub const WEBHOOK_COOLDOWN_MAX: u32 = 1440;

/// The message of a webhook for one kind of call, in place of the default
/// one (Discord, ntfy, Telegram; RustNVR's JSON never changes).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookMessage {
    /// Title, with variables such as `{camera}`; absent or blank: the
    /// default title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Text under the title, with variables; absent or blank: the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// ntfy priority, 1 (min) to 5 (max); absent: high for a failure,
    /// ntfy's default otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Telegram: delivered without a sound.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

/// Where the calls of a webhook go, and in which form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookKind {
    /// RustNVR's JSON (n8n, Node-RED, Home Assistant, scripts…).
    Json,
    /// A Discord message (an embed, the picture attached).
    Discord,
    /// A ntfy notification: `url` is the topic (`https://ntfy.sh/topic`),
    /// `token` an optional access token.
    Ntfy,
    /// A Telegram message from a bot (`token`) to a chat (`chat_id`).
    Telegram,
}

/// An address called (HTTP POST) on detection events.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookConfig {
    /// Name shown in the interface.
    pub name: String,
    /// `http://` or `https://` address (may carry a token: never logged);
    /// unused for Telegram.
    #[serde(default)]
    pub url: String,
    /// Form of the calls. Absent (files written before it existed): Discord
    /// for a Discord address, RustNVR's JSON otherwise; see [`Self::kind`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<WebhookKind>,
    /// ntfy: access token (optional); Telegram: token of the bot. A secret:
    /// never logged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Telegram: the chat the bot writes to (a person, a group or a
    /// channel: a number, or `@channel`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    /// Calls are made.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Cameras concerned (identifiers); empty: all.
    #[serde(default)]
    pub cameras: Vec<String>,
    /// Only events with one of these objects (labels); empty: every event.
    /// With objects, « motion » calls are skipped, and crossings count only
    /// when one of these objects was seen at the line.
    #[serde(default)]
    pub objects: Vec<String>,
    /// What the webhook is called for.
    #[serde(default = "default_webhook_events")]
    pub events: Vec<WebhookEvent>,
    /// The JPEG picture is sent too (base64 in the JSON).
    #[serde(default = "default_true")]
    pub image: bool,
    /// Messages chosen per kind of call (the others keep the default).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub messages: BTreeMap<WebhookEvent, WebhookMessage>,
    /// At most one event, and one line crossing, called per camera every
    /// this many minutes; 0: no limit. Failures (storage, camera,
    /// recording) always go through.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cooldown_minutes: u32,
    /// When detections are called (motion, objects, crossings); empty: all
    /// the time. Failures (storage, camera, recording) always go through.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule: Vec<crate::schedule::TimeRange>,
    /// Discord, ntfy, Telegram: a short video of each event called is sent
    /// too, once its recording is finished (about a minute later).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip: bool,
    /// With `clip`: the video alone, without the messages before it (motion,
    /// objects, end of the event). An event whose video cannot be made or
    /// sent is still told, by its message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip_only: bool,
    /// Journeys between cameras: the first camera of a journey is called as
    /// usual, the next ones are not, and one message sums the journey up at
    /// its end (with its video when `clip`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub journeys: bool,
}

impl WebhookConfig {
    /// Form of the calls (see [`WebhookKind`]).
    pub fn kind(&self) -> WebhookKind {
        self.kind.unwrap_or(if self.is_discord() {
            WebhookKind::Discord
        } else {
            WebhookKind::Json
        })
    }

    /// The same webhook with its form written out (for the interface).
    pub fn with_kind(mut self) -> Self {
        self.kind = Some(self.kind());
        self
    }

    /// Configuration errors.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let what = format!("webhook {:?}", self.name);
        out.extend(crate::schedule::problems(&self.schedule, &what));
        if self.name.trim().is_empty() {
            out.push("webhook : nom manquant".to_owned());
        }
        let kind = self.kind();
        let address = (self.url.starts_with("http://") || self.url.starts_with("https://"))
            && self.url.len() >= 10;
        match kind {
            WebhookKind::Telegram => {
                let token = self.token.as_deref().unwrap_or_default();
                // « 123456789:AA… » as given by @BotFather.
                let token_ok = token.split_once(':').is_some_and(|(id, key)| {
                    !id.is_empty()
                        && id.chars().all(|c| c.is_ascii_digit())
                        && key.len() >= 20
                        && key
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                });
                if !token_ok {
                    out.push(format!(
                        "{what} : jeton du bot Telegram attendu (123456789:AA…, donné par @BotFather)"
                    ));
                }
                let chat = self.chat_id.as_deref().unwrap_or_default();
                let chat_ok = chat
                    .strip_prefix('-')
                    .unwrap_or(chat)
                    .parse::<u64>()
                    .is_ok()
                    || chat.strip_prefix('@').is_some_and(|n| {
                        n.len() >= 4 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    });
                if !chat_ok {
                    out.push(format!(
                        "{what} : identifiant de conversation Telegram attendu (un nombre, ou @canal)"
                    ));
                }
            }
            _ if !address => out.push(format!("{what} : adresse http:// ou https:// attendue")),
            WebhookKind::Discord if !self.is_discord() => out.push(format!(
                "{what} : adresse de webhook Discord attendue (https://discord.com/api/webhooks/…)"
            )),
            WebhookKind::Ntfy
                if self
                    .token
                    .as_deref()
                    .is_some_and(|t| t.chars().any(|c| c.is_whitespace() || c.is_control())) =>
            {
                out.push(format!("{what} : jeton ntfy sans espace attendu"));
            }
            _ => {}
        }
        if self.events.is_empty() {
            out.push(format!("{what} : choisissez au moins un type d'appel"));
        }
        if self.cooldown_minutes > WEBHOOK_COOLDOWN_MAX {
            out.push(format!(
                "{what} : {WEBHOOK_COOLDOWN_MAX} minutes au plus entre deux notifications"
            ));
        }
        for m in self.messages.values() {
            let long = [&m.title, &m.text]
                .into_iter()
                .flatten()
                .any(|t| t.chars().count() > WEBHOOK_TEMPLATE_CHARS);
            if long {
                out.push(format!(
                    "{what} : {WEBHOOK_TEMPLATE_CHARS} caractères au plus par titre ou texte"
                ));
            }
            if m.priority.is_some_and(|p| !(1..=5).contains(&p)) {
                out.push(format!("{what} : priorité ntfy de 1 à 5"));
            }
        }
        out
    }

    /// The webhook without its secrets, for a reader who may not change it
    /// (read-only API token): the address keeps its scheme and host only,
    /// the token is replaced by `•••`, and the kind is stated.
    pub fn masked(&self) -> Self {
        let url = match self.url.split_once("://") {
            _ if self.url.is_empty() => String::new(),
            Some((scheme, _)) => format!("{scheme}://{}/•••", self.host()),
            None => "•••".to_owned(),
        };
        Self {
            url,
            kind: Some(self.kind()),
            token: self.token.as_ref().map(|_| "•••".to_owned()),
            ..self.clone()
        }
    }

    /// Host of the address, for logs (never the path nor the query).
    pub fn host(&self) -> &str {
        // Telegram is never guessed from the address (`kind()` reads it).
        if self.kind == Some(WebhookKind::Telegram) {
            return "api.telegram.org";
        }
        let rest = self.url.split_once("://").map_or(&*self.url, |(_, r)| r);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        authority.rsplit('@').next().unwrap_or_default()
    }

    /// The address is a Discord webhook: calls are then sent as Discord
    /// messages (an embed, the picture attached) unless another form is
    /// chosen, RustNVR's JSON being refused by Discord.
    pub fn is_discord(&self) -> bool {
        let host = self.host().to_ascii_lowercase();
        let host = host.split(':').next().unwrap_or_default();
        let path = self
            .url
            .split_once("://")
            .map_or("", |(_, r)| r.find('/').map_or("", |i| &r[i..]));
        matches!(
            host,
            "discord.com" | "discordapp.com" | "ptb.discord.com" | "canary.discord.com"
        ) && path.starts_with("/api/webhooks/")
    }
}

/// Repository whose releases are checked when no other one is set.
pub const OFFICIAL_REPOSITORY: &str = "https://github.com/Guiyomee/RustNVR";

/// Check for new versions (`[updates]`): the latest release published on the
/// repository is compared with the running version. Nothing is installed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct UpdatesConfig {
    /// Check at all (on by default: one request to the repository at startup
    /// then every 12 hours).
    pub check: bool,
    /// Web address of the repository (Gitea, Forgejo or GitHub), e.g.
    /// `https://gitea.example.org/owner/RustNVR`. None: the official one
    /// ([`OFFICIAL_REPOSITORY`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// Environment variable holding an access token, for a private repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_env: Option<String>,
}

impl Default for UpdatesConfig {
    fn default() -> Self {
        Self {
            check: true,
            repository: None,
            token_env: None,
        }
    }
}

impl UpdatesConfig {
    /// The repository checked, or `None` when the check is off.
    pub fn watched(&self) -> Option<&str> {
        self.check
            .then(|| self.repository.as_deref().unwrap_or(OFFICIAL_REPOSITORY))
    }

    /// Configuration errors.
    pub fn problems(&self) -> Vec<String> {
        match &self.repository {
            Some(r) => latest_release_api(r)
                .err()
                .map(|e| format!("updates.repository: {e}"))
                .into_iter()
                .collect(),
            None => Vec::new(),
        }
    }
}

/// API address of the latest release of the repository at `repository`
/// (`https://host[/prefix]/owner/name`): GitHub's API for github.com, the
/// Gitea / Forgejo API (`/api/v1`) otherwise.
pub fn latest_release_api(repository: &str) -> Result<String, String> {
    let r = repository.trim().trim_end_matches('/');
    let (scheme, rest) = r
        .split_once("://")
        .filter(|(s, _)| matches!(*s, "http" | "https"))
        .ok_or("adresse http:// ou https:// attendue")?;
    let (host, path) = rest
        .split_once('/')
        .ok_or("propriétaire et dépôt manquants")?;
    if host.is_empty() || host.contains('@') {
        return Err(
            "adresse sans identifiant ni mot de passe attendue (token_env pour un jeton)".into(),
        );
    }
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let [prefix @ .., owner, name] = segments.as_slice() else {
        return Err("propriétaire et dépôt manquants (…/propriétaire/dépôt)".into());
    };
    let name = name.trim_end_matches(".git");
    if [*owner, name]
        .iter()
        .any(|s| s.is_empty() || s.contains(['?', '#', ' ']))
    {
        return Err("propriétaire ou dépôt invalide".into());
    }
    Ok(if host.eq_ignore_ascii_case("github.com") {
        format!("https://api.github.com/repos/{owner}/{name}/releases/latest")
    } else {
        let prefix: String = prefix.iter().map(|p| format!("/{p}")).collect();
        format!("{scheme}://{host}{prefix}/api/v1/repos/{owner}/{name}/releases/latest")
    })
}

/// Whether version `candidate` (`v0.2.0`, `0.2.0-rc1`…) is newer than
/// `current`. Unreadable versions are never newer.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    fn parse(v: &str) -> Option<([u64; 3], bool)> {
        let v = v.trim().trim_start_matches(['v', 'V']);
        let (numbers, pre) = match v.split_once(['-', '+']) {
            Some((n, rest)) => (n, v.as_bytes()[n.len()] == b'-' && !rest.is_empty()),
            None => (v, false),
        };
        let mut parts = numbers.split('.').map(|p| p.parse::<u64>());
        let triple = [
            parts.next()?.ok()?,
            parts.next().unwrap_or(Ok(0)).ok()?,
            parts.next().unwrap_or(Ok(0)).ok()?,
        ];
        parts.next().is_none().then_some((triple, pre))
    }
    match (parse(candidate), parse(current)) {
        // Same numbers: a final version is newer than its pre-releases.
        (Some((a, a_pre)), Some((b, b_pre))) => a > b || (a == b && b_pre && !a_pre),
        _ => false,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedMqttFile {
    mqtt: MqttConfig,
}

/// MQTT client, with Home Assistant MQTT discovery.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MqttConfig {
    /// Connect to the broker.
    pub enabled: bool,
    /// Broker host name or address.
    pub host: String,
    /// Broker port (1883 without TLS, usually 8883 with TLS).
    pub port: u16,
    /// Encrypt the connection (TLS). The broker certificate is checked
    /// against `ca_file`, or the system certificate authorities.
    pub tls: bool,
    /// PEM file of the certificate authority of the broker (self-signed setups).
    pub ca_file: Option<PathBuf>,
    /// User name, if the broker requires authentication.
    pub username: Option<String>,
    /// Password. Prefer `password_env`.
    pub password: Option<Secret>,
    /// Environment variable holding the password.
    pub password_env: Option<String>,
    /// MQTT client identifier (unique per broker).
    pub client_id: String,
    /// Root of RustNVR topics, e.g. `rustnvr/<camera>/motion`.
    pub topic_prefix: String,
    /// Publish Home Assistant discovery messages.
    pub discovery: bool,
    /// Home Assistant discovery prefix.
    pub discovery_prefix: String,
    /// Video clips of the ended events, for Home Assistant and the JSON
    /// webhooks.
    pub clips: EventClipConfig,
}

/// Height choices of an event clip (lines); `0` keeps the camera's.
pub const EVENT_CLIP_HEIGHTS: [u32; 5] = [0, 360, 480, 720, 1080];

/// Video clips of the ended events (`[mqtt.clips]`): an H.264 MP4 file made
/// from the recordings once an event ends, given to Home Assistant (MQTT
/// `clip` topic) and to the JSON webhooks (`clip` call) by an address that
/// needs no account, hard to guess, deleted after `retention_days`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct EventClipConfig {
    /// Make a clip of each ended event.
    pub enabled: bool,
    /// Seconds kept before the start of the event (0 to 30).
    pub before_s: u32,
    /// Seconds kept after its end (0 to 60).
    pub after_s: u32,
    /// Longest clip, seconds (5 to 300): a longer event is cut.
    pub max_s: u32,
    /// Height of the picture, lines (one of [`EVENT_CLIP_HEIGHTS`]; `0`:
    /// the camera's).
    pub height: u32,
    /// Largest clip, MB (1 to 500): a larger one is not kept.
    pub max_mb: u32,
    /// Days a clip is kept (1 to 90).
    pub retention_days: u32,
    /// Address of RustNVR as Home Assistant reaches it
    /// (`http://192.168.1.20:8080`); without it, the clip address is a path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
}

impl Default for EventClipConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            before_s: 3,
            after_s: 3,
            max_s: 30,
            height: 720,
            max_mb: 25,
            retention_days: 7,
            base_url: None,
        }
    }
}

impl EventClipConfig {
    /// Every problem of these settings.
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        if self.before_s > 30 {
            p.push("mqtt.clips.before_s must be 0 to 30".to_owned());
        }
        if self.after_s > 60 {
            p.push("mqtt.clips.after_s must be 0 to 60".to_owned());
        }
        if !(5..=300).contains(&self.max_s) {
            p.push("mqtt.clips.max_s must be 5 to 300".to_owned());
        }
        if !EVENT_CLIP_HEIGHTS.contains(&self.height) {
            p.push("mqtt.clips.height must be 0, 360, 480, 720 or 1080".to_owned());
        }
        if !(1..=500).contains(&self.max_mb) {
            p.push("mqtt.clips.max_mb must be 1 to 500".to_owned());
        }
        if !(1..=90).contains(&self.retention_days) {
            p.push("mqtt.clips.retention_days must be 1 to 90".to_owned());
        }
        if let Some(url) = &self.base_url
            && !valid_base_url(url)
        {
            p.push(
                "mqtt.clips.base_url must be an http:// or https:// address without user, query nor spaces"
                    .to_owned(),
            );
        }
        p
    }

    /// The address of the clip served at `path` (`/api/v1/clips/…`).
    pub fn url(&self, path: &str) -> String {
        match &self.base_url {
            Some(base) => format!("{}{path}", base.trim_end_matches('/')),
            None => path.to_owned(),
        }
    }
}

/// An `http(s)://host[:port][/path]` address, without user, query, fragment
/// nor spaces.
fn valid_base_url(url: &str) -> bool {
    url.strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .is_some_and(|rest| {
            !rest.is_empty()
                && !rest.starts_with('/')
                && url.len() <= 200
                && !rest.contains(['?', '#', ' ', '@', '"', '\''])
                && !rest.chars().any(char::is_control)
        })
}

impl Default for MqttConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "localhost".to_owned(),
            port: 1883,
            tls: false,
            ca_file: None,
            username: None,
            password: None,
            password_env: None,
            client_id: "rustnvr".to_owned(),
            topic_prefix: "rustnvr".to_owned(),
            discovery: true,
            discovery_prefix: "homeassistant".to_owned(),
            clips: EventClipConfig::default(),
        }
    }
}

/// True for a topic prefix usable as the start of a topic name.
fn valid_topic_prefix(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 128
        && !p.starts_with('/')
        && !p.ends_with('/')
        && !p.contains(['#', '+', '\0'])
}

impl MqttConfig {
    /// Broker password, from `password` or `password_env`.
    pub fn resolve_password(
        &self,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Secret>, String> {
        match (&self.password, &self.password_env) {
            (Some(_), Some(_)) => {
                Err("mqtt.password and mqtt.password_env are mutually exclusive".into())
            }
            (Some(p), None) => Ok(Some(p.clone()).filter(|p| !p.is_empty())),
            (None, Some(var)) => env(var).map(|v| Some(Secret::new(v))).ok_or_else(|| {
                format!("mqtt.password_env: environment variable {var:?} is not set")
            }),
            (None, None) => Ok(None),
        }
    }

    /// Every problem of these settings (none when disabled, except syntax
    /// and the clips, also used by the webhooks).
    pub fn problems(&self, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let mut p = self.clips.problems();
        if !self.enabled {
            return p;
        }
        if self.host.trim().is_empty() {
            p.push("mqtt.host must not be empty".to_owned());
        }
        if self.port == 0 {
            p.push("mqtt.port must not be 0".to_owned());
        }
        if self.ca_file.is_some() && !self.tls {
            p.push("mqtt.ca_file requires mqtt.tls = true".to_owned());
        }
        if self.client_id.trim().is_empty() || self.client_id.len() > 64 {
            p.push("mqtt.client_id must have 1 to 64 characters".to_owned());
        }
        if !valid_topic_prefix(&self.topic_prefix) {
            p.push(
                "mqtt.topic_prefix must be a topic without wildcards nor leading/trailing '/'"
                    .to_owned(),
            );
        }
        if self.discovery && !valid_topic_prefix(&self.discovery_prefix) {
            p.push(
                "mqtt.discovery_prefix must be a topic without wildcards nor leading/trailing '/'"
                    .to_owned(),
            );
        }
        match self.resolve_password(env) {
            Err(e) => p.push(e),
            Ok(Some(_)) if self.username.as_deref().is_none_or(str::is_empty) => {
                p.push("mqtt: a password requires mqtt.username".to_owned());
            }
            Ok(_) => {}
        }
        p
    }
}

/// Optional object recognition ("AI") on event pictures. Disabled by
/// default: RustNVR ships no model; a provider must be configured.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct AiConfig {
    /// Recognition service; `None` (default) disables recognition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<AiProviderConfig>,
    /// Objects below this confidence (0..1) are ignored.
    pub min_score: f32,
    /// Labels to keep (e.g. `["person", "car"]`); empty keeps all.
    pub labels: Vec<String>,
    /// Maximum duration of one analysis.
    pub timeout_seconds: u64,
    /// Pictures analysed at the start of an event: the first one 1 s after
    /// the start, then one every `interval_seconds` while the event lasts
    /// and nothing is recognized (then `watch_seconds`).
    pub max_pictures: u32,
    /// Seconds between two analysed pictures of an event.
    pub interval_seconds: u64,
    /// Once `max_pictures` were analysed without anything recognized, one
    /// more picture every `watch_seconds` while the event lasts: rain, wind
    /// or headlights can keep a motion going for minutes, and someone
    /// passing meanwhile must still be seen. 0: no more pictures.
    pub watch_seconds: u64,
    /// Keep every analysed picture, with what was found, in the default
    /// destination (`.captures`), to replay the recognition on them later.
    /// Deleted with the recordings (`retention_days`).
    pub keep_pictures: bool,
    /// Read the license plate of the vehicles recognized (car, truck, bus,
    /// motorcycle) on a picture of the main stream, with the two built-in
    /// plate models (downloaded in Paramètres → Intelligence artificielle,
    /// run in process whatever the recognition service).
    pub plates: bool,
    /// When what moves is small and none of the objects recognized on the
    /// whole picture covers it, look again at a square around it taken from
    /// the main stream (a cat across a garden is a dozen pixels once the
    /// whole picture is shrunk for the model). One more analysis per
    /// picture in that case.
    pub zoom: bool,
    /// A higher confidence at night (insects, headlights, rain in the
    /// infrared light fool the models more often).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub night: Option<AiNight>,
    /// Plates known by their owner (« Voiture de Paul »): a plate read equal
    /// to one of them carries its name (`DetectedObject::plate_owner`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub known_plates: Vec<KnownPlate>,
    /// A vision language model that looks at the best picture of an event
    /// (`[ai.vision]`): a sentence describing it, and a second opinion on
    /// the persons recognized. Used by the cameras that ask for it
    /// (`MotionSettings::vision`). `None` (default): off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vision: Option<VisionConfig>,
    /// Recognize enrolled faces live on event pictures with the built-in face
    /// recognition (`[ai.faces]`): when a person is recognized, an event is
    /// labelled with the matched name. Needs the YuNet and SFace models
    /// (downloaded in Paramètres → Intelligence artificielle) and at least one
    /// enrolled person. `false` (default): off (biometric, opt-in).
    pub faces: bool,
}

/// Who runs the vision language model of [`VisionConfig`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VisionProvider {
    /// Ollama (`POST <url>/api/chat`), usually on the local network.
    #[default]
    Ollama,
    /// A service with the chat completions API of OpenAI
    /// (`POST <url>/chat/completions`): OpenAI, Mistral, OpenRouter,
    /// LM Studio, vLLM, LocalAI…
    Openai,
    /// Claude, through the Messages API of Anthropic.
    Anthropic,
}

impl VisionProvider {
    /// Name, for logs and the interface.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
        }
    }

    /// Address used when `url` is not set; `None`: the one of the SDK.
    pub fn default_url(self) -> Option<&'static str> {
        match self {
            Self::Ollama => Some("http://127.0.0.1:11434"),
            Self::Openai => Some("https://api.openai.com/v1"),
            Self::Anthropic => None,
        }
    }
}

/// The vision language model (`[ai.vision]`).
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct VisionConfig {
    /// Who runs the model.
    #[serde(default)]
    pub provider: VisionProvider,
    /// Base address of the service; empty: the provider's usual one
    /// ([`VisionProvider::default_url`]). Mistral:
    /// `https://api.mistral.ai/v1` with `provider = "openai"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Model name, as the service knows it (`qwen2.5vl:7b`,
    /// `gpt-4.1-mini`, `pixtral-12b-latest`, `claude-opus-5-5`…).
    pub model: String,
    /// API key. Never serialized: neither the API nor a plain dump shows it;
    /// `ai_store` writes it to `ai.ui.toml` itself (encrypted with the
    /// secret key, if any). Prefer `api_key_env`.
    #[serde(default, skip_serializing)]
    pub api_key: Option<Secret>,
    /// Environment variable holding the API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    /// Longest wait for one answer.
    #[serde(default = "default_vision_timeout")]
    pub timeout_seconds: u64,
    /// What the description must say, replacing the default one sentence
    /// about who or what is there and what they do (the answer format and
    /// the language are added by RustNVR).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Most pictures sent in one hour, all cameras together (a paid service
    /// bills each one); beyond, events go on without description nor
    /// second opinion. 0: no limit.
    #[serde(default = "default_vision_per_hour")]
    pub max_per_hour: u32,
    /// Ollama only: minutes the model stays loaded after an answer (loading
    /// it takes tens of seconds; loaded, it answers in a few). 0: Ollama's
    /// own default (5 minutes).
    #[serde(default = "default_vision_keep_alive")]
    pub keep_alive_minutes: u32,
}

fn default_vision_timeout() -> u64 {
    30
}

fn default_vision_per_hour() -> u32 {
    60
}

fn default_vision_keep_alive() -> u32 {
    30
}

/// Longest custom vision prompt, in characters.
pub const MAX_VISION_PROMPT: usize = 2000;

/// Recommended prefix for an object-recognition `api_key_env` name entered
/// through the API. A namespaced name cannot collide with a server variable,
/// so it is always accepted; the API layer uses [`ai_key_env_format_ok`] to
/// recognize it. Configuration files are trusted and are not held to this.
pub const AI_KEY_ENV_PREFIX: &str = "RUSTNVR_AI_";

/// Environment variables the server uses for its own secrets. They must never
/// be read on behalf of a name supplied through the API, whatever the field,
/// so that no server secret can be sent to a caller-supplied address.
const RESERVED_SECRET_ENV: [&str; 3] = [
    crate::sealed::KEY_ENV,
    crate::sealed::KEY_FILE_ENV,
    // Token the MCP bridge reads (see `rustnvr-app` `main.rs`).
    "RUSTNVR_TOKEN",
];

/// Whether `name` is one of the server's own secret variables
/// ([`RESERVED_SECRET_ENV`]), which the API must never resolve.
pub fn is_reserved_secret_env(name: &str) -> bool {
    RESERVED_SECRET_ENV
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name.trim()))
}

/// Whether `name` is a well-formed object-recognition key variable: it begins
/// with [`AI_KEY_ENV_PREFIX`] and uses only upper-case letters, digits and
/// `_`. Such a name is safe to accept from the API because it cannot name a
/// server variable; other names are accepted only when they match the stored
/// configuration (handled by the API layer).
pub fn ai_key_env_format_ok(name: &str) -> bool {
    let name = name.trim();
    name.len() > AI_KEY_ENV_PREFIX.len()
        && name.starts_with(AI_KEY_ENV_PREFIX)
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

impl VisionConfig {
    /// Address of the service: `url`, else the provider's usual one.
    pub fn base_url(&self) -> Option<String> {
        self.url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(|u| u.trim_end_matches('/').to_owned())
            .or_else(|| self.provider.default_url().map(str::to_owned))
    }

    /// Longest wait for one answer.
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds)
    }

    /// The API key, from `api_key` or `api_key_env` (`None`: none).
    pub fn resolve_api_key(
        &self,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Secret>, String> {
        match (&self.api_key, &self.api_key_env) {
            (Some(k), Some(_)) if !k.is_empty() => {
                Err("ai.vision.api_key and ai.vision.api_key_env are mutually exclusive".into())
            }
            (_, Some(var)) => env(var).map(|v| Some(Secret::new(v))).ok_or_else(|| {
                format!("ai.vision.api_key_env: environment variable {var:?} is not set")
            }),
            (Some(k), None) => Ok(Some(k.clone()).filter(|k| !k.is_empty())),
            (None, None) => Ok(None),
        }
    }

    /// Every problem of these settings.
    pub fn problems(&self, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let mut p = Vec::new();
        let model = self.model.trim();
        if model.is_empty() || model.chars().count() > 200 || model.chars().any(char::is_control) {
            p.push("ai.vision.model must have 1 to 200 characters".to_owned());
        }
        if let Some(url) = self.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            match url::Url::parse(url) {
                Ok(u) if !u.username().is_empty() || u.password().is_some() => {
                    p.push("ai.vision.url must not contain credentials (use api_key)".to_owned())
                }
                Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => {}
                _ => p.push("ai.vision.url must be an http(s) URL".to_owned()),
            }
        }
        // A missing key is not a problem here: the interface never sends
        // the stored one back (it is kept); building the model says it.
        if let Err(e) = self.resolve_api_key(&env) {
            p.push(e);
        }
        if !(1..=300).contains(&self.timeout_seconds) {
            p.push("ai.vision.timeout_seconds must be between 1 and 300".to_owned());
        }
        if self
            .prompt
            .as_deref()
            .is_some_and(|t| t.chars().count() > MAX_VISION_PROMPT)
        {
            p.push(format!(
                "ai.vision.prompt: {MAX_VISION_PROMPT} characters at most"
            ));
        }
        if self.max_per_hour > 10_000 {
            p.push("ai.vision.max_per_hour must be 10000 at most".to_owned());
        }
        if self.keep_alive_minutes > 1440 {
            p.push("ai.vision.keep_alive_minutes must be 1440 (one day) at most".to_owned());
        }
        p
    }
}

/// A license plate known by its owner (`[[ai.known_plates]]`).
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct KnownPlate {
    /// The plate (`AB-123-CD`: separators and case do not matter).
    pub plate: String,
    /// Who it belongs to, as shown (« Paul », « Livreur »).
    pub name: String,
}

/// Most known plates.
pub const MAX_KNOWN_PLATES: usize = 500;

/// `plate` as plates are read: capital letters and digits only.
pub fn plate_key(plate: &str) -> String {
    plate
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// The night of the recognition: objects need `min_score`. The night is
/// from `from` to `to` (local time of the server, `HH:MM`, across midnight
/// when `from` is later), or, with `when = "night_vision"`, while the camera
/// films in night vision (measured on its picture; the hours still apply
/// while that is not known yet).
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct AiNight {
    /// Confidence needed at night (0..1).
    pub min_score: f32,
    /// What makes the night: the hours, or the camera's night vision.
    #[serde(default)]
    pub when: AiNightWhen,
    /// Start of the night.
    #[serde(default = "default_night_from")]
    pub from: String,
    /// End of the night.
    #[serde(default = "default_night_to")]
    pub to: String,
}

/// What makes the night of the recognition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AiNightWhen {
    /// From `from` to `to`, the same for every camera.
    #[default]
    Hours,
    /// While the camera films in night vision (black and white picture).
    NightVision,
}

fn default_night_from() -> String {
    "20:00".to_owned()
}

fn default_night_to() -> String {
    "07:00".to_owned()
}

/// Minutes since midnight of `HH:MM`.
pub fn minute_of_day(hhmm: &str) -> Option<u16> {
    let (h, m) = hhmm.trim().split_once(':')?;
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60 && hhmm.trim().len() == 5).then_some(h * 60 + m)
}

impl AiNight {
    /// Whether it is night for a camera at minute `now` of the day
    /// (0..1440), given its night vision when known.
    pub fn is_night(&self, now: u16, night_vision: Option<bool>) -> bool {
        match (self.when, night_vision) {
            (AiNightWhen::NightVision, Some(night)) => night,
            _ => self.contains(now),
        }
    }

    /// Whether minute `now` of the day (0..1440) is in the night hours.
    pub fn contains(&self, now: u16) -> bool {
        match (minute_of_day(&self.from), minute_of_day(&self.to)) {
            (Some(from), Some(to)) if from <= to => (from..to).contains(&now),
            (Some(from), Some(to)) => now >= from || now < to,
            _ => false,
        }
    }
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: None,
            min_score: 0.5,
            labels: Vec::new(),
            timeout_seconds: 10,
            max_pictures: 5,
            interval_seconds: 3,
            watch_seconds: 30,
            keep_pictures: false,
            plates: false,
            zoom: true,
            night: None,
            known_plates: Vec::new(),
            vision: None,
            faces: false,
        }
    }
}

/// An object recognition service.
#[derive(Debug, Clone, PartialEq, Deserialize, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AiProviderConfig {
    /// HTTP API of DeepStack / CodeProject.AI Server
    /// (`POST <url>/v1/vision/detection`), run separately.
    DeepstackHttp {
        /// Base URL, e.g. `http://127.0.0.1:32168`.
        url: String,
        /// Environment variable holding an API key, sent as `api_key`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        api_key_env: Option<String>,
    },
    /// Built-in recognition: a YOLOX ONNX model run inside RustNVR (needs
    /// the `onnx` build feature, on by default).
    Onnx {
        /// Path of the model file, e.g. `/var/lib/rustnvr/yolox_nano.onnx`.
        model: PathBuf,
        /// What computes: `auto` (default: the Intel graphics chip through
        /// OpenVINO once it is downloaded in Paramètres → Intelligence
        /// artificielle and the chip answers, else the processor) or `cpu`
        /// (the processor only).
        #[serde(default, skip_serializing_if = "OnnxDevice::is_auto")]
        device: OnnxDevice,
    },
    /// Built-in recognition on a Google Coral (Edge TPU): an SSD model
    /// compiled for it (`*_edgetpu.tflite`), run by TensorFlow Lite with
    /// libedgetpu (needs the `edgetpu` build feature, on by default).
    Edgetpu {
        /// Path of the model file, e.g.
        /// `/var/lib/rustnvr/models/ssdlite_mobiledet_coco_qat_postprocess_edgetpu.tflite`.
        model: PathBuf,
        /// Which Edge TPU: `usb`, `usb:0`, `pci`, `pci:0`; none: the first
        /// found. `cpu`: TensorFlow Lite on the processor, without the Coral
        /// (the model without `_edgetpu`, to compare).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
    },
}

/// Whether `device` is a valid `ai.provider.device` of `edgetpu`.
fn edgetpu_device_ok(device: &str) -> bool {
    let (bus, index) = match device.split_once(':') {
        Some((bus, index)) => (bus, Some(index)),
        None => (device, None),
    };
    device == "cpu"
        || (matches!(bus, "usb" | "pci") && index.is_none_or(|i| i.parse::<u8>().is_ok()))
}

/// What runs the built-in recognition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnnxDevice {
    /// The best that answers: the graphics chip of an Intel processor
    /// (OpenVINO) when it is ready, else the processor.
    #[default]
    #[serde(alias = "intel_gpu")]
    Auto,
    /// The processor only (ONNX Runtime, else tract), for instance to leave
    /// the chip to the video conversions.
    Cpu,
}

impl OnnxDevice {
    /// Whether this is the default, `auto`.
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
}

impl AiConfig {
    /// Analysis timeout.
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds)
    }

    /// Every problem of these settings.
    pub fn problems(&self, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let mut p = Vec::new();
        if self.known_plates.len() > MAX_KNOWN_PLATES {
            p.push(format!(
                "ai.known_plates: {MAX_KNOWN_PLATES} plates at most"
            ));
        }
        let mut seen = std::collections::HashSet::new();
        for k in &self.known_plates {
            let key = plate_key(&k.plate);
            if !(2..=16).contains(&key.len()) {
                p.push(format!(
                    "ai.known_plates: plate {:?} must have 2 to 16 letters or digits",
                    k.plate
                ));
            } else if !seen.insert(key) {
                p.push(format!(
                    "ai.known_plates: plate {:?} is listed twice",
                    k.plate
                ));
            }
            let name = k.name.trim();
            if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
                p.push(format!(
                    "ai.known_plates: the name of {:?} must have 1 to 64 characters",
                    k.plate
                ));
            }
        }
        if !(0.0..=1.0).contains(&self.min_score) {
            p.push("ai.min_score must be between 0 and 1".to_owned());
        }
        if let Some(vision) = &self.vision {
            p.extend(vision.problems(&env));
        }
        if let Some(night) = &self.night {
            if !(0.0..=1.0).contains(&night.min_score) {
                p.push("ai.night.min_score must be between 0 and 1".to_owned());
            }
            for (name, value) in [("from", &night.from), ("to", &night.to)] {
                if minute_of_day(value).is_none() {
                    p.push(format!("ai.night.{name} must be a time like 20:00"));
                }
            }
            if night.from == night.to {
                p.push("ai.night: from and to must differ".to_owned());
            }
        }
        if !(1..=120).contains(&self.timeout_seconds) {
            p.push("ai.timeout_seconds must be between 1 and 120".to_owned());
        }
        if !(1..=20).contains(&self.max_pictures) {
            p.push("ai.max_pictures must be between 1 and 20".to_owned());
        }
        if !(1..=60).contains(&self.interval_seconds) {
            p.push("ai.interval_seconds must be between 1 and 60".to_owned());
        }
        if self.watch_seconds != 0 && !(10..=600).contains(&self.watch_seconds) {
            p.push("ai.watch_seconds must be 0 (off) or between 10 and 600".to_owned());
        }
        if self.labels.iter().any(|l| l.trim().is_empty()) {
            p.push("ai.labels must not contain empty labels".to_owned());
        }
        match &self.provider {
            None => {}
            Some(AiProviderConfig::Onnx { model, .. }) => {
                if !model.is_file() {
                    p.push(format!(
                        "ai.provider.model: no model file at {}",
                        model.display()
                    ));
                }
            }
            Some(AiProviderConfig::Edgetpu { model, device }) => {
                if !model.is_file() {
                    p.push(format!(
                        "ai.provider.model: no model file at {}",
                        model.display()
                    ));
                }
                if let Some(d) = device.as_deref().map(str::trim).filter(|d| !d.is_empty())
                    && !edgetpu_device_ok(d)
                {
                    p.push(format!(
                        "ai.provider.device {d:?}: expected usb, usb:0, pci, pci:0 or cpu"
                    ));
                }
            }
            Some(AiProviderConfig::DeepstackHttp { url, api_key_env }) => {
                match url::Url::parse(url) {
                    Ok(u) if !u.username().is_empty() || u.password().is_some() => p.push(
                        "ai.provider.url must not contain credentials (use api_key_env)".to_owned(),
                    ),
                    Ok(u) if matches!(u.scheme(), "http" | "https") && u.host().is_some() => {}
                    _ => p.push("ai.provider.url must be an http(s) URL".to_owned()),
                }
                if let Some(var) = api_key_env
                    && env(var).is_none()
                {
                    p.push(format!(
                        "ai.provider.api_key_env: environment variable {var:?} is not set"
                    ));
                }
            }
        }
        p
    }
}

/// Web interface and HTTP API.
///
/// Authentication is HTTP Basic, which only protects credentials on the wire
/// when combined with TLS (a reverse proxy, until built-in TLS exists). For
/// that reason the default address is loopback, and listening on another
/// address without authentication is refused unless explicitly allowed.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WebConfig {
    /// Serve the interface and the API.
    pub enabled: bool,
    /// Listening address, e.g. `127.0.0.1:8080` or `0.0.0.0:8080`.
    pub listen: String,
    /// Directory containing the built frontend (`index.html`).
    pub static_dir: PathBuf,
    /// User name for Basic authentication. Without it, access is unauthenticated.
    pub username: Option<String>,
    /// Password. Prefer `password_env`.
    pub password: Option<Secret>,
    /// Environment variable holding the password.
    pub password_env: Option<String>,
    /// Allow listening on a non-loopback address without authentication.
    pub allow_unauthenticated_remote: bool,
    /// HTTPS certificate (PEM, full chain).
    pub tls_cert: Option<PathBuf>,
    /// HTTPS private key (PEM).
    pub tls_key: Option<PathBuf>,
    /// Serve HTTPS with a self-signed certificate generated in the data
    /// directory (browsers warn until it is accepted).
    pub tls_self_signed: bool,
    /// More names or addresses for the self-signed certificate (VPN
    /// address, DNS name…), besides localhost, the host name and this
    /// machine's network address.
    pub tls_names: Vec<String>,
    /// Addresses (or networks, `192.168.1.0/24`) of the reverse proxies in
    /// front of the interface. For requests coming from them, the client is
    /// the one they name in `X-Forwarded-For`: failed logins then lock that
    /// client out, not everyone behind the proxy. That header is ignored
    /// from any other address (a client could name anyone).
    pub trusted_proxies: Vec<String>,
    /// Language of RustNVR itself (`fr`, `en`, `da`…, a translation file of
    /// the interface): names of the Home Assistant entities, and the
    /// language of a browser that has not chosen one. `None`: not chosen,
    /// Home Assistant names in French, each browser in its own language.
    pub language: Option<String>,
}

/// The address, or network, of a trusted reverse proxy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustedProxy {
    network: std::net::IpAddr,
    prefix: u8,
}

impl TrustedProxy {
    /// Parses `192.168.1.5`, `192.168.1.0/24`, `fd00::1` or `fd00::/8`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = || format!("{text:?} is neither an address nor a network like 192.168.1.0/24");
        let (address, prefix) = match text.trim().split_once('/') {
            Some((a, p)) => (a, Some(p.parse::<u8>().map_err(|_| bad())?)),
            None => (text.trim(), None),
        };
        let network = address
            .parse::<std::net::IpAddr>()
            .map_err(|_| bad())?
            .to_canonical();
        let bits = if network.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(bits);
        // A whole address family would trust the header from anyone.
        if prefix == 0 || prefix > bits {
            return Err(bad());
        }
        Ok(Self { network, prefix })
    }

    /// Whether `address` is this proxy (or in this network).
    pub fn contains(&self, address: std::net::IpAddr) -> bool {
        use std::net::IpAddr::{V4, V6};
        match (self.network, address.to_canonical()) {
            (V4(n), V4(a)) => (u32::from(n) ^ u32::from(a)) >> (32 - u32::from(self.prefix)) == 0,
            (V6(n), V6(a)) => {
                (u128::from(n) ^ u128::from(a)) >> (128 - u32::from(self.prefix)) == 0
            }
            _ => false,
        }
    }
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            listen: "127.0.0.1:8080".to_owned(),
            static_dir: PathBuf::from("web/dist"),
            username: None,
            password: None,
            password_env: None,
            allow_unauthenticated_remote: false,
            tls_cert: None,
            tls_key: None,
            tls_self_signed: false,
            tls_names: Vec::new(),
            trusted_proxies: Vec::new(),
            language: None,
        }
    }
}

impl WebConfig {
    /// Parsed listening address.
    pub fn listen_addr(&self) -> Result<std::net::SocketAddr, String> {
        self.listen.parse().map_err(|_| {
            format!(
                "web.listen {:?} is not an address like 127.0.0.1:8080",
                self.listen
            )
        })
    }

    /// The reverse proxies whose `X-Forwarded-For` is believed.
    pub fn proxies(&self) -> Result<Vec<TrustedProxy>, String> {
        self.trusted_proxies
            .iter()
            .map(|p| TrustedProxy::parse(p).map_err(|e| format!("web.trusted_proxies: {e}")))
            .collect()
    }

    /// Credentials for Basic authentication, or `None` if authentication is disabled.
    pub fn resolve_auth(
        &self,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<(String, Secret)>, String> {
        let password = match (&self.password, &self.password_env) {
            (Some(_), Some(_)) => {
                return Err("web.password and web.password_env are mutually exclusive".into());
            }
            (Some(p), None) => Some(p.clone()),
            (None, Some(var)) => Some(Secret::new(env(var).ok_or_else(|| {
                format!("web.password_env: environment variable {var:?} is not set")
            })?)),
            (None, None) => None,
        };
        match (&self.username, password) {
            (Some(u), Some(p)) if !u.is_empty() && !p.is_empty() => Ok(Some((u.clone(), p))),
            (None, None) => Ok(None),
            _ => Err("web.username and a non-empty web password must be set together".into()),
        }
    }

    fn problems(&self, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        let mut problems = Vec::new();
        if self.tls_cert.is_some() != self.tls_key.is_some() {
            problems.push("web.tls_cert and web.tls_key must be set together".to_owned());
        }
        if self.tls_self_signed && self.tls_cert.is_some() {
            problems.push("web.tls_self_signed and web.tls_cert are mutually exclusive".to_owned());
        }
        if let Some(bad) = self.tls_names.iter().find(|n| {
            n.trim().is_empty()
                || n.contains(['/', ' ', ':']) && n.parse::<std::net::IpAddr>().is_err()
        }) {
            problems.push(format!(
                "web.tls_names: {bad:?} is neither a host name nor an IP address"
            ));
        }
        if let Err(e) = self.proxies() {
            problems.push(e);
        }
        if let Some(bad) = self.language.as_ref().filter(|l| !valid_language_code(l)) {
            problems.push(format!(
                "web.language {bad:?} is not a language code like fr, en or pt-br"
            ));
        }
        let auth = self
            .resolve_auth(env)
            .map_err(|e| problems.push(e))
            .ok()
            .flatten();
        match self.listen_addr() {
            Err(e) => problems.push(e),
            Ok(addr)
                if !addr.ip().is_loopback()
                    && auth.is_none()
                    && !self.allow_unauthenticated_remote =>
            {
                problems.push(format!(
                    "web.listen {addr} is reachable from the network but no authentication is \
                     configured: set web.username and web.password_env, or set \
                     web.allow_unauthenticated_remote = true to accept the risk"
                ));
            }
            Ok(_) => {}
        }
        problems
    }
}

/// One camera.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraConfig {
    /// Stable identifier, used in paths and topics.
    pub id: CameraId,
    /// Human-readable name.
    #[serde(default)]
    pub name: Option<String>,
    /// Disabled cameras are validated but not connected.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Main (full resolution) stream, recorded. Left out (empty) for a USB
    /// camera.
    #[serde(default)]
    pub main: StreamConfig,
    /// Optional low resolution stream, reserved for detection (not connected yet).
    #[serde(default)]
    pub sub: Option<StreamConfig>,
    /// A USB webcam instead of an RTSP stream (`main` left out).
    #[serde(default)]
    pub usb: Option<UsbConfig>,
    /// Recording options for this camera.
    #[serde(default)]
    pub record: CameraRecordConfig,
    /// ONVIF device service, for moving a motorised camera (PTZ).
    #[serde(default)]
    pub onvif: Option<OnvifConfig>,
    /// Credentials of the RTSP republication for this camera, instead of
    /// those of `[restream]`.
    #[serde(default)]
    pub restream: Option<CameraRestreamConfig>,
    /// True for cameras stored in [`MANAGED_CAMERAS_FILE`] (editable from the
    /// web interface); false for cameras declared in the configuration file.
    #[serde(skip)]
    pub managed: bool,
}

/// ONVIF device service of a camera (`onvif = { port = 80 }`): pan, tilt,
/// zoom and presets of a motorised camera.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnvifConfig {
    /// Port of the device service, on the host of the main stream (80;
    /// Reolink 8000, Tapo 2020…).
    #[serde(default = "default_onvif_port")]
    pub port: u16,
    /// Whole address of the device service, when it is not
    /// `http://<host>:<port>/onvif/device_service`.
    #[serde(default)]
    pub url: Option<String>,
    /// ONVIF user, when not the one of the main stream.
    #[serde(default)]
    pub username: Option<String>,
    /// Its password. Prefer `password_env`.
    #[serde(default)]
    pub password: Option<Secret>,
    /// Environment variable holding its password.
    #[serde(default)]
    pub password_env: Option<String>,
}

fn default_onvif_port() -> u16 {
    80
}

/// Where and as whom to reach the ONVIF service of a camera.
#[derive(Debug, Clone)]
pub struct OnvifTarget {
    /// Device service (`http://192.168.1.20/onvif/device_service`).
    pub device_url: String,
    /// User name and password, if any.
    pub credentials: Option<(String, Secret)>,
}

impl CameraConfig {
    /// The ONVIF service of the camera (`None` when not configured): its
    /// address on the host of the main stream, with the ONVIF credentials or
    /// else those of the main stream.
    pub fn onvif_target(
        &self,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<OnvifTarget>, String> {
        let Some(onvif) = &self.onvif else {
            return Ok(None);
        };
        let main = self.main.resolve_with(&env)?;
        let device_url = match &onvif.url {
            Some(u) => u.clone(),
            None => {
                let host = main.url().host_str().ok_or("main stream without host")?;
                let host = if host.contains(':') && !host.starts_with('[') {
                    format!("[{host}]")
                } else {
                    host.to_owned()
                };
                match onvif.port {
                    80 => format!("http://{host}/onvif/device_service"),
                    p => format!("http://{host}:{p}/onvif/device_service"),
                }
            }
        };
        let password = match (&onvif.password, &onvif.password_env) {
            (Some(_), Some(_)) => {
                return Err("`password` and `password_env` are mutually exclusive".into());
            }
            (Some(p), None) => Some(p.clone()),
            (None, Some(var)) => {
                Some(Secret::new(env(var).ok_or_else(|| {
                    format!("environment variable {var:?} is not set")
                })?))
            }
            (None, None) => None,
        };
        let credentials = match (&onvif.username, password) {
            (Some(user), password) => Some((
                user.clone(),
                password.unwrap_or_else(|| Secret::new(String::new())),
            )),
            (None, Some(_)) => return Err("`password` without `username`".into()),
            (None, None) => main
                .credentials()
                .map(|c| (c.username.clone(), c.password.clone())),
        };
        Ok(Some(OnvifTarget {
            device_url,
            credentials,
        }))
    }

    /// Problems of this camera alone (identifier uniqueness is checked by
    /// [`Config::validate_with`]). Environment variables are only required
    /// for enabled cameras, which are the ones that connect.
    pub fn problems(&self, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
        let id = self.id.as_str();
        let mut problems = Vec::new();
        if self.name.as_ref().is_some_and(|n| n.chars().count() > 128) {
            problems.push(format!("camera {id:?}: name longer than 128 characters"));
        }
        if let Some(usb) = &self.usb {
            let prefix = format!("camera {id:?} usb");
            problems.extend(usb.problems().into_iter().map(|p| format!("{prefix}: {p}")));
            if !self.main.url.is_empty() || self.sub.is_some() || self.onvif.is_some() {
                problems.push(format!(
                    "{prefix}: a USB camera has no main, sub nor onvif (RTSP) settings"
                ));
            }
            return problems;
        }
        if self.main.url.is_empty() {
            problems.push(format!(
                "camera {id:?}: main = {{ url = \"rtsp://…\" }} (or usb = {{ device = \"/dev/video0\" }}) is required"
            ));
            return problems;
        }
        let streams =
            std::iter::once(("main", &self.main)).chain(self.sub.as_ref().map(|s| ("sub", s)));
        for (role, s) in streams {
            let prefix = format!("camera {id:?} {role} stream");
            if !(1..=120).contains(&s.connect_timeout_seconds) {
                problems.push(format!(
                    "{prefix}: connect_timeout_seconds must be between 1 and 120"
                ));
            }
            if !(1..=300).contains(&s.stall_timeout_seconds) {
                problems.push(format!(
                    "{prefix}: stall_timeout_seconds must be between 1 and 300"
                ));
            }
            let env_lookup = |name: &str| {
                if self.enabled {
                    env(name)
                } else {
                    Some(String::new())
                }
            };
            if let Err(e) = s.resolve_with(env_lookup) {
                problems.push(format!("{prefix}: {e}"));
            }
        }
        if let Some(restream) = &self.restream {
            let env_lookup = |name: &str| {
                if self.enabled {
                    env(name)
                } else {
                    Some("-".to_owned())
                }
            };
            if let Err(e) = restream.credentials(env_lookup) {
                problems.push(format!("camera {id:?} {e}"));
            }
        }
        if let Some(onvif) = &self.onvif {
            let prefix = format!("camera {id:?} onvif");
            if onvif.port == 0 {
                problems.push(format!("{prefix}: port must be between 1 and 65535"));
            }
            if let Some(u) = &onvif.url
                && !(u.starts_with("http://") || u.starts_with("https://"))
            {
                problems.push(format!("{prefix}: url must start with http:// or https://"));
            }
            let env_lookup = |name: &str| {
                if self.enabled {
                    env(name)
                } else {
                    Some(String::new())
                }
            };
            // The main stream's own problems are listed above.
            if self.main.resolve_with(env_lookup).is_ok()
                && let Err(e) = self.onvif_target(env_lookup)
            {
                problems.push(format!("{prefix}: {e}"));
            }
        }
        problems
    }
}

/// Per-camera recording options.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CameraRecordConfig {
    /// Recording of the main stream.
    pub enabled: bool,
    /// Record all the time, or only around motion events.
    pub mode: RecordMode,
    /// Where to record: [`LOCAL_DESTINATION`] and/or ids of
    /// `[[storage.destinations]]`. Each destination gets its own copy, written
    /// directly. A camera recording only to remote destinations falls back
    /// to the local disk while they are unavailable.
    pub destinations: Vec<String>,
    /// Recordings of this camera older than this many days are deleted (on
    /// every destination), in addition to the destination's own retention.
    pub retention_days: Option<u32>,
    /// The oldest recordings of this camera are deleted beyond this size
    /// (GB = 10^9 bytes), on each destination.
    pub max_size_gb: Option<u32>,
    /// Record the sound of the camera with the video, when it sends AAC
    /// audio (on by default).
    pub audio: bool,
}

impl Default for CameraRecordConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: RecordMode::Continuous,
            destinations: vec![LOCAL_DESTINATION.to_owned()],
            retention_days: None,
            max_size_gb: None,
            audio: true,
        }
    }
}

impl CameraRecordConfig {
    /// Retention limits of this camera.
    pub fn retention(&self) -> RetentionConfig {
        RetentionConfig {
            retention_days: self.retention_days,
            max_size_gb: self.max_size_gb,
            min_free_gb: None,
        }
    }
}

/// When a camera records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordMode {
    /// All the time.
    #[default]
    Continuous,
    /// Only during motion events, plus `recording.pre_roll_seconds` before
    /// and `recording.post_roll_seconds` after. Needs motion detection
    /// enabled for the camera.
    Motion,
}

impl RecordMode {
    /// Name used in files and the API.
    pub fn as_str(self) -> &'static str {
        match self {
            RecordMode::Continuous => "continuous",
            RecordMode::Motion => "motion",
        }
    }
}

/// RTP transport requested from the camera.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RtspTransport {
    /// RTP interleaved in the RTSP TCP connection (default, most reliable).
    #[default]
    Tcp,
    /// RTP over UDP. Experimental in the RTSP client: no reordering, LAN only.
    Udp,
}

/// One RTSP stream of a camera.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamConfig {
    /// `rtsp://` URL. Credentials may be embedded but dedicated fields are preferred.
    pub url: String,
    /// User name.
    #[serde(default)]
    pub username: Option<String>,
    /// Password. Prefer `password_env` to keep it out of the file.
    #[serde(default)]
    pub password: Option<Secret>,
    /// Name of an environment variable holding the password.
    #[serde(default)]
    pub password_env: Option<String>,
    /// RTP transport.
    #[serde(default)]
    pub transport: RtspTransport,
    /// Timeout of each of the DESCRIBE, SETUP and PLAY steps.
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout_seconds: u32,
    /// The connection is considered dead after this long without a frame.
    #[serde(default = "default_stall_timeout")]
    pub stall_timeout_seconds: u32,
}

impl std::fmt::Debug for StreamConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The raw URL may contain credentials or tokens: never print it.
        f.debug_struct("StreamConfig")
            .field("url", &"<redacted>")
            .field("username", &self.username.as_ref().map(|_| "<set>"))
            .field("password", &self.password)
            .field("password_env", &self.password_env)
            .field("transport", &self.transport)
            .field("connect_timeout_seconds", &self.connect_timeout_seconds)
            .field("stall_timeout_seconds", &self.stall_timeout_seconds)
            .finish()
    }
}

/// The main stream of a USB camera: no URL (never connected in RTSP).
impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            username: None,
            password: None,
            password_env: None,
            transport: RtspTransport::default(),
            connect_timeout_seconds: default_connect_timeout(),
            stall_timeout_seconds: default_stall_timeout(),
        }
    }
}

/// A USB webcam (V4L2) read through FFmpeg (`usb = { device = "/dev/video0" }`
/// instead of `main`). Its pictures are encoded to H.264 by FFmpeg, on the
/// graphics card when one is in use for conversions (`live.hwaccel`), or
/// copied when the webcam sends H.264 itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct UsbConfig {
    /// Video device: `/dev/video0`, or a name that does not change when
    /// plugged elsewhere, `/dev/v4l/by-id/usb-…-video-index0`.
    pub device: String,
    /// Format asked to the webcam: `mjpeg`, `yuyv422`… or `h264` (copied,
    /// nothing encoded); absent: the webcam's default.
    #[serde(default)]
    pub input_format: Option<String>,
    /// Picture size asked to the webcam (both or neither).
    #[serde(default)]
    pub width: Option<u32>,
    /// Picture size asked to the webcam (both or neither).
    #[serde(default)]
    pub height: Option<u32>,
    /// Pictures per second asked to the webcam.
    #[serde(default)]
    pub framerate: Option<u32>,
    /// Bit rate of the H.264 encoded by RustNVR, in kbit/s.
    #[serde(default = "default_usb_bitrate")]
    pub bitrate_kbps: u32,
}

fn default_usb_bitrate() -> u32 {
    2000
}

/// Formats a webcam may be asked for (FFmpeg's names, `-input_format`).
pub const USB_INPUT_FORMATS: [&str; 6] = ["mjpeg", "yuyv422", "h264", "nv12", "yuv420p", "rgb24"];

impl UsbConfig {
    /// Problems of these settings.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !self.device.starts_with("/dev/") || self.device.contains("..") {
            problems.push("device must be a path under /dev (/dev/video0)".to_owned());
        }
        if let Some(f) = &self.input_format
            && !USB_INPUT_FORMATS.contains(&f.as_str())
        {
            problems.push(format!(
                "input_format must be one of {}",
                USB_INPUT_FORMATS.join(", ")
            ));
        }
        match (self.width, self.height) {
            (Some(w), Some(h)) if (16..=7680).contains(&w) && (16..=4320).contains(&h) => {}
            (None, None) => {}
            _ => problems.push("width and height go together (16 to 7680 × 4320)".to_owned()),
        }
        if self.framerate.is_some_and(|f| !(1..=120).contains(&f)) {
            problems.push("framerate must be between 1 and 120".to_owned());
        }
        if !(100..=50_000).contains(&self.bitrate_kbps) {
            problems.push("bitrate_kbps must be between 100 and 50000".to_owned());
        }
        problems
    }

    /// Whether the webcam's own H.264 is recorded as is.
    pub fn copies_h264(&self) -> bool {
        self.input_format.as_deref() == Some("h264")
    }
}

fn default_true() -> bool {
    true
}
fn default_connect_timeout() -> u32 {
    10
}
fn default_stall_timeout() -> u32 {
    10
}

impl StreamConfig {
    /// Connection timeout per RTSP step.
    pub fn connect_timeout(&self) -> Duration {
        Duration::from_secs(self.connect_timeout_seconds.into())
    }

    /// Stall timeout.
    pub fn stall_timeout(&self) -> Duration {
        Duration::from_secs(self.stall_timeout_seconds.into())
    }

    /// Builds the RTSP target, reading `password_env` from the process environment.
    pub fn resolve(&self) -> Result<RtspTarget, String> {
        self.resolve_with(|name| std::env::var(name).ok())
    }

    /// Builds the RTSP target, looking environment variables up with `env`.
    pub fn resolve_with(&self, env: impl Fn(&str) -> Option<String>) -> Result<RtspTarget, String> {
        let password = match (&self.password, &self.password_env) {
            (Some(_), Some(_)) => {
                return Err("`password` and `password_env` are mutually exclusive".into());
            }
            (Some(p), None) => Some(p.clone()),
            (None, Some(var)) => match env(var) {
                Some(p) => Some(Secret::new(p)),
                None => return Err(format!("environment variable {var:?} is not set")),
            },
            (None, None) => None,
        };
        RtspTarget::parse(&self.url, self.username.as_deref(), password)
            .map_err(|e: RtspTargetError| e.to_string())
    }
}

/// Configuration loading or validation failure.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("cannot read configuration file {path}: {source}")]
    Read {
        /// Path of the file.
        path: PathBuf,
        /// Underlying error.
        source: std::io::Error,
    },
    /// The file is not valid TOML or does not match the schema.
    #[error("invalid configuration file (line {line}): {message}")]
    Parse {
        /// 1-based line of the error, 0 if unknown.
        line: usize,
        /// Parser message (without the source excerpt, which could contain a secret).
        message: String,
    },
    /// The file parsed but some values are invalid. All problems are listed.
    #[error("invalid configuration:\n  - {}", .0.join("\n  - "))]
    Invalid(Vec<String>),
}

fn parse_toml<T: serde::de::DeserializeOwned>(
    text: &str,
    file: Option<&str>,
) -> Result<T, ConfigError> {
    toml::from_str(text).map_err(|e| ConfigError::Parse {
        line: e
            .span()
            .map(|s| text[..s.start.min(text.len())].lines().count().max(1))
            .unwrap_or(0),
        message: match file {
            Some(f) => format!("{f}: {}", e.message()),
            None => e.message().to_owned(),
        },
    })
}

impl Config {
    /// Reads, parses and validates a configuration file, together with the
    /// cameras managed from the web interface ([`MANAGED_CAMERAS_FILE`] in the
    /// same directory, if it exists).
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        Self::load_with_env(path, |name| std::env::var(name).ok())
    }

    /// [`Self::load`] with a custom environment lookup.
    pub fn load_with_env(
        path: &Path,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, ConfigError> {
        let read = |p: &Path| {
            std::fs::read_to_string(p).map_err(|source| ConfigError::Read {
                path: p.to_owned(),
                source,
            })
        };
        // The files written by the interface may hold encrypted passwords.
        let read_managed = |p: &Path, name: &str| -> Result<String, ConfigError> {
            crate::sealed::open_text(&read(p)?, crate::sealed::current())
                .map_err(|m| ConfigError::Invalid(vec![format!("{name} : {m}")]))
        };
        let text = read(path)?;
        let mut config: Config = parse_toml(&text, None)?;
        // A container stack sets the listening address without editing
        // config.toml; checked with the rest below.
        if let Some(listen) = env(LISTEN_ENV)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
        {
            config.web.listen = listen;
        }
        let managed_path = path.with_file_name(MANAGED_CAMERAS_FILE);
        if managed_path.is_file() {
            let managed: ManagedCamerasFile = parse_toml(
                &read_managed(&managed_path, MANAGED_CAMERAS_FILE)?,
                Some(MANAGED_CAMERAS_FILE),
            )?;
            config
                .cameras
                .extend(managed.cameras.into_iter().map(|mut c| {
                    c.managed = true;
                    c
                }));
        }
        config.managed_cameras_file = Some(managed_path);
        config.config_file = Some(path.to_owned());
        let storage_path = path.with_file_name(MANAGED_STORAGE_FILE);
        if storage_path.is_file() {
            let managed: ManagedStorageFile = parse_toml(
                &read_managed(&storage_path, MANAGED_STORAGE_FILE)?,
                Some(MANAGED_STORAGE_FILE),
            )?;
            if let Some(local) = managed.local {
                config.storage.retention_days = local.retention_days;
                config.storage.max_size_gb = local.max_size_gb;
                config.storage.min_free_gb = local.min_free_gb;
            }
            config
                .storage
                .destinations
                .extend(managed.destinations.into_iter().map(|mut d| {
                    d.managed = true;
                    d
                }));
        }
        config.managed_storage_file = Some(storage_path);
        let mqtt_path = path.with_file_name(MANAGED_MQTT_FILE);
        if mqtt_path.is_file() {
            let managed: ManagedMqttFile = parse_toml(
                &read_managed(&mqtt_path, MANAGED_MQTT_FILE)?,
                Some(MANAGED_MQTT_FILE),
            )?;
            config.mqtt = managed.mqtt;
        }
        config.managed_mqtt_file = Some(mqtt_path);
        let ai_path = path.with_file_name(MANAGED_AI_FILE);
        if ai_path.is_file() {
            let managed: ManagedAiFile = parse_toml(
                &read_managed(&ai_path, MANAGED_AI_FILE)?,
                Some(MANAGED_AI_FILE),
            )?;
            config.ai = managed.ai;
        }
        config.managed_ai_file = Some(ai_path);
        let updates_path = path.with_file_name(MANAGED_UPDATES_FILE);
        if updates_path.is_file() {
            let managed: ManagedUpdatesFile = parse_toml(
                &read_managed(&updates_path, MANAGED_UPDATES_FILE)?,
                Some(MANAGED_UPDATES_FILE),
            )?;
            config.updates = managed.updates;
        }
        config.managed_updates_file = Some(updates_path);
        let webhooks_path = path.with_file_name(MANAGED_WEBHOOKS_FILE);
        if webhooks_path.is_file() {
            let managed: ManagedWebhooksFile = parse_toml(
                &read_managed(&webhooks_path, MANAGED_WEBHOOKS_FILE)?,
                Some(MANAGED_WEBHOOKS_FILE),
            )?;
            config.webhooks = managed.webhooks;
        }
        config.managed_webhooks_file = Some(webhooks_path);
        let mcp_path = path.with_file_name(MANAGED_MCP_FILE);
        if mcp_path.is_file() {
            let managed: ManagedMcpFile = parse_toml(
                &read_managed(&mcp_path, MANAGED_MCP_FILE)?,
                Some(MANAGED_MCP_FILE),
            )?;
            config.mcp = managed.mcp;
        }
        config.managed_mcp_file = Some(mcp_path);
        let settings_path = path.with_file_name(MANAGED_SETTINGS_FILE);
        if settings_path.is_file() {
            let managed: ManagedSettings = parse_toml(
                &read_managed(&settings_path, MANAGED_SETTINGS_FILE)?,
                Some(MANAGED_SETTINGS_FILE),
            )?;
            managed.apply(&mut config);
        }
        config.managed_settings_file = Some(settings_path);
        config.validate_with(env)?;
        Ok(config)
    }

    /// Parses and validates a configuration with a custom environment lookup.
    pub fn from_toml_with_env(
        text: &str,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, ConfigError> {
        let config: Config = parse_toml(text, None)?;
        config.validate_with(env)?;
        Ok(config)
    }

    /// Checks every value, reporting all problems at once.
    pub fn validate_with(&self, env: impl Fn(&str) -> Option<String>) -> Result<(), ConfigError> {
        let mut problems = Vec::new();
        let mut check = |ok: bool, msg: &str| {
            if !ok {
                problems.push(msg.to_owned());
            }
        };

        check(
            !self.storage.recordings_dir.as_os_str().is_empty(),
            "storage.recordings_dir must not be empty",
        );
        for p in self.recording.problems() {
            check(false, &p);
        }
        let b = &self.reconnect;
        check(
            (10..=60_000).contains(&b.initial_millis),
            "reconnect.initial_millis must be between 10 and 60000",
        );
        check(
            (1..=3600).contains(&b.max_seconds)
                && u64::from(b.max_seconds) * 1000 >= u64::from(b.initial_millis),
            "reconnect.max_seconds must be between 1 and 3600 and not below initial_millis",
        );
        check(
            b.stable_after_seconds <= 3600,
            "reconnect.stable_after_seconds must be at most 3600",
        );
        check(
            self.metrics.log_interval_seconds == 0 || self.metrics.log_interval_seconds >= 5,
            "metrics.log_interval_seconds must be 0 (disabled) or at least 5",
        );

        problems.extend(self.storage.local_retention().problems("storage"));
        if !(50..=99).contains(&self.storage.low_space_percent) {
            problems.push("storage.low_space_percent must be between 50 and 99".to_owned());
        }
        let mut dest_ids = HashSet::from([LOCAL_DESTINATION]);
        for d in &self.storage.destinations {
            problems.extend(d.problems());
            if d.id != LOCAL_DESTINATION && !dest_ids.insert(d.id.as_str()) {
                problems.push(format!(
                    "storage destination {:?} is declared more than once",
                    d.id
                ));
            }
        }
        let mut seen = HashSet::new();
        for cam in &self.cameras {
            for d in &cam.record.destinations {
                if !dest_ids.contains(d.as_str()) {
                    problems.push(format!(
                        "camera {:?}: unknown recording destination {d:?} (declare it in [[storage.destinations]])",
                        cam.id.as_str()
                    ));
                }
            }
            if cam.record.enabled && cam.record.destinations.is_empty() {
                problems.push(format!(
                    "camera {:?}: recording enabled without destination",
                    cam.id.as_str()
                ));
            }
            let id = cam.id.as_str();
            if !seen.insert(id) {
                let place = if cam.managed {
                    format!(" (in {MANAGED_CAMERAS_FILE})")
                } else {
                    String::new()
                };
                problems.push(format!("camera {id:?} is declared more than once{place}"));
            }
            problems.extend(cam.problems(&env));
            problems.extend(
                cam.record
                    .retention()
                    .problems(&format!("camera {:?} record", cam.id.as_str())),
            );
        }
        problems.extend(self.web.problems(&env));
        problems.extend(self.live.problems());
        problems.extend(self.restream.problems(&env));
        problems.extend(self.motion.problems());
        problems.extend(self.mqtt.problems(&env));
        problems.extend(self.ai.problems(&env));
        problems.extend(self.updates.problems());
        problems.extend(self.mcp.problems());
        for w in &self.webhooks {
            problems.extend(w.problems());
        }

        if problems.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::Invalid(problems))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    const ONE_JOB: &str = r#"
        origin = "maison"
        passphrase = "phrase-de-test"

        [[jobs]]
        id = "nas"
        name = "NAS du salon"
        enabled = true
        target = { type = "folder", destination = "nas" }
        contents = { config = true, database = true, videos = true, images = false }
        mode = "instant"
        retention = { kind = "follow" }
    "#;

    fn jobs(text: &str) -> BackupJobsConfig {
        toml::from_str(text).expect("parse")
    }

    #[test]
    fn backup_jobs_parse_with_defaults() {
        let c = jobs(ONE_JOB);
        let j = &c.jobs[0];
        assert!(j.encrypt);
        assert_eq!(j.keep_configs, 30);
        assert_eq!(j.keep_databases, 14);
        assert_eq!(j.database_every_hours, 24);
        assert_eq!(j.alert_after_hours, 24);
        assert_eq!(j.compression, Compression::Auto);
        assert_eq!(j.config_every_days, None);
        assert!(!j.legacy && !j.only_events);
        assert_eq!(c.problems(8), Vec::<String>::new());
        // Written back the same.
        let again: BackupJobsConfig =
            toml::from_str(&toml::to_string(&c).expect("ser")).expect("parse");
        assert_eq!(again, c);
    }

    #[test]
    fn backup_jobs_problems() {
        let ok = jobs(ONE_JOB);
        let bad = |f: &dyn Fn(&mut BackupJobsConfig)| {
            let mut c = ok.clone();
            f(&mut c);
            assert!(!c.problems(8).is_empty(), "{c:?}");
        };
        bad(&|c| c.origin = "Maison!".to_owned());
        bad(&|c| c.jobs[0].id = "NAS".to_owned());
        bad(&|c| c.jobs.push(c.jobs[0].clone()));
        bad(&|c| c.jobs[0].name = String::new());
        bad(&|c| c.jobs[0].name = "x".repeat(61));
        bad(&|c| c.jobs[0].mode = BackupMode::Scheduled);
        bad(&|c| {
            c.jobs[0].mode = BackupMode::Scheduled;
            c.jobs[0].schedule = Some(BackupSchedule {
                days: vec![],
                start_hour: 1,
                end_hour: 6,
            });
        });
        bad(&|c| {
            c.jobs[0].mode = BackupMode::Scheduled;
            c.jobs[0].schedule = Some(BackupSchedule {
                days: vec![8],
                start_hour: 1,
                end_hour: 6,
            });
        });
        bad(&|c| {
            c.jobs[0].mode = BackupMode::Scheduled;
            c.jobs[0].schedule = Some(BackupSchedule {
                days: vec![1],
                start_hour: 24,
                end_hour: 6,
            });
        });
        bad(&|c| c.jobs[0].keep_configs = 0);
        bad(&|c| c.jobs[0].keep_databases = 366);
        bad(&|c| c.jobs[0].database_every_hours = 169);
        bad(&|c| c.jobs[0].alert_after_hours = 0);
        bad(&|c| c.jobs[0].config_every_days = Some(31));
        bad(&|c| c.jobs[0].retention = BackupRetention::Days { days: 0 });
        bad(&|c| c.jobs[0].contents = BackupContents::default());
        bad(&|c| {
            c.jobs[0].target = BackupTargetConfig::Folder {
                destination: String::new(),
            }
        });
        bad(&|c| c.passphrase = Some("court".to_owned()));
        bad(&|c| c.passphrase = None);
        let s3 = BackupS3 {
            endpoint: Some("https://s3.example.net".to_owned()),
            region: "eu-west-3".to_owned(),
            bucket: "cameras".to_owned(),
            prefix: String::new(),
            access_key_id: "AKIDTEST".to_owned(),
            secret_access_key: Some(Secret::new("SECRET-DE-TEST")),
        };
        bad(&|c| {
            c.jobs[0].target = BackupTargetConfig::S3(s3.clone());
            c.jobs[0].encrypt = false;
        });
        bad(&|c| {
            c.jobs[0].target = BackupTargetConfig::S3(BackupS3 {
                bucket: String::new(),
                ..s3.clone()
            })
        });
        bad(&|c| {
            c.jobs[0].target = BackupTargetConfig::S3(BackupS3 {
                secret_access_key: None,
                ..s3.clone()
            })
        });
        bad(&|c| {
            c.jobs[0].target = BackupTargetConfig::S3(BackupS3 {
                endpoint: Some("ftp://x".to_owned()),
                ..s3.clone()
            })
        });
        let mut good = ok.clone();
        good.jobs[0].target = BackupTargetConfig::S3(s3.clone());
        assert_eq!(good.problems(8), Vec::<String>::new());
        let drive = BackupTargetConfig::Rclone {
            remote: "drive".to_owned(),
            path: "rustnvr/maison".to_owned(),
        };
        bad(&|c| {
            c.jobs[0].target = drive.clone();
            c.jobs[0].encrypt = false;
        });
        for (remote, path) in [
            ("", ""),
            ("drive:", ""),
            ("a b", ""),
            ("drive", "../x"),
            ("drive", "/x"),
            ("drive", "a:b"),
        ] {
            bad(&|c| {
                c.jobs[0].target = BackupTargetConfig::Rclone {
                    remote: remote.to_owned(),
                    path: path.to_owned(),
                }
            });
        }
        let mut good = ok.clone();
        good.jobs[0].target = drive;
        assert_eq!(good.problems(8), Vec::<String>::new());
        let parsed: BackupTargetConfig =
            toml::from_str("type = \"rclone\"\nremote = \"drive\"\n").expect("toml");
        assert_eq!(
            parsed,
            BackupTargetConfig::Rclone {
                remote: "drive".to_owned(),
                path: String::new()
            }
        );
        // A job off needs no passphrase.
        let mut off = ok.clone();
        off.jobs[0].enabled = false;
        off.passphrase = None;
        assert_eq!(off.problems(8), Vec::<String>::new());
    }

    #[test]
    fn backup_s3_debug_hides_secret() {
        let mut c = jobs(ONE_JOB);
        c.jobs[0].target = BackupTargetConfig::S3(BackupS3 {
            endpoint: None,
            region: "us-east-1".to_owned(),
            bucket: "b".to_owned(),
            prefix: String::new(),
            access_key_id: "AKIDTEST".to_owned(),
            secret_access_key: Some(Secret::new("SECRET-DE-TEST")),
        });
        assert!(!format!("{c:?}").contains("SECRET-DE-TEST"));
        // The file written keeps it (then sealed with the program key).
        assert!(toml::to_string(&c).expect("ser").contains("SECRET-DE-TEST"));
    }

    #[test]
    fn master_key_is_sealed() {
        let key = crate::sealed::Key::from_text("une clé assez longue pour l'essai").expect("key");
        let (sealed, n) = crate::sealed::seal_text("master_key = \"abc\"\n", &key).expect("seal");
        assert_eq!(n, 1);
        assert!(!sealed.contains("\"abc\""));
    }

    #[test]
    fn default_origin_is_an_id() {
        let o = default_backup_origin();
        assert!(crate::camera::CameraId::new(o.as_str()).is_ok(), "{o}");
    }

    #[test]
    fn minimal_config_uses_defaults() {
        let c = Config::from_toml_with_env(
            r#"
            [[cameras]]
            id = "garage"
            main = { url = "rtsp://10.0.0.2/stream1" }
            "#,
            no_env,
        )
        .expect("valid");
        assert_eq!(c.recording.segment_seconds, 60);
        assert_eq!(c.cameras.len(), 1);
        assert!(c.cameras[0].enabled);
        assert!(c.cameras[0].record.enabled);
        assert_eq!(c.cameras[0].main.transport, RtspTransport::Tcp);
    }

    #[test]
    fn password_from_env() {
        let text = r#"
            [[cameras]]
            id = "garage"
            main = { url = "rtsp://10.0.0.2/s", username = "admin", password_env = "CAM_PW" }
        "#;
        let c = Config::from_toml_with_env(text, |n| (n == "CAM_PW").then(|| "pw".to_owned()))
            .expect("valid");
        let target = c.cameras[0]
            .main
            .resolve_with(|n| (n == "CAM_PW").then(|| "pw".to_owned()))
            .expect("resolves");
        assert_eq!(
            target.credentials().map(|c| c.password.expose()),
            Some("pw")
        );

        let err = Config::from_toml_with_env(text, no_env).expect_err("missing env");
        assert!(err.to_string().contains("CAM_PW"), "{err}");
    }

    #[test]
    fn reports_all_problems() {
        let err = Config::from_toml_with_env(
            r#"
            [recording]
            segment_seconds = 1
            fragment_millis = 5

            [[cameras]]
            id = "a"
            main = { url = "http://x/" }

            [[cameras]]
            id = "a"
            main = { url = "rtsp://x/", password = "p", password_env = "P" }
            "#,
            no_env,
        )
        .expect_err("invalid");
        let ConfigError::Invalid(problems) = err else {
            panic!("expected Invalid, got {err:?}");
        };
        assert!(problems.len() >= 5, "{problems:#?}");
    }

    #[test]
    fn mcp_is_off_by_default_and_checked() {
        let c = Config::from_toml_with_env("", no_env).expect("empty");
        assert_eq!(c.mcp, McpConfig::default());
        assert!(!c.mcp.enabled);
        assert_eq!(c.mcp.level, McpLevel::Read);
        let c = Config::from_toml_with_env(
            "[mcp]\nenabled = true\nlevel = \"act\"\ndisabled_tools = [\"get_logs\"]\n",
            no_env,
        )
        .expect("valid");
        assert_eq!(c.mcp.level, McpLevel::Act);
        assert!(McpLevel::Read < McpLevel::Act && McpLevel::Act < McpLevel::Admin);
        let err = Config::from_toml_with_env(
            "[mcp]\nmax_image_px = 10\ndisabled_tools = [\"Bad-Name\", \"a\", \"a\"]\n",
            no_env,
        )
        .expect_err("invalid");
        let ConfigError::Invalid(problems) = err else {
            panic!("expected Invalid, got {err:?}");
        };
        assert_eq!(problems.len(), 3, "{problems:#?}");
    }

    #[test]
    fn parse_errors_do_not_echo_source() {
        let err = Config::from_toml_with_env(
            "[[cameras]]\nid = \"a\"\nmain = { url = \"rtsp://u:SECRET@x/\", bogus = 1 }\n",
            no_env,
        )
        .expect_err("unknown field");
        let msg = err.to_string();
        assert!(!msg.contains("SECRET"), "{msg}");
        assert!(msg.contains("line 3"), "{msg}");
    }

    #[test]
    fn debug_hides_url_and_password() {
        let c = Config::from_toml_with_env(
            "[[cameras]]\nid = \"a\"\nmain = { url = \"rtsp://u:SECRET@x/\" }\n",
            no_env,
        )
        .expect("valid");
        assert!(!format!("{c:?}").contains("SECRET"));
    }

    #[test]
    fn disabled_camera_does_not_need_env() {
        Config::from_toml_with_env(
            r#"
            [[cameras]]
            id = "a"
            enabled = false
            main = { url = "rtsp://x/", username = "u", password_env = "MISSING" }
            "#,
            no_env,
        )
        .expect("valid");
    }

    #[test]
    fn web_defaults_to_loopback_without_auth() {
        let c = Config::from_toml_with_env("", no_env).expect("valid");
        assert!(c.web.enabled);
        assert!(c.web.listen_addr().expect("addr").ip().is_loopback());
        assert_eq!(c.web.resolve_auth(no_env), Ok(None));
    }

    #[test]
    fn web_refuses_unauthenticated_remote_listen() {
        let err = Config::from_toml_with_env("[web]\nlisten = \"0.0.0.0:8080\"\n", no_env)
            .expect_err("must refuse");
        assert!(err.to_string().contains("no authentication"), "{err}");
        Config::from_toml_with_env(
            "[web]\nlisten = \"0.0.0.0:8080\"\nallow_unauthenticated_remote = true\n",
            no_env,
        )
        .expect("explicitly allowed");
        let c = Config::from_toml_with_env(
            "[web]\nlisten = \"0.0.0.0:8080\"\nusername = \"admin\"\npassword_env = \"PW\"\n",
            |n| (n == "PW").then(|| "pw".to_owned()),
        )
        .expect("authenticated");
        let auth = c
            .web
            .resolve_auth(|n| (n == "PW").then(|| "pw".to_owned()))
            .expect("auth")
            .expect("enabled");
        assert_eq!((auth.0.as_str(), auth.1.expose()), ("admin", "pw"));
    }

    #[test]
    fn web_rejects_half_configured_auth() {
        let err = Config::from_toml_with_env("[web]\nusername = \"admin\"\n", no_env)
            .expect_err("password missing");
        assert!(err.to_string().contains("together"), "{err}");
    }

    #[test]
    fn loads_cameras_managed_from_the_interface() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("config.toml");
        std::fs::write(
            &config,
            "[[cameras]]
id = \"a\"
main = { url = \"rtsp://x/a\" }
",
        )
        .expect("write");
        let managed = dir.path().join(MANAGED_CAMERAS_FILE);
        std::fs::write(
            &managed,
            "[[cameras]]
id = \"b\"
name = \"B\"
[cameras.main]
url = \"rtsp://x/b\"
username = \"u\"
password = \"p\"
",
        )
        .expect("write");
        let c = Config::load_with_env(&config, no_env).expect("valid");
        assert_eq!(c.cameras.len(), 2);
        assert!(!c.cameras[0].managed);
        assert!(c.cameras[1].managed);
        assert_eq!(c.managed_cameras_file.as_deref(), Some(managed.as_path()));
        let target = c.cameras[1].main.resolve_with(no_env).expect("target");
        assert_eq!(target.credentials().map(|c| c.password.expose()), Some("p"));

        std::fs::write(
            &managed,
            "[[cameras]]
id = \"a\"
main = { url = \"rtsp://x/b\" }
",
        )
        .expect("write");
        let err = Config::load_with_env(&config, no_env).expect_err("duplicate");
        assert!(err.to_string().contains(MANAGED_CAMERAS_FILE), "{err}");
    }

    #[test]
    fn known_plates_are_checked() {
        assert_eq!(plate_key("ab-123 cd"), "AB123CD");
        let plate = |plate: &str, name: &str| KnownPlate {
            plate: plate.to_owned(),
            name: name.to_owned(),
        };
        let ai = AiConfig {
            known_plates: vec![
                plate("AB-123-CD", "Paul"),
                plate("ab123cd", "Lisa"),
                plate("-", "x"),
                plate("XY987ZT", " "),
            ],
            ..AiConfig::default()
        };
        let p = ai.problems(|_| None).join("\n");
        assert!(p.contains("\"ab123cd\" is listed twice"), "{p}");
        assert!(p.contains("\"-\" must have 2 to 16"), "{p}");
        assert!(p.contains("name of \"XY987ZT\""), "{p}");
        let ok = AiConfig {
            known_plates: vec![plate("AB-123-CD", "Paul")],
            ..AiConfig::default()
        };
        assert!(ok.problems(|_| None).is_empty());
    }

    #[test]
    fn ai_is_disabled_by_default_and_validated() {
        let none = Config::from_toml_with_env("", no_env).expect("empty");
        assert_eq!(none.ai.provider, None);

        let ok = Config::from_toml_with_env(
            "[ai]\nprovider = { type = \"deepstack_http\", url = \"http://127.0.0.1:32168\" }\nlabels = [\"person\"]\n",
            no_env,
        )
        .expect("valid");
        assert!(matches!(
            ok.ai.provider,
            Some(AiProviderConfig::DeepstackHttp { .. })
        ));

        let err = Config::from_toml_with_env(
            "[ai]\nprovider = { type = \"deepstack_http\", url = \"http://u:SECRET@h/\", api_key_env = \"K\" }\nmin_score = 2\n",
            no_env,
        )
        .expect_err("invalid");
        let msg = err.to_string();
        assert!(msg.contains("must not contain credentials"), "{msg}");
        assert!(msg.contains("ai.min_score"), "{msg}");
        assert!(msg.contains("\"K\" is not set"), "{msg}");
        assert!(!msg.contains("SECRET"), "{msg}");
    }

    #[test]
    fn reserved_and_well_formed_env_names() {
        for reserved in [
            "RUSTNVR_SECRET_KEY",
            "RUSTNVR_SECRET_KEY_FILE",
            "RUSTNVR_TOKEN",
        ] {
            assert!(is_reserved_secret_env(reserved), "{reserved}");
            assert!(!ai_key_env_format_ok(reserved), "{reserved}");
        }
        assert!(ai_key_env_format_ok("RUSTNVR_AI_KEY"));
        assert!(ai_key_env_format_ok("RUSTNVR_AI_VISION_KEY"));
        for other in [
            "RUSTNVR_AI_",
            "HOME",
            "rustnvr_ai_key",
            "RUSTNVR_VISION_KEY",
        ] {
            assert!(!ai_key_env_format_ok(other), "{other}");
            assert!(!is_reserved_secret_env(other), "{other}");
        }
    }

    #[test]
    fn the_device_is_auto_unless_chosen() {
        let dir = tempfile::tempdir().expect("dir");
        let model = dir.path().join("yolox_s.onnx");
        std::fs::write(&model, b"onnx").expect("model");
        let toml = |extra: &str| {
            format!(
                "[ai]\nprovider = {{ type = \"onnx\", model = {:?}{extra} }}\n",
                model.display().to_string()
            )
        };
        let auto = Config::from_toml_with_env(&toml(""), no_env).expect("valid");
        let device = |c: &Config| match &c.ai.provider {
            Some(AiProviderConfig::Onnx { device, .. }) => Some(*device),
            _ => None,
        };
        assert_eq!(device(&auto), Some(OnnxDevice::Auto));
        let cpu = Config::from_toml_with_env(&toml(", device = \"cpu\""), no_env).expect("valid");
        assert_eq!(device(&cpu), Some(OnnxDevice::Cpu));
        // The name of the test builds.
        let old =
            Config::from_toml_with_env(&toml(", device = \"intel_gpu\""), no_env).expect("valid");
        assert_eq!(device(&old), Some(OnnxDevice::Auto));
        assert!(Config::from_toml_with_env(&toml(", device = \"tpu\""), no_env).is_err());
        // Written back without the default.
        let written = toml::to_string(&auto.ai.provider).expect("toml");
        assert!(!written.contains("device"), "{written}");
    }

    #[test]
    fn coral_provider_is_validated() {
        let dir = tempfile::tempdir().expect("dir");
        let model = dir.path().join("ssd_edgetpu.tflite");
        std::fs::write(&model, b"tflite").expect("model");
        let ok = Config::from_toml_with_env(
            &format!(
                "[ai]\nprovider = {{ type = \"edgetpu\", model = {:?}, device = \"usb:0\" }}\n",
                model.display().to_string()
            ),
            no_env,
        )
        .expect("valid");
        assert!(matches!(
            ok.ai.provider,
            Some(AiProviderConfig::Edgetpu { device: Some(ref d), .. }) if d == "usb:0"
        ));
        let err = Config::from_toml_with_env(
            "[ai]\nprovider = { type = \"edgetpu\", model = \"/nonexistent.tflite\", device = \"gpu\" }\n",
            no_env,
        )
        .expect_err("invalid");
        let msg = err.to_string();
        assert!(msg.contains("no model file"), "{msg}");
        assert!(msg.contains("ai.provider.device \"gpu\""), "{msg}");
        for d in ["usb", "pci", "pci:1", "cpu"] {
            assert!(edgetpu_device_ok(d), "{d}");
        }
        assert!(!edgetpu_device_ok("usb:"));
    }

    #[test]
    fn the_ai_keeps_watching_long_events() {
        assert_eq!(AiConfig::default().watch_seconds, 30);
        for (watch, valid) in [(0, true), (10, true), (600, true), (5, false), (601, false)] {
            let toml = format!("[ai]\nwatch_seconds = {watch}\n");
            let result = Config::from_toml_with_env(&toml, no_env);
            assert_eq!(result.is_ok(), valid, "{watch}");
            if let Err(e) = result {
                assert!(e.to_string().contains("ai.watch_seconds"), "{e}");
            }
        }
    }

    #[test]
    fn night_threshold_of_the_recognition() {
        let ok = Config::from_toml_with_env(
            "[ai]\nmin_score = 0.5\nnight = { min_score = 0.8 }\n",
            |_| None,
        )
        .expect("valid");
        let night = ok.ai.night.expect("night");
        assert_eq!((night.from.as_str(), night.to.as_str()), ("20:00", "07:00"));
        assert_eq!(night.when, AiNightWhen::Hours);
        assert!(night.contains(23 * 60) && night.contains(6 * 60 + 59));
        assert!(!night.contains(7 * 60) && !night.contains(12 * 60));
        // The hours whatever the camera films.
        assert!(!night.is_night(12 * 60, Some(true)));
        // Following the night vision; the hours while it is not known.
        let ok = Config::from_toml_with_env(
            "[ai]\nnight = { min_score = 0.8, when = \"night_vision\" }\n",
            |_| None,
        )
        .expect("valid");
        let night = ok.ai.night.expect("night");
        assert_eq!(night.when, AiNightWhen::NightVision);
        assert!(night.is_night(12 * 60, Some(true)));
        assert!(!night.is_night(23 * 60, Some(false)));
        assert!(night.is_night(23 * 60, None) && !night.is_night(12 * 60, None));
        assert_eq!(minute_of_day("06:05"), Some(365));
        assert_eq!(minute_of_day("6:05"), None);
        assert_eq!(minute_of_day("24:00"), None);
        let err = Config::from_toml_with_env(
            "[ai]\nnight = { min_score = 1.5, from = \"25:00\", to = \"7h\" }\n",
            |_| None,
        )
        .expect_err("invalid");
        let msg = err.to_string();
        for expected in [
            "ai.night.min_score must be between 0 and 1",
            "ai.night.from must be a time",
            "ai.night.to must be a time",
        ] {
            assert!(msg.contains(expected), "{expected}: {msg}");
        }
    }

    #[test]
    fn usb_cameras_instead_of_rtsp() {
        let ok = Config::from_toml_with_env(
            r#"
            [[cameras]]
            id = "bureau"
            usb = { device = "/dev/video0" }

            [[cameras]]
            id = "atelier"
            usb = { device = "/dev/v4l/by-id/usb-046d_C920-video-index0", input_format = "h264", width = 1920, height = 1080, framerate = 30 }
            "#,
            |_| None,
        )
        .expect("valid");
        let usb = ok.cameras[0].usb.as_ref().expect("usb");
        assert_eq!(usb.bitrate_kbps, 2000, "default");
        assert!(!usb.copies_h264());
        assert!(ok.cameras[0].main.url.is_empty());
        assert!(
            ok.cameras[1]
                .usb
                .as_ref()
                .is_some_and(UsbConfig::copies_h264)
        );

        let err = Config::from_toml_with_env(
            r#"
            [[cameras]]
            id = "a"
            usb = { device = "video0", input_format = "avi", width = 640, framerate = 500, bitrate_kbps = 10 }

            [[cameras]]
            id = "b"
            main = { url = "rtsp://x/" }
            usb = { device = "/dev/video1" }

            [[cameras]]
            id = "c"
            "#,
            |_| None,
        )
        .expect_err("invalid");
        let msg = err.to_string();
        for expected in [
            "device must be a path under /dev",
            "input_format must be one of",
            "width and height go together",
            "framerate must be between",
            "bitrate_kbps must be between",
            "a USB camera has no main, sub nor onvif",
            "camera \"c\": main = { url",
        ] {
            assert!(msg.contains(expected), "{expected}: {msg}");
        }
    }

    #[test]
    fn onvif_service_of_a_motorised_camera() {
        let ok = Config::from_toml_with_env(
            r#"
            [[cameras]]
            id = "ptz"
            main = { url = "rtsp://192.168.1.40:554/live", username = "admin", password_env = "P" }
            onvif = {}

            [[cameras]]
            id = "tapo"
            main = { url = "rtsp://[fd00::5]/stream1", username = "admin", password = "x" }
            onvif = { port = 2020, username = "onvif", password = "y" }

            [[cameras]]
            id = "fixe"
            main = { url = "rtsp://192.168.1.41/live" }
            "#,
            |v| (v == "P").then(|| "secret".to_owned()),
        )
        .expect("valid");
        let target = |i: usize| {
            ok.cameras[i]
                .onvif_target(|v| (v == "P").then(|| "secret".to_owned()))
                .expect("target")
        };
        // Port 80 by default, the main stream's credentials.
        let t = target(0).expect("configured");
        assert_eq!(t.device_url, "http://192.168.1.40/onvif/device_service");
        let (user, password) = t.credentials.expect("credentials");
        assert_eq!((user.as_str(), password.expose()), ("admin", "secret"));
        // Its own port and user; IPv6 host in brackets.
        let t = target(1).expect("configured");
        assert_eq!(t.device_url, "http://[fd00::5]:2020/onvif/device_service");
        assert_eq!(t.credentials.expect("credentials").0, "onvif");
        assert!(target(2).is_none());

        let err = Config::from_toml_with_env(
            r#"
            [[cameras]]
            id = "a"
            main = { url = "rtsp://x/" }
            onvif = { port = 0, url = "ftp://x/" }

            [[cameras]]
            id = "b"
            main = { url = "rtsp://x/" }
            onvif = { password = "p" }
            "#,
            |_| None,
        )
        .expect_err("invalid");
        let msg = err.to_string();
        assert!(
            msg.contains("port must be between")
                && msg.contains("http:// or https://")
                && msg.contains("`password` without `username`"),
            "{msg}"
        );
        assert!(!msg.contains("\"p\""), "{msg}");
    }

    #[test]
    fn validates_recording_destinations() {
        let ok = Config::from_toml_with_env(
            r#"
            [[storage.destinations]]
            id = "nas"
            name = "NAS"
            path = "/mnt/nas/rustnvr"

            [[cameras]]
            id = "a"
            main = { url = "rtsp://x/" }
            record = { enabled = true, destinations = ["local", "nas"] }

            [[cameras]]
            id = "b"
            main = { url = "rtsp://x/" }
            "#,
            no_env,
        )
        .expect("valid");
        assert_eq!(ok.cameras[0].record.destinations, ["local", "nas"]);
        assert_eq!(ok.cameras[1].record.destinations, ["local"], "default");
        assert!(ok.storage.destinations[0].require_mount, "default");

        let err = Config::from_toml_with_env(
            r#"
            [[storage.destinations]]
            id = "local"
            path = "relative/dir"

            [[cameras]]
            id = "a"
            main = { url = "rtsp://x/" }
            record = { destinations = ["nope"] }
            "#,
            no_env,
        )
        .expect_err("invalid");
        let msg = err.to_string();
        assert!(
            msg.contains("reserved")
                && msg.contains("absolute")
                && msg.contains("unknown recording destination"),
            "{msg}"
        );

        let err = Config::from_toml_with_env(
            "[storage]
retention_days = 0
",
            no_env,
        )
        .expect_err("invalid");
        assert!(err.to_string().contains("retention_days"), "{err}");
        let c = Config::from_toml_with_env(
            "[storage]
retention_days = 30
max_size_gb = 500
",
            no_env,
        )
        .expect("valid");
        assert_eq!(c.storage.local_retention().retention_days, Some(30));
    }
}

#[cfg(test)]
mod updates_tests {
    use super::*;

    #[test]
    fn finds_the_release_api_of_a_repository() {
        assert_eq!(
            latest_release_api("https://gitea.example.org/Guiyomee/RustNVR").as_deref(),
            Ok("https://gitea.example.org/api/v1/repos/Guiyomee/RustNVR/releases/latest")
        );
        // Forge in a sub-path, `.git` and trailing slash.
        assert_eq!(
            latest_release_api("http://nas:3000/git/me/nvr.git/").as_deref(),
            Ok("http://nas:3000/git/api/v1/repos/me/nvr/releases/latest")
        );
        assert_eq!(
            latest_release_api("https://github.com/owner/rustnvr").as_deref(),
            Ok("https://api.github.com/repos/owner/rustnvr/releases/latest")
        );
        for bad in [
            "gitea.example.org/me/nvr",
            "ftp://host/me/nvr",
            "https://host/nvr",
            "https://user:pass@host/me/nvr",
        ] {
            assert!(latest_release_api(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("0.1.1", "0.1.0"));
        assert!(is_newer_version("1.0", "0.9.9"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.0.9", "0.1.0"));
        // A final version is newer than its pre-releases, not the reverse.
        assert!(is_newer_version("0.2.0", "0.2.0-rc1"));
        assert!(!is_newer_version("0.2.0-rc1", "0.2.0"));
        assert!(!is_newer_version("nightly", "0.1.0"));
        // Calendar versions: a release tag with a leading zero is the
        // program's version without it.
        assert!(!is_newer_version("v2026.11.01", "2026.11.1"));
        assert!(is_newer_version("v2026.11.02", "2026.11.1"));
        assert!(is_newer_version("v2026.12.01", "2026.11.1"));
    }
}

#[cfg(test)]
mod webhook_tests {
    use super::*;

    fn hook(url: &str) -> WebhookConfig {
        WebhookConfig {
            name: "n8n".into(),
            url: url.into(),
            kind: None,
            token: None,
            chat_id: None,
            enabled: true,
            cameras: Vec::new(),
            objects: Vec::new(),
            events: default_webhook_events(),
            image: true,
            messages: BTreeMap::new(),
            cooldown_minutes: 0,
            schedule: Vec::new(),
            clip: false,
            clip_only: false,
            journeys: false,
        }
    }

    #[test]
    fn custom_webhook_messages_are_checked_and_stored() {
        let mut h = hook("https://ntfy.sh/maison");
        h.kind = Some(WebhookKind::Ntfy);
        h.cooldown_minutes = 10;
        h.messages.insert(
            WebhookEvent::Objects,
            WebhookMessage {
                title: Some("{objet} devant {camera}".into()),
                text: None,
                priority: Some(5),
                silent: false,
            },
        );
        assert!(h.problems().is_empty(), "{:?}", h.problems());
        #[derive(serde::Serialize)]
        struct Stored<'a> {
            webhooks: &'a [WebhookConfig],
        }
        let text = toml::to_string(&Stored {
            webhooks: std::slice::from_ref(&h),
        })
        .expect("toml");
        assert!(text.contains("cooldown_minutes = 10"), "{text}");
        assert!(text.contains("[webhooks.messages.objects]"), "{text}");
        let back: ManagedWebhooksFile = toml::from_str(&text).expect("read back");
        assert_eq!(back.webhooks[0], h);

        let mut bad = h.clone();
        bad.cooldown_minutes = WEBHOOK_COOLDOWN_MAX + 1;
        bad.messages.insert(
            WebhookEvent::End,
            WebhookMessage {
                text: Some("x".repeat(WEBHOOK_TEMPLATE_CHARS + 1)),
                priority: Some(6),
                ..WebhookMessage::default()
            },
        );
        assert_eq!(bad.problems().len(), 3, "{:?}", bad.problems());
    }

    #[test]
    fn webhooks_of_each_kind_are_checked() {
        // Files written before the kind existed.
        assert_eq!(hook("https://n8n.local/x").kind(), WebhookKind::Json);
        assert_eq!(
            hook("https://discord.com/api/webhooks/1/a").kind(),
            WebhookKind::Discord
        );
        assert_eq!(
            hook("https://discord.com/api/webhooks/1/a")
                .with_kind()
                .kind,
            Some(WebhookKind::Discord)
        );
        let discord = WebhookConfig {
            kind: Some(WebhookKind::Discord),
            ..hook("https://n8n.local/x")
        };
        assert_eq!(discord.problems().len(), 1, "not a Discord address");
        let ntfy = WebhookConfig {
            kind: Some(WebhookKind::Ntfy),
            token: Some("tk_abc".into()),
            ..hook("https://ntfy.sh/jardin-a1b2")
        };
        assert!(ntfy.problems().is_empty(), "{:?}", ntfy.problems());
        assert_eq!(ntfy.host(), "ntfy.sh");
        let spaced = WebhookConfig {
            token: Some("tk abc".into()),
            ..ntfy.clone()
        };
        assert_eq!(spaced.problems().len(), 1);
        let telegram = WebhookConfig {
            kind: Some(WebhookKind::Telegram),
            token: Some("123456789:AAHd-secret_secret_secret".into()),
            chat_id: Some("-1001234567890".into()),
            ..hook("")
        };
        assert!(telegram.problems().is_empty(), "{:?}", telegram.problems());
        assert_eq!(telegram.host(), "api.telegram.org", "never the token");
        for (token, chat) in [
            ("123456789", "42"),
            ("abc:AAHdsecretsecretsecretsecret", "42"),
            ("123456789:AAHdsecretsecretsecretsecret", "jardin"),
        ] {
            let bad = WebhookConfig {
                token: Some(token.into()),
                chat_id: Some(chat.into()),
                ..telegram.clone()
            };
            assert_eq!(bad.problems().len(), 1, "{token} {chat}");
        }
        let channel = WebhookConfig {
            chat_id: Some("@ma_maison".into()),
            ..telegram
        };
        assert!(channel.problems().is_empty());
        // Read back from a file.
        let parsed: ManagedWebhooksFile = toml::from_str(
            "[[webhooks]]\nname = \"t\"\nkind = \"telegram\"\ntoken = \"1:x\"\nchat_id = \"42\"\n",
        )
        .expect("toml");
        assert_eq!(parsed.webhooks[0].kind(), WebhookKind::Telegram);
        assert_eq!(parsed.webhooks[0].url, "");
    }

    #[test]
    fn checks_webhooks_and_hides_their_secrets() {
        let h = hook("https://user:pw@n8n.local:5678/webhook/abc?token=s3cret");
        assert!(h.problems().is_empty());
        assert_eq!(h.host(), "n8n.local:5678");
        assert_eq!(hook("http://10.0.0.2/x").host(), "10.0.0.2");
        let masked = WebhookConfig {
            token: Some("tk_secret".to_owned()),
            ..h.clone()
        }
        .masked();
        assert_eq!(masked.url, "https://n8n.local:5678/•••");
        assert_eq!(masked.token.as_deref(), Some("•••"));
        let discord = hook("https://discord.com/api/webhooks/123/abc").masked();
        assert_eq!(discord.kind, Some(WebhookKind::Discord), "kind kept");
        assert!(!discord.url.contains("abc"));
        assert!(!hook("ftp://host/x").problems().is_empty());
        let none = WebhookConfig {
            events: Vec::new(),
            ..hook("http://host/x")
        };
        assert!(!none.problems().is_empty());
        // Defaults when read from a file.
        let parsed: ManagedWebhooksFile =
            toml::from_str("[[webhooks]]\nname = \"a\"\nurl = \"http://h/x\"\n").expect("toml");
        assert_eq!(parsed.webhooks[0].events, default_webhook_events());
        assert!(parsed.webhooks[0].enabled && parsed.webhooks[0].image);
    }

    #[test]
    fn checks_the_event_clips() {
        let c = Config::from_toml_with_env(
            r#"
            [[cameras]]
            id = "garage"
            main = { url = "rtsp://10.0.0.2/stream1" }

            [mqtt.clips]
            enabled = true
            before_s = 5
            height = 480
            base_url = "http://192.168.1.20:8080/"
            "#,
            |_| None,
        )
        .expect("valid");
        assert!(c.mqtt.clips.enabled);
        assert_eq!((c.mqtt.clips.before_s, c.mqtt.clips.after_s), (5, 3));
        assert_eq!(
            c.mqtt.clips.url("/api/v1/clips/ab.mp4"),
            "http://192.168.1.20:8080/api/v1/clips/ab.mp4"
        );
        let path_only = EventClipConfig::default();
        assert_eq!(
            path_only.url("/api/v1/clips/ab.mp4"),
            "/api/v1/clips/ab.mp4"
        );
        // Checked even with MQTT off (the webhooks use them too).
        for bad in [
            "[mqtt.clips]
height = 600",
            "[mqtt.clips]
max_s = 2",
            "[mqtt.clips]
retention_days = 0",
            "[mqtt.clips]
base_url = \"ftp://nas\"",
            "[mqtt.clips]
base_url = \"http://u:p@nas\"",
            "[mqtt.clips]
base_url = \"http://nas/?x=1\"",
            "[mqtt.clips]
length = 3",
        ] {
            assert!(Config::from_toml_with_env(bad, |_| None).is_err(), "{bad}");
        }
    }

    #[test]
    fn recognizes_discord_webhooks() {
        assert!(hook("https://discord.com/api/webhooks/123/abc").is_discord());
        assert!(hook("https://Discord.com:443/api/webhooks/123/abc?wait=true").is_discord());
        assert!(hook("https://discordapp.com/api/webhooks/123/abc").is_discord());
        assert!(hook("https://ptb.discord.com/api/webhooks/123/abc").is_discord());
        assert!(!hook("https://discord.com/channels/123").is_discord());
        assert!(!hook("https://n8n.local/api/webhooks/123").is_discord());
        assert!(!hook("https://discord.com.evil.example/api/webhooks/1/a").is_discord());
    }

    #[test]
    fn the_environment_can_change_the_listening_address() {
        let dir = tempfile::tempdir().expect("tmp");
        let config = dir.path().join("config.toml");
        std::fs::write(
            &config,
            "[storage]
recordings_dir = \"/tmp/rec\"
[web]
listen = \"0.0.0.0:8080\"
username = \"admin\"
password_env = \"PW\"
",
        )
        .expect("write");
        let env = |listen: Option<&'static str>| {
            move |name: &str| match name {
                "PW" => Some("secret".to_owned()),
                LISTEN_ENV => listen.map(str::to_owned),
                _ => None,
            }
        };
        let c = Config::load_with_env(&config, env(None)).expect("valid");
        assert_eq!(c.web.listen, "0.0.0.0:8080");
        let c = Config::load_with_env(&config, env(Some(" 0.0.0.0:8082 "))).expect("valid");
        assert_eq!(c.web.listen, "0.0.0.0:8082");
        // Empty: config.toml wins; invalid: refused like in config.toml.
        let c = Config::load_with_env(&config, env(Some(""))).expect("valid");
        assert_eq!(c.web.listen, "0.0.0.0:8080");
        assert!(Config::load_with_env(&config, env(Some("port-8082"))).is_err());
    }
}
