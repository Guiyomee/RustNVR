//! Video clips of the ended events for Home Assistant and the JSON webhooks
//! (`[mqtt.clips]`): once an event ends, its clip is cut from the
//! recordings into `<data>/event-clips/<key>.mp4` (`key`: 128 random bits),
//! served without an account at `/api/v1/clips/<key>.mp4` (the address
//! cannot be guessed, as the pictures published on MQTT need no account
//! either), announced on the event bus, and deleted after
//! `retention_days`.

use super::Shared;
use rustnvr_core::config::EventClipConfig;
use rustnvr_core::{DetectionEvent, EventClipState, NvrEvent};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// Clips waiting for their recordings or being made, at most (the others
/// are given up: a burst of events must not pile up conversions).
const PENDING: usize = 16;
/// How often old clips are deleted.
const SWEEP_EVERY: Duration = Duration::from_secs(3600);

/// Folder of the clips, under the data folder.
pub(crate) fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join(rustnvr_api::EVENT_CLIPS_DIR)
}

/// A new clip name: 128 random bits in hexadecimal.
pub(super) fn new_key() -> Option<String> {
    use ring::rand::SecureRandom as _;
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The clip settings in force.
async fn settings(shared: &Shared) -> EventClipConfig {
    shared.mqtt.lock().await.config.clips.clone()
}

/// Makes the clip of each ended event while the clips are on, and deletes
/// the old ones.
pub(super) async fn run(shared: Arc<Shared>, cancel: CancellationToken) {
    let mut events = shared.engine.events.subscribe();
    let pending = Arc::new(tokio::sync::Semaphore::new(PENDING));
    let mut sweep = tokio::time::interval(SWEEP_EVERY);
    loop {
        let event = tokio::select! {
            () = cancel.cancelled() => return,
            _ = sweep.tick() => {
                let days = settings(&shared).await.retention_days;
                let folder = dir(&shared.data_dir);
                let _ = tokio::task::spawn_blocking(move || sweep_old(&folder, days)).await;
                continue;
            }
            e = events.recv() => match e {
                Ok(NvrEvent::Detection(e)) if e.end_ms.is_some() => e,
                Ok(_) => continue,
                Err(RecvError::Lagged(n)) => {
                    warn!(skipped = n, "event clips lagging behind the events");
                    continue;
                }
                Err(RecvError::Closed) => return,
            },
        };
        let config = settings(&shared).await;
        if !config.enabled {
            continue;
        }
        let Ok(slot) = pending.clone().try_acquire_owned() else {
            warn!(camera = %event.camera, id = event.id, "too many event clips waiting: this one is not made");
            continue;
        };
        let shared = shared.clone();
        tokio::spawn(async move {
            make(&shared, event, &config).await;
            drop(slot);
        });
    }
}

/// Makes the clip of `event` and announces it (being made, then ready or
/// failed).
async fn make(shared: &Shared, event: DetectionEvent, config: &EventClipConfig) {
    let announce = |state| {
        let _ = shared.engine.events.send(NvrEvent::EventClip {
            event: event.clone(),
            state,
        });
    };
    let Some(key) = new_key() else {
        warn!("no random numbers for an event clip name");
        return;
    };
    announce(EventClipState::Making);
    let name = format!("{key}.mp4");
    let path = dir(&shared.data_dir).join(&name);
    match super::clips::kept_clip(shared, &event, config, &path).await {
        Ok(bytes) => {
            let url = config.url(&format!("/api/v1/clips/{name}"));
            info!(camera = %event.camera, id = event.id, bytes, "event clip ready");
            announce(EventClipState::Ready { url, bytes });
        }
        Err(e) => {
            warn!(camera = %event.camera, id = event.id, error = %e, "event clip not made");
            announce(EventClipState::Failed);
        }
    }
}

/// Deletes the clips older than `days` days (and the work files left by a
/// stop during a conversion).
fn sweep_old(folder: &Path, days: u32) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let keep = Duration::from_secs(u64::from(days) * 86_400);
    let now = SystemTime::now();
    let mut removed = 0;
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > keep);
        if old && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    if removed > 0 {
        debug!(removed, "old event clips deleted");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_long_and_different() {
        let a = new_key().expect("key");
        let b = new_key().expect("key");
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn old_clips_are_deleted() {
        let dir = tempfile::tempdir().expect("tmp");
        let old = dir.path().join("old.mp4");
        let new = dir.path().join("new.mp4");
        std::fs::write(&old, b"x").expect("write");
        std::fs::write(&new, b"x").expect("write");
        let f = std::fs::File::options()
            .write(true)
            .open(&old)
            .expect("open");
        f.set_modified(SystemTime::now() - Duration::from_secs(8 * 86_400))
            .expect("time");
        sweep_old(dir.path(), 7);
        assert!(!old.exists());
        assert!(new.exists());
    }
}
