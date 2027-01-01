//! What a job shows of itself.

use serde::Serialize;

/// The state of a job, for the interface and the alerts. Never a secret.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct JobStatus {
    /// A pass is running.
    pub running: bool,
    /// Passes made since the start (successful or not).
    pub passes: u64,
    /// End of the last pass.
    pub last_pass_ms: Option<i64>,
    /// End of the last successful pass.
    pub last_success_ms: Option<i64>,
    /// Why the last pass or send failed (French).
    pub last_error: Option<String>,
    /// Files still to send: what the catch-up of a full pass found
    /// missing, the finished segments waiting to be sent, and those left
    /// to the next full pass (queue full, target unavailable).
    pub pending_files: u64,
    /// Their size.
    pub pending_bytes: u64,
    /// Instant mode: end of the oldest finished recording not on the
    /// target yet (`None`: up to date). The delay of the backup.
    pub videos_late_since_ms: Option<i64>,
    /// Start of the oldest of them.
    pub oldest_pending_ms: Option<i64>,
    /// Files on the target, as the ledger knows them.
    pub sent_files: u64,
    /// Size of their local files.
    pub sent_bytes: u64,
    /// Upload rate of the last pass (bytes per second).
    pub rate_bps: u64,
    /// Free space on the target, when it knows it.
    pub free_bytes: Option<u64>,
    /// Why deletions wait for a confirmation (too many at once).
    pub deletes_blocked: Option<String>,
    /// Cameras that cannot be backed up (only an S3/SFTP outbox).
    pub unbackable: Vec<String>,
    /// When the next pass is due.
    pub next_pass_ms: Option<i64>,
    /// End of the last check that the backup reads back.
    pub last_verify_ms: Option<i64>,
    /// What that check found wrong (French).
    pub verify_problem: Option<String>,
}
