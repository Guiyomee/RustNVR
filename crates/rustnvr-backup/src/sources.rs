//! What the application gives a job to back up.

use futures::future::BoxFuture;
use std::path::PathBuf;

/// Where the recordings of one camera are read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraSource {
    /// Camera identifier.
    pub camera: String,
    /// Identifier of the recording destination read.
    pub destination: String,
    /// Root of that destination: segments are under `<root>/<camera>/`.
    pub root: PathBuf,
    /// Why it cannot be read now (share not mounted…): nothing is sent
    /// from it, and nothing deleted because of it.
    pub problem: Option<String>,
}

/// The application side of a job.
pub trait Sources: Send + Sync {
    /// One source per camera recording to a disk or a share.
    fn cameras(&self) -> BoxFuture<'_, Vec<CameraSource>>;
    /// Cameras recording only to an outbox of S3/SFTP (their segments leave
    /// the disk): they cannot be backed up.
    fn unbackable(&self) -> BoxFuture<'_, Vec<String>>;
    /// A digest of the configuration as it would be backed up (cheap: no
    /// encryption), to send it only when it changed.
    fn config_digest(&self) -> BoxFuture<'_, Result<[u8; 32], String>>;
    /// The configuration backup (`.rnvrbak`, sealed with the passphrase).
    fn config_backup(&self) -> BoxFuture<'_, Result<Vec<u8>, String>>;
    /// A consistent copy of the database written to the new file `to`.
    fn database_snapshot(&self, to: PathBuf) -> BoxFuture<'_, Result<(), String>>;
    /// Folders of pictures: `("thumbnails", <dir>)`, `("timelapses", <dir>)`.
    fn image_roots(&self) -> Vec<(String, PathBuf)>;
    /// Days the server keeps the pictures of `kind` (`thumbnails`: the
    /// retention of the events), followed by a job that follows the server.
    fn images_keep_days(&self, _kind: &str) -> Option<u32> {
        None
    }
    /// Whether an event of `camera` overlaps `[start_ms, end_ms)`.
    fn events_overlap(&self, camera: &str, start_ms: i64, end_ms: i64) -> BoxFuture<'_, bool>;
    /// The name of each camera being backed up: written in the manifest of
    /// the destination (the receiver shows it in its badge).
    fn camera_names(&self) -> BoxFuture<'_, Vec<(String, String)>> {
        Box::pin(async { Vec::new() })
    }
    /// The events of `camera` on `day` (`YYYY-MM-DD`), as a JSONL file
    /// (one `DetectionEvent` per line), or `None` when nothing is known of
    /// that day. Sent so the receiver can show them in consultation.
    fn events_of_day(&self, _camera: &str, _day: &str) -> BoxFuture<'_, Option<Vec<u8>>> {
        Box::pin(async { None })
    }
    /// A folder for temporary files (database copies).
    fn scratch_dir(&self) -> PathBuf;
    /// Whether the configuration backup `data` opens with `passphrase`
    /// (the error says why not).
    fn open_config(
        &self,
        _data: Vec<u8>,
        _passphrase: String,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}
