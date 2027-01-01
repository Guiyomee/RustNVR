//! Events published by NVR components.
//!
//! The [`EventBus`] is a lossy broadcast channel intended for notifications
//! (logs, MQTT, WebSocket). Components whose correctness depends on seeing
//! every event must not rely on it; for example the future SQLite index will
//! be rebuildable from the recordings on disk.

use crate::camera::{CameraId, StreamRole};
use crate::detection::DetectionEvent;
use crate::media::VideoCodec;
use bytes::Bytes;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tokio::sync::broadcast;

/// Connection state of one camera stream.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamState {
    /// The supervisor has not started yet.
    Idle,
    /// Connecting (DESCRIBE/SETUP/PLAY in progress).
    Connecting {
        /// Consecutive attempt number since the last stable connection, from 1.
        attempt: u32,
    },
    /// Frames are being received.
    Streaming {
        /// Session identifier.
        session: u64,
        /// Codec of the stream.
        codec: VideoCodec,
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
        /// Audio received with the video (`mp4a.40.2 16000 Hz`, or
        /// `opus 48000 Hz` for G.711 converted), if any.
        audio: Option<String>,
        /// When the first frame of the session was received.
        since: SystemTime,
    },
    /// The last attempt failed or the session was lost; waiting before retrying.
    Retrying {
        /// Consecutive attempt number that failed.
        attempt: u32,
        /// Delay before the next attempt.
        retry_in: Duration,
        /// One-line description of the failure (never contains credentials).
        error: String,
    },
    /// The supervisor stopped (shutdown).
    Stopped,
}

impl StreamState {
    /// Whether frames are currently flowing.
    pub fn is_streaming(&self) -> bool {
        matches!(self, StreamState::Streaming { .. })
    }
}

/// A finished recording segment.
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentInfo {
    /// Camera the segment belongs to.
    pub camera: CameraId,
    /// Final path of the segment file.
    pub path: PathBuf,
    /// Wall-clock time of the first frame.
    pub start: SystemTime,
    /// Media duration, computed from frame timestamps.
    pub duration: Duration,
    /// File size in bytes.
    pub bytes: u64,
    /// Number of frames.
    pub frames: u64,
    /// Number of fMP4 fragments.
    pub fragments: u32,
    /// Codec.
    pub codec: VideoCodec,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// What can be wrong with the picture of a camera that still sends its
/// stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PictureProblem {
    /// The same picture for minutes: the camera's encoder is stuck.
    Frozen,
    /// The picture became uniform at once (black, white, one colour): lens
    /// covered, camera masked or light switched off.
    Covered,
    /// The whole view changed in structure and stayed that way: the camera
    /// looks moved (not a lighting change). Cleared when the view settles.
    Moved,
}

impl PictureProblem {
    /// Name in the API and the webhooks (`frozen`, `covered`, `moved`).
    pub fn as_str(self) -> &'static str {
        match self {
            PictureProblem::Frozen => "frozen",
            PictureProblem::Covered => "covered",
            PictureProblem::Moved => "moved",
        }
    }
}

/// Notifications published on the [`EventBus`].
#[derive(Clone, Debug, PartialEq)]
pub enum NvrEvent {
    /// A stream changed state.
    StreamState {
        /// Camera.
        camera: CameraId,
        /// Which stream of the camera.
        role: StreamRole,
        /// New state.
        state: StreamState,
    },
    /// A recording segment was completed and renamed into place.
    SegmentFinished(SegmentInfo),
    /// A backup job went into alert (no successful pass for too long,
    /// deletions blocked, cannot start) or back to normal.
    BackupState {
        /// Job identifier.
        job: String,
        /// Its name.
        name: String,
        /// What is wrong (French); `None`: back to normal.
        problem: Option<String>,
    },
    /// Finished segments were deleted by the retention or the free-space
    /// reserve of a destination (backups that follow the server delete
    /// them too).
    SegmentsDeleted {
        /// Destination identifier.
        destination: String,
        /// The files deleted.
        paths: Vec<PathBuf>,
    },
    /// Cameras were added, changed or removed at run time.
    CamerasChanged,
    /// The recorder failed to write and will retry later.
    RecorderError {
        /// Camera.
        camera: CameraId,
        /// Description of the failure.
        message: String,
        /// Partial segment kept after truncation to its last complete fragment, if any.
        salvaged: Option<PathBuf>,
    },
    /// A detection event started, changed (thumbnail, zones) or ended.
    Detection(DetectionEvent),
    /// A journey between cameras grew or ended.
    Journey(crate::journey::JourneyUpdate),
    /// A picture taken when an event started (JPEG), for integrations.
    Snapshot {
        /// Camera.
        camera: CameraId,
        /// JPEG picture.
        jpeg: Bytes,
    },
    /// The picture where an object was recognized, with the boxes of the
    /// objects of that kind drawn on it (JPEG), for integrations.
    ObjectSnapshot {
        /// Camera.
        camera: CameraId,
        /// Kind of object (`person`, `car`…).
        label: String,
        /// JPEG picture.
        jpeg: Bytes,
    },
    /// What moves crossed a line drawn on the camera.
    Crossing {
        /// Camera.
        camera: CameraId,
        /// Name of the line.
        line: String,
        /// From the left of the line (as drawn) to its right.
        forward: bool,
        /// When.
        at_ms: i64,
        /// Crossings of this line since local midnight, this one included.
        today: u64,
        /// Object recognized at the line (optional AI, lines with objects).
        object: Option<String>,
        /// Picture of the crossing (JPEG, the object boxed), when taken.
        picture: Option<Bytes>,
    },
    /// Who is inside, as counted by a line with `presence` (after a
    /// crossing, a reset, or at midnight).
    Presence {
        /// Camera.
        camera: CameraId,
        /// Name of the line.
        line: String,
        /// People (or objects) inside.
        present: u64,
    },
    /// A recording destination became unusable (share not mounted, not
    /// writable, not answering) or usable again.
    StorageState {
        /// Destination identifier.
        destination: String,
        /// Display name.
        name: String,
        /// What is wrong (French); `None`: usable again.
        problem: Option<String>,
    },
    /// The picture of a camera whose stream still flows went wrong (frozen,
    /// covered), or is right again; seen by its motion detection.
    PictureState {
        /// Camera.
        camera: CameraId,
        /// What is wrong; `None`: right again.
        problem: Option<PictureProblem>,
    },
    /// Motion detection was switched on or off for a camera.
    MotionSettingsChanged {
        /// Camera.
        camera: CameraId,
        /// Whether detection is now enabled.
        enabled: bool,
    },
    /// The video clip of an ended event (`mqtt.clips`): being made, ready,
    /// or abandoned.
    EventClip {
        /// The event (ended).
        event: DetectionEvent,
        /// Where the clip is.
        state: EventClipState,
    },
    /// A video of a time-lapse rule is ready ([`crate::timelapse`]).
    Timelapse(TimelapseReady),
    /// The vision model described an event (`ai.vision`): the event with
    /// its description, and the picture the model was given.
    Described {
        /// The event, its `description` set.
        event: DetectionEvent,
        /// The picture sent to the model (JPEG).
        picture: Bytes,
    },
    /// A face was recognized during an event (live face recognition, issue
    /// #47): a known person, or an unknown face. Published when the event
    /// concludes, once per event, with the best match seen.
    Face {
        /// Camera.
        camera: CameraId,
        /// The event it belongs to.
        event_id: i64,
        /// The recognized person's id, or `None` for an unknown face.
        person: Option<i64>,
        /// The recognized person's name, or `None` for an unknown face.
        name: Option<String>,
        /// The best cosine similarity (0..=1) of the match.
        score: f32,
        /// When (milliseconds since the Unix epoch).
        at_ms: i64,
    },
    /// The enrolled people changed (added, renamed or removed): MQTT must
    /// re-announce or remove the per-person face sensors.
    FacesChanged,
}

/// A video of a time-lapse rule, or of the daily time-lapse (empty `rule`),
/// ready ([`NvrEvent::Timelapse`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimelapseReady {
    /// Camera.
    pub camera: CameraId,
    /// Rule (its id).
    pub rule: String,
    /// Name of the rule.
    pub rule_name: String,
    /// Period of the video: `2026-12-08`, `2026-W50`, `2026-12` or `2026`.
    pub video: String,
    /// Address in the API (needs an account), absolute when RustNVR's
    /// address is set.
    pub path: String,
    /// Copy needing no account (`/api/v1/clips/…`), while the event clips
    /// are on; kept as long as they are.
    pub url: Option<String>,
    /// Size of the video, bytes.
    pub bytes: u64,
}

/// Where the clip of an event is ([`NvrEvent::EventClip`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventClipState {
    /// Waiting for the recordings, or being converted.
    Making,
    /// Ready at this address (needs no account; absolute when RustNVR's
    /// address is set, a path otherwise).
    Ready {
        /// Address of the MP4 file.
        url: String,
        /// Size of the file, bytes.
        bytes: u64,
    },
    /// Not made (no recording, FFmpeg failure, too large).
    Failed,
}

/// Lossy, bounded, multi-consumer event channel.
pub type EventBus = broadcast::Sender<NvrEvent>;

/// Creates an [`EventBus`] keeping at most `capacity` undelivered events per subscriber.
pub fn event_bus(capacity: usize) -> EventBus {
    broadcast::channel(capacity).0
}
