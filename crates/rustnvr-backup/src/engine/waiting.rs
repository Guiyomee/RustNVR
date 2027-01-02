//! What a job still has to send, for the status: the recordings the
//! catch-up of a full pass found missing, the segments waiting for the live
//! sender, and those left to the next full pass (queue full, target
//! unavailable), with how long the oldest of them waits.

use crate::status::JobStatus;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

#[derive(Default)]
struct State {
    /// Files and bytes the running catch-up still has to send.
    catchup: (u64, u64),
    /// Segments given to the live sender, oldest first: when, and size.
    live: VecDeque<(i64, u64)>,
    /// Segments left to the next full pass: files and bytes…
    late: (u64, u64),
    /// … and when the oldest of them finished.
    late_since: Option<i64>,
    /// Those the running catch-up took over (kept until it ends).
    catchup_since: Option<i64>,
}

impl State {
    fn oldest(&self) -> Option<i64> {
        [
            self.live.front().map(|l| l.0),
            self.late_since,
            self.catchup_since,
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// Shared by the passes, the live sender and the handle of a job; every
/// change is published in [`JobStatus`] (`pending_files`, `pending_bytes`,
/// `videos_late_since_ms`).
#[derive(Clone)]
pub(crate) struct Waiting {
    state: Arc<Mutex<State>>,
    status: watch::Sender<JobStatus>,
}

impl Waiting {
    pub(crate) fn new(status: watch::Sender<JobStatus>) -> Self {
        Self {
            state: Arc::default(),
            status,
        }
    }

    fn change(&self, f: impl FnOnce(&mut State, i64)) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut s, now_ms());
        let live_bytes: u64 = s.live.iter().map(|l| l.1).sum();
        let files = s.catchup.0 + s.live.len() as u64 + s.late.0;
        let bytes = s.catchup.1 + live_bytes + s.late.1;
        let since = s.oldest();
        // Published under the lock: two changes at once stay in order.
        self.status.send_modify(|st| {
            st.pending_files = files;
            st.pending_bytes = bytes;
            st.videos_late_since_ms = since;
        });
    }

    /// A finished segment of `bytes` queued for the live sender.
    pub(crate) fn queued(&self, bytes: u64) {
        self.change(|s, now| s.live.push_back((now, bytes)));
    }

    /// The segment just counted by [`Self::queued`] could not be queued
    /// (the newest entry): the next full pass takes it.
    pub(crate) fn unqueued(&self, bytes: u64) {
        self.change(|s, now| {
            let at = s.live.pop_back().map_or(now, |l| l.0);
            s.late.0 += 1;
            s.late.1 += bytes;
            s.late_since = Some(s.late_since.map_or(at, |l| l.min(at)));
        });
    }

    /// The live sender is done with its oldest segment (sent, or nothing
    /// to send).
    pub(crate) fn live_done(&self) {
        self.change(|s, _| {
            s.live.pop_front();
        });
    }

    /// The live sender left its oldest segment to the next full pass.
    pub(crate) fn live_left(&self) {
        self.change(|s, _| {
            if let Some((at, bytes)) = s.live.pop_front() {
                s.late.0 += 1;
                s.late.1 += bytes;
                s.late_since = Some(s.late_since.map_or(at, |l| l.min(at)));
            }
        });
    }

    /// A catch-up starts listing the disk: the segments left to it so far
    /// will be among what it finds (those left later wait for the next).
    pub(crate) fn catchup_begin(&self) {
        self.change(|s, _| {
            s.late = (0, 0);
            let taken = s.late_since.take();
            s.catchup_since = [s.catchup_since, taken].into_iter().flatten().min();
        });
    }

    /// The catch-up found `files` missing (`bytes`).
    pub(crate) fn catchup_found(&self, files: u64, bytes: u64) {
        self.change(|s, _| s.catchup = (files, bytes));
    }

    /// The catch-up is done with one file of `bytes`.
    pub(crate) fn catchup_one(&self, bytes: u64) {
        self.change(|s, _| {
            s.catchup.0 = s.catchup.0.saturating_sub(1);
            s.catchup.1 = s.catchup.1.saturating_sub(bytes);
        });
    }

    /// The catch-up could not send one file of `bytes`, finished at
    /// `end_ms`: it stays late, for the next full pass.
    pub(crate) fn catchup_failed(&self, bytes: u64, end_ms: i64) {
        self.change(|s, _| {
            s.catchup.0 = s.catchup.0.saturating_sub(1);
            s.catchup.1 = s.catchup.1.saturating_sub(bytes);
            s.late.0 += 1;
            s.late.1 += bytes;
            s.late_since = Some(s.late_since.map_or(end_ms, |l| l.min(end_ms)));
        });
    }

    /// The catch-up went to its end: what it took over is on the target
    /// (or counted as failed by the pass).
    pub(crate) fn catchup_done(&self) {
        self.change(|s, _| {
            s.catchup = (0, 0);
            s.catchup_since = None;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(w: &Waiting) -> JobStatus {
        w.status.borrow().clone()
    }

    #[test]
    fn counts_everything_waiting_and_the_oldest() {
        let (tx, _rx) = watch::channel(JobStatus::default());
        let w = Waiting::new(tx);
        w.queued(10);
        w.queued(20);
        let s = status(&w);
        assert_eq!((s.pending_files, s.pending_bytes), (2, 30));
        let first = s.videos_late_since_ms.expect("waiting");
        // The first sent: the second is the oldest now.
        w.live_done();
        let s = status(&w);
        assert_eq!((s.pending_files, s.pending_bytes), (1, 20));
        assert!(s.videos_late_since_ms.expect("waiting") >= first);
        w.live_done();
        let s = status(&w);
        assert_eq!((s.pending_files, s.videos_late_since_ms), (0, None));
    }

    #[test]
    fn late_segments_stay_late_until_a_catch_up_ends() {
        let (tx, _rx) = watch::channel(JobStatus::default());
        let w = Waiting::new(tx);
        w.queued(10);
        w.live_left();
        w.queued(5);
        w.unqueued(5);
        let s = status(&w);
        assert_eq!((s.pending_files, s.pending_bytes), (2, 15));
        let since = s.videos_late_since_ms.expect("late");
        // The catch-up counts them itself: not twice.
        w.catchup_begin();
        w.catchup_found(7, 70);
        let s = status(&w);
        assert_eq!((s.pending_files, s.pending_bytes), (7, 70));
        assert_eq!(s.videos_late_since_ms, Some(since));
        w.catchup_one(10);
        assert_eq!(status(&w).pending_files, 6);
        w.catchup_done();
        let s = status(&w);
        assert_eq!((s.pending_files, s.videos_late_since_ms), (0, None));
    }

    #[test]
    fn a_file_the_catch_up_could_not_send_stays_late() {
        let (tx, _rx) = watch::channel(JobStatus::default());
        let w = Waiting::new(tx);
        w.catchup_begin();
        w.catchup_found(2, 20);
        w.catchup_one(10);
        w.catchup_failed(10, 1_000);
        w.catchup_done();
        let s = status(&w);
        assert_eq!((s.pending_files, s.pending_bytes), (1, 10));
        assert_eq!(s.videos_late_since_ms, Some(1_000));
    }
}
