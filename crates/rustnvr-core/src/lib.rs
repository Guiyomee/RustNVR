//! Shared building blocks of RustNVR.
//!
//! This crate deliberately has no knowledge of RTSP libraries, file formats or
//! network services: it defines the vocabulary (identifiers, configuration,
//! media frames, events) that the other crates exchange, so that ingestion,
//! recording, detection and integrations stay independent of each other.

pub mod camera;
pub mod child;
pub mod config;
pub mod detection;
pub mod events;
pub mod journey;
pub mod media;
pub mod rtsp;
pub mod schedule;
pub mod sealed;
pub mod secret;
pub mod timelapse;
pub mod usage;

pub use camera::{CameraId, InvalidCameraId, StreamRole};
pub use config::{Config, ConfigError};
pub use detection::{
    CrossingDirection, CrossingLine, DetectedBy, DetectedObject, DetectionEvent, EventKind,
    MotionSettings, MotionZone, PrivacyMask, presence,
};
pub use events::{
    EventBus, EventClipState, NvrEvent, PictureProblem, SegmentInfo, StreamState, TimelapseReady,
};
pub use media::{
    AudioParams, AudioSample, FrameAudio, StreamItem, VideoCodec, VideoFrame, VideoParams,
};
pub use rtsp::{Credentials, RtspTarget, RtspTargetError};
pub use secret::Secret;

/// The running version as releases are named (`2026.11.03`). Cargo's
/// version cannot have a leading zero (`2026.11.3`); the release number is
/// shown on two digits like the tags.
pub fn release_version() -> &'static str {
    static VERSION: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| release_name(env!("CARGO_PKG_VERSION")));
    &VERSION
}

/// `2026.11.3` → `2026.11.03`, `2027.1.1` → `2027.01.01` (also with a
/// pre-release suffix); other versions unchanged. Cargo forbids a leading
/// zero, so the month and the release number are each padded to two digits.
fn release_name(version: &str) -> String {
    let (numbers, suffix) = match version.find(['-', '+']) {
        Some(i) => version.split_at(i),
        None => (version, ""),
    };
    let two = |s: &str| s.len() <= 2 && !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match numbers.split('.').collect::<Vec<_>>().as_slice() {
        [year, month, number] if year.len() == 4 && two(month) && two(number) => {
            format!("{year}.{month:0>2}.{number:0>2}{suffix}")
        }
        _ => version.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_are_named_like_their_tags() {
        assert_eq!(release_name("2026.11.3"), "2026.11.03");
        assert_eq!(release_name("2026.11.12"), "2026.11.12");
        assert_eq!(release_name("2026.11.4-rc1"), "2026.11.04-rc1");
        // A month with one digit (January…) is padded too.
        assert_eq!(release_name("2027.1.1"), "2027.01.01");
        assert_eq!(release_name("2027.1.12-rc2"), "2027.01.12-rc2");
        assert_eq!(release_name("0.2.1"), "0.2.1");
        assert!(release_version().starts_with("20"));
        assert!(!config::is_newer_version(
            release_version(),
            env!("CARGO_PKG_VERSION")
        ));
        assert!(!config::is_newer_version(
            env!("CARGO_PKG_VERSION"),
            release_version()
        ));
    }
}
