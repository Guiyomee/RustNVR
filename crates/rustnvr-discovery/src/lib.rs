//! Finding cameras on the local network, to add them without typing their
//! RTSP address:
//!
//! - [`wsd`]: ONVIF WS-Discovery (cameras answer a multicast probe);
//! - [`scan`]: RTSP port scan of a network (cameras without ONVIF, or when
//!   multicast does not reach RustNVR);
//! - [`onvif`]: with the camera's user name and password, its maker, model
//!   and the RTSP address of each of its streams, and its photo address
//!   (`GetSnapshotUri`, fetched with HTTP Digest or Basic);
//! - [`paths`]: usual RTSP paths of common makers, for cameras without ONVIF;
//! - [`ptz`]: moving a motorised camera and its presets (ONVIF PTZ);
//! - [`events`]: what the camera detects itself (ONVIF events, `PullPoint`).
//!
//! Nothing here is stored: the interface prefills the camera form (PTZ and
//! events apart, which act on the camera or listen to it).

pub mod events;
mod http_auth;
pub mod onvif;
pub mod paths;
pub mod ptz;
pub mod scan;
pub mod wsd;
mod xml;
