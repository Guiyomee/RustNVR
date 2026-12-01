//! What each camera costs, for the statistics page: the processes (FFmpeg)
//! and threads started for a camera register here while they run, and the
//! object recognition counts its analyses. The sampler of `rustnvr-api`
//! reads `/proc` for them every few seconds.
//!
//! Registering is cheap (a lock and a map entry) and never fails the
//! caller: off Linux, or when `/proc` cannot be read, nothing is counted.

use crate::CameraId;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default)]
struct Registry {
    /// Processes (pid) started for a camera.
    processes: HashMap<u32, CameraId>,
    /// Threads (tid of this process) working for a camera.
    threads: HashMap<u32, CameraId>,
    /// Analyses of the object recognition since start: count, time.
    ai: HashMap<CameraId, (u64, Duration)>,
}

static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Registry) -> T) -> T {
    let mut guard = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Registry::default))
}

/// A process or thread counted for a camera until this is dropped.
#[derive(Debug)]
#[must_use = "the registration ends when this is dropped"]
pub struct Registration {
    id: u32,
    thread: bool,
}

impl Drop for Registration {
    fn drop(&mut self) {
        with(|r| {
            if self.thread {
                r.threads.remove(&self.id);
            } else {
                r.processes.remove(&self.id);
            }
        });
    }
}

/// Counts the process `pid` (a child, such as FFmpeg) for `camera` while
/// the result lives. `None` when there is no pid (the process ended).
pub fn process(camera: &CameraId, pid: Option<u32>) -> Option<Registration> {
    let pid = pid?;
    with(|r| r.processes.insert(pid, camera.clone()));
    Some(Registration {
        id: pid,
        thread: false,
    })
}

/// Counts the calling thread for `camera` while the result lives (the
/// recording thread of a camera). `None` when its id cannot be read
/// (`/proc/thread-self`, Linux only).
pub fn this_thread(camera: &CameraId) -> Option<Registration> {
    let link = std::fs::read_link("/proc/thread-self").ok()?;
    let tid: u32 = link.file_name()?.to_str()?.parse().ok()?;
    with(|r| r.threads.insert(tid, camera.clone()));
    Some(Registration {
        id: tid,
        thread: true,
    })
}

/// Records one analysis of the object recognition for `camera`, which
/// took `took`.
pub fn ai_analysis(camera: &CameraId, took: Duration) {
    with(|r| {
        let entry = r.ai.entry(camera.clone()).or_default();
        entry.0 += 1;
        entry.1 += took;
    });
}

/// What is registered now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Processes and the camera each works for.
    pub processes: Vec<(u32, CameraId)>,
    /// Threads of this process and their camera.
    pub threads: Vec<(u32, CameraId)>,
    /// Analyses since start per camera: count, total time.
    pub ai: HashMap<CameraId, (u64, Duration)>,
}

/// A copy of the registry.
pub fn snapshot() -> Snapshot {
    with(|r| Snapshot {
        processes: r.processes.iter().map(|(p, c)| (*p, c.clone())).collect(),
        threads: r.threads.iter().map(|(t, c)| (*t, c.clone())).collect(),
        ai: r.ai.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrations_end_when_dropped() {
        let cam = CameraId::new("usage-test").expect("id");
        let p = process(&cam, Some(4_000_001)).expect("registered");
        assert!(process(&cam, None).is_none());
        assert!(snapshot().processes.contains(&(4_000_001, cam.clone())));
        drop(p);
        assert!(
            !snapshot()
                .processes
                .iter()
                .any(|(pid, _)| *pid == 4_000_001)
        );
        ai_analysis(&cam, Duration::from_millis(80));
        ai_analysis(&cam, Duration::from_millis(20));
        assert_eq!(
            snapshot().ai.get(&cam),
            Some(&(2, Duration::from_millis(100)))
        );
        #[cfg(target_os = "linux")]
        {
            let t = this_thread(&cam).expect("thread id");
            assert_eq!(
                snapshot().threads.iter().filter(|(_, c)| *c == cam).count(),
                1
            );
            drop(t);
            assert!(!snapshot().threads.iter().any(|(_, c)| *c == cam));
        }
    }
}
