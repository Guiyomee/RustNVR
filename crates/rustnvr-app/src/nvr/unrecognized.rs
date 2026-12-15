//! Recordings of motion without any recognized object
//! (`drop_video_without_objects`): on a camera recording only on motion,
//! once such motion has been written (its post-roll over, its segments
//! closed and indexed), the segments it is in are deleted — unless another
//! event, finished or not, overlaps them (they are its video too), or they
//! fall in a protected period.

use super::Shared;
use rustnvr_core::CameraId;
use rustnvr_core::config::RecordMode;
use rustnvr_storage::{Database, EventFilter, MAX_EVENTS_PER_QUERY, SegmentRecord};
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, info, warn};

/// Wait after the post-roll for the last segment to be closed and indexed.
const SETTLE: Duration = Duration::from_secs(30);
/// Margin around the motion when looking for its segments (key frames).
const MARGIN_MS: i64 = 5_000;

/// Whether `segment` may go: no event left overlapping it, and no protected
/// period (`(start, end)`) either.
fn deletable(
    segment: &SegmentRecord,
    events: &[(i64, Option<i64>)],
    protected: &[(i64, i64)],
) -> bool {
    let (from, to) = (segment.start_ms, segment.end_ms);
    !events
        .iter()
        .any(|(s, e)| *s < to && e.is_none_or(|e| e > from))
        && !protected.iter().any(|(s, e)| *s < to && *e > from)
}

/// Deletes the recordings of the motion `(start, end)` of `camera` in which
/// nothing was recognized (its event already removed).
pub(super) async fn drop_video(
    shared: Arc<Shared>,
    db: Database,
    camera: CameraId,
    (start_ms, end_ms): (i64, i64),
) {
    let recording = shared.engine.recording();
    let (pre, post) = (recording.pre_roll(), recording.post_roll());
    let motion_only = shared
        .state
        .lock()
        .await
        .configs
        .iter()
        .find(|c| c.id == camera)
        .is_some_and(|c| c.record.enabled && c.record.mode == RecordMode::Motion);
    if !motion_only {
        debug!(%camera, "recording not on motion: video of unrecognized motion kept");
        return;
    }
    tokio::time::sleep(post + SETTLE).await;
    let ms = |d: Duration| i64::try_from(d.as_millis()).unwrap_or(i64::MAX);
    let from = start_ms.saturating_sub(ms(pre)).saturating_sub(MARGIN_MS);
    let to = end_ms.saturating_add(ms(post)).saturating_add(MARGIN_MS);
    let segments = match db.segments(camera.as_str(), from, to).await {
        Ok(s) => s,
        Err(e) => {
            warn!(%camera, error = %e, "cannot list the recordings of unrecognized motion");
            return;
        }
    };
    let Some(first) = segments.iter().map(|s| s.start_ms).min() else {
        debug!(%camera, "no recording found for unrecognized motion");
        return;
    };
    let last = segments.iter().map(|s| s.end_ms).max().unwrap_or(first);
    let events: Vec<(i64, Option<i64>)> = match db
        .events(&EventFilter {
            camera: Some(camera.clone()),
            from_ms: first,
            to_ms: last,
            limit: MAX_EVENTS_PER_QUERY,
            ..Default::default()
        })
        .await
    {
        Ok(list) => list.iter().map(|e| (e.start_ms, e.end_ms)).collect(),
        Err(e) => {
            warn!(%camera, error = %e, "cannot read the events: video of unrecognized motion kept");
            return;
        }
    };
    let protected: Vec<(i64, i64)> = match db.protected_ranges().await {
        Ok(list) => list
            .into_iter()
            .filter(|p| p.camera == camera.as_str())
            .map(|p| (p.start_ms, p.end_ms))
            .collect(),
        Err(e) => {
            warn!(%camera, error = %e, "cannot read the protected periods: video of unrecognized motion kept");
            return;
        }
    };
    let roots = super::timelapse::roots(&shared);
    let (mut deleted, mut bytes) = (0_u32, 0_u64);
    for s in segments
        .iter()
        .filter(|s| deletable(s, &events, &protected))
    {
        let Some((_, root)) = roots.iter().find(|(d, _)| *d == s.destination) else {
            continue;
        };
        let path = root.join(&s.camera).join(&s.day).join(&s.file);
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                warn!(%camera, path = %path.display(), error = %e, "cannot delete the recording of unrecognized motion");
                continue;
            }
        }
        if let Err(e) = db.delete_segment(&s.destination, &s.camera, &s.file).await {
            warn!(%camera, file = %s.file, error = %e, "cannot forget the recording of unrecognized motion");
        }
        deleted += 1;
        bytes += s.bytes;
    }
    if deleted > 0 {
        info!(%camera, recordings = deleted, bytes, "recordings of motion without any object recognized deleted");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start_ms: i64, end_ms: i64) -> SegmentRecord {
        SegmentRecord {
            destination: "local".into(),
            camera: "jardin".into(),
            day: "2026-12-10".into(),
            file: "x.mp4".into(),
            start_ms,
            end_ms,
            bytes: 1,
        }
    }

    #[test]
    fn keeps_what_another_event_or_a_protection_needs() {
        let s = seg(1_000, 2_000);
        // Nothing else there: it goes.
        assert!(deletable(&s, &[], &[]));
        // Events before or after only, touching its edges: it goes.
        assert!(deletable(
            &s,
            &[(0, Some(1_000)), (2_000, Some(3_000))],
            &[]
        ));
        // An event with an object in it, one still going on, or a protected
        // period: it stays.
        assert!(!deletable(&s, &[(1_500, Some(1_600))], &[]));
        assert!(!deletable(&s, &[(500, None)], &[]));
        assert!(!deletable(&s, &[], &[(1_900, 5_000)]));
    }
}
