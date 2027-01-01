//! Backups of a RustNVR: the configuration, the database, the recordings and
//! the pictures, copied to a folder (local disk, share), to S3-compatible
//! storage, to another RustNVR or to an online service through rclone,
//! compressed and encrypted on the way.
//!
//! Nothing here decodes video: segments are copied as they are, at most
//! compressed (rarely worth it) and encrypted in chunks.

pub mod activity;
pub mod blob;
pub mod engine;
pub mod folder;
pub mod key;
pub mod ledger;
pub mod object;
pub mod rclone;
pub mod restore;
pub mod rustnvr;
pub mod sources;
pub mod status;
pub mod target;

pub use activity::{Activity, Current, Entry, EntryKind, Item, Snapshot};
pub use blob::{BlobError, BlobWriter, Encoding, decode};
pub use engine::job::{JobHandle, JobSpec};
pub use folder::FolderTarget;
pub use key::{MasterKey, WrappedKey};
pub use ledger::{Ledger, MemoryLedger};
pub use object::{ObjectTarget, S3Settings};
pub use rclone::{Rclone, RcloneTarget};
pub use rustnvr::RustnvrTarget;
pub use sources::{CameraSource, Sources};
pub use status::JobStatus;
pub use target::{Body, RemoteEntry, Target, TargetError, TargetErrorKind};
