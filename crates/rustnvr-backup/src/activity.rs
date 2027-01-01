//! What a job is doing, file by file, for the « Activité » tab: the file
//! being sent (with its progress and speed) and the last events. Kept in
//! memory only, read on demand: nothing costs when nobody looks.

use crate::target::{BODY_QUEUE, Body};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Entries kept per job.
pub const KEPT: usize = 200;
/// Window of the instant speed.
const WINDOW: Duration = Duration::from_secs(5);
/// Samples of the speed, at most one this often.
const SAMPLE: Duration = Duration::from_millis(250);

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// A file of the backup, as the interface names it (never the encrypted
/// name on the target).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    /// `video`, `image`, `events`, `database` or `config`.
    pub what: &'static str,
    /// Camera identifier, for videos, images and events.
    pub camera: Option<String>,
    /// Local name (segment file, day, image path…).
    pub name: String,
}

impl Item {
    /// An item of `what` for `camera`.
    pub fn new(what: &'static str, camera: Option<&str>, name: impl Into<String>) -> Self {
        Self {
            what,
            camera: camera.map(str::to_owned),
            name: name.into(),
        }
    }
}

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// A file was written on the target.
    Sent,
    /// A file could not be sent (retried at the next pass).
    Failed,
    /// A pass started.
    PassStart,
    /// A pass ended (`message`: why it failed).
    PassEnd,
}

/// One line of the activity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// Increasing number of the entry in this job.
    pub seq: u64,
    /// When.
    pub at_ms: i64,
    /// What.
    pub kind: EntryKind,
    /// The file, for `sent` and `failed`.
    pub item: Option<Item>,
    /// Bytes sent (file) or sent during the pass.
    pub bytes: u64,
    /// Duration (file or pass).
    pub ms: u64,
    /// Mean speed (bytes per second).
    pub rate_bps: u64,
    /// Error (French), for `failed` and a failed pass.
    pub message: Option<String>,
}

/// The file being sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Current {
    /// The file.
    pub item: Item,
    /// Bytes handed to the target so far.
    pub done_bytes: u64,
    /// Size of the local file.
    pub total_bytes: u64,
    /// Speed over the last seconds (bytes per second).
    pub rate_bps: u64,
    /// When it started.
    pub started_ms: i64,
}

/// The current file: its transfer number, what it shows, speed samples.
type Transfer = (u64, Current, VecDeque<(Instant, u64)>);

struct State {
    /// Number of the last entry; starts at the creation time (ms), so the
    /// numbers of a new activity (RustNVR restarted, job recreated) are
    /// above those of the old one.
    next: u64,
    entries: VecDeque<Entry>,
    current: Option<Transfer>,
    transfer: u64,
}

/// The activity of a job.
pub struct Activity {
    state: Mutex<State>,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                next: u64::try_from(now_ms()).unwrap_or(0),
                entries: VecDeque::new(),
                current: None,
                transfer: 0,
            }),
        }
    }
}

/// What [`Activity::snapshot`] gives.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    /// The file being sent.
    pub current: Option<Current>,
    /// Entries after `since`, oldest first.
    pub entries: Vec<Entry>,
    /// Number of the last entry (0: none yet).
    pub last_seq: u64,
}

/// Speed from the oldest sample of the window to `now` (`done` bytes):
/// falls when nothing goes (rclone waiting, link stalled).
fn rate(samples: &VecDeque<(Instant, u64)>, now: Instant, done: u64) -> u64 {
    let first = samples
        .iter()
        .find(|s| now - s.0 <= WINDOW)
        .or(samples.back());
    match first {
        Some(a) if now > a.0 => ((done - a.1) as f64 / (now - a.0).as_secs_f64()) as u64,
        _ => 0,
    }
}

impl Activity {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Adds an entry.
    pub fn push(
        &self,
        kind: EntryKind,
        item: Option<Item>,
        bytes: u64,
        elapsed: Duration,
        message: Option<String>,
    ) {
        let ms = elapsed.as_millis() as u64;
        let rate_bps = (bytes * 1000).checked_div(ms).unwrap_or(0);
        let mut s = self.lock();
        s.next += 1;
        let entry = Entry {
            seq: s.next,
            at_ms: now_ms(),
            kind,
            item,
            bytes,
            ms,
            rate_bps,
            message,
        };
        s.entries.push_back(entry);
        while s.entries.len() > KEPT {
            s.entries.pop_front();
        }
    }

    /// `item` (of `total` bytes) starts: it is the current file until the
    /// returned [`Progress`] is dropped.
    pub fn begin(self: &Arc<Self>, item: Item, total: u64) -> Progress {
        let mut s = self.lock();
        s.transfer += 1;
        let id = s.transfer;
        let mut samples = VecDeque::new();
        samples.push_back((Instant::now(), 0));
        s.current = Some((
            id,
            Current {
                item,
                done_bytes: 0,
                total_bytes: total,
                rate_bps: 0,
                started_ms: now_ms(),
            },
            samples,
        ));
        Progress {
            activity: self.clone(),
            id,
        }
    }

    fn advance(&self, id: u64, add: u64) {
        let mut s = self.lock();
        let Some((cur, c, samples)) = s.current.as_mut() else {
            return;
        };
        if *cur != id {
            return;
        }
        c.done_bytes += add;
        let now = Instant::now();
        if samples.back().is_none_or(|b| now - b.0 >= SAMPLE) {
            samples.push_back((now, c.done_bytes));
        } else if let Some(b) = samples.back_mut() {
            b.1 = c.done_bytes;
        }
        while samples.len() > 2 && samples.front().is_some_and(|f| now - f.0 > WINDOW) {
            samples.pop_front();
        }
    }

    /// The current file and the entries after `since`. A `since` beyond the
    /// last entry (the server restarted) gives every entry.
    pub fn snapshot(&self, since: u64) -> Snapshot {
        let s = self.lock();
        let since = if since > s.next { 0 } else { since };
        Snapshot {
            current: s.current.as_ref().map(|(_, c, samples)| Current {
                rate_bps: rate(samples, Instant::now(), c.done_bytes),
                ..c.clone()
            }),
            entries: s
                .entries
                .iter()
                .filter(|e| e.seq > since)
                .cloned()
                .collect(),
            last_seq: s.next,
        }
    }
}

/// A file being sent; dropping it ends it.
pub struct Progress {
    activity: Arc<Activity>,
    id: u64,
}

/// Called with the bytes of the local file read for the target.
pub type Counter = Arc<dyn Fn(u64) + Send + Sync>;

impl Progress {
    /// Counts the bytes of the local file as they are read for the target
    /// (the same unit as the total).
    pub fn counter(&self) -> Counter {
        let activity = self.activity.clone();
        let id = self.id;
        Arc::new(move |n| activity.advance(id, n))
    }

    /// `body`, counted as it goes to the target.
    pub fn count(&self, mut body: Body) -> Body {
        let (tx, rx) = mpsc::channel(BODY_QUEUE);
        let activity = self.activity.clone();
        let id = self.id;
        tokio::spawn(async move {
            while let Some(piece) = body.recv().await {
                if let Ok(b) = &piece {
                    activity.advance(id, b.len() as u64);
                }
                let failed = piece.is_err();
                if tx.send(piece).await.is_err() || failed {
                    return;
                }
            }
        });
        rx
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        let mut s = self.activity.lock();
        if s.current.as_ref().is_some_and(|(id, _, _)| *id == self.id) {
            s.current = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    fn item() -> Item {
        Item::new("video", Some("cam"), "14-05-00.mp4")
    }

    #[test]
    fn keeps_the_last_entries_and_filters_by_seq() {
        let a = Activity::default();
        for _ in 0..KEPT + 10 {
            a.push(
                EntryKind::Sent,
                Some(item()),
                1000,
                Duration::from_millis(500),
                None,
            );
        }
        let all = a.snapshot(0);
        assert_eq!(all.entries.len(), KEPT);
        assert_eq!(all.entries[0].seq + KEPT as u64 - 1, all.last_seq);
        assert_eq!(all.entries[0].rate_bps, 2000);
        let after = a.snapshot(all.last_seq - 2);
        assert_eq!(after.entries.len(), 2);
        // Beyond the last: the server restarted, everything again.
        assert_eq!(a.snapshot(all.last_seq + 5).entries.len(), KEPT);
    }

    #[test]
    fn counts_the_file_read_and_the_speed_falls_when_nothing_goes() {
        let a = Arc::new(Activity::default());
        let progress = a.begin(item(), 10);
        let count = progress.counter();
        std::thread::sleep(Duration::from_millis(300));
        count(6);
        let cur = a.snapshot(0).current.expect("test");
        assert_eq!(cur.done_bytes, 6);
        assert!(cur.rate_bps > 0);
        // Nothing for longer than the window: no speed left.
        let mut s = a.lock();
        if let Some((_, _, samples)) = s.current.as_mut() {
            for x in samples.iter_mut() {
                x.0 -= WINDOW * 2;
            }
        }
        drop(s);
        assert_eq!(a.snapshot(0).current.expect("test").rate_bps, 0);
    }

    #[test]
    fn a_new_activity_numbers_above_an_older_one() {
        let old = Activity::default();
        old.push(EntryKind::PassStart, None, 0, Duration::ZERO, None);
        std::thread::sleep(Duration::from_millis(5));
        let new = Activity::default();
        new.push(EntryKind::PassStart, None, 0, Duration::ZERO, None);
        assert!(new.snapshot(0).last_seq > old.snapshot(0).last_seq);
    }

    #[tokio::test]
    async fn counts_the_body_and_ends_when_dropped() {
        let a = Arc::new(Activity::default());
        let progress = a.begin(item(), 10);
        let (tx, body) = mpsc::channel(BODY_QUEUE);
        let mut out = progress.count(body);
        tx.send(Ok(Bytes::from_static(b"abcd")))
            .await
            .expect("test");
        assert_eq!(out.recv().await.expect("test").expect("test").len(), 4);
        let cur = a.snapshot(0).current.expect("test");
        assert_eq!((cur.done_bytes, cur.total_bytes), (4, 10));
        assert_eq!(cur.item, item());
        // A newer file: dropping the old progress leaves it alone.
        let newer = a.begin(item(), 20);
        drop(progress);
        assert_eq!(a.snapshot(0).current.expect("test").total_bytes, 20);
        drop(newer);
        assert!(a.snapshot(0).current.is_none());
    }
}
