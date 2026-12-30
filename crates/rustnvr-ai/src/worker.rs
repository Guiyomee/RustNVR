//! One dedicated thread per built-in engine, which runs every analysis, one
//! at a time.
//!
//! The memory allocator keeps an arena per thread at the size of the largest
//! analysis it ran: analyses spread over the blocking pool kept one per
//! simultaneous analysis (YOLOX-l: 410 MiB loaded, 622 MiB after three at a
//! time, `examples/onnx_memory.rs`). One thread keeps one. A Coral can only
//! be used by one thread of one process anyway. Pictures of cameras moving
//! together wait for each other instead.

use crate::{AiError, BoxFuture};
use rustnvr_core::DetectedObject;

/// Pictures waiting for the model. Each event waits for its answer before
/// sending its next picture, so the queue stays below the number of events
/// in progress; this only bounds a model far too slow for the cameras.
const QUEUE: usize = 16;

/// An engine run on the thread of a [`Worker`].
pub(crate) trait BlockingDetector: Send + 'static {
    /// Objects in `jpeg`, with boxes as fractions of the picture.
    fn detect_blocking(&mut self, jpeg: &[u8]) -> Result<Vec<DetectedObject>, AiError>;
}

type Reply = tokio::sync::oneshot::Sender<Result<Vec<DetectedObject>, AiError>>;

enum Job {
    Detect(Vec<u8>, Reply),
    /// Drop the engine (and the device it holds), then answer.
    Close(tokio::sync::oneshot::Sender<()>),
}

/// The thread of an engine; it stops with the last clone of its sender,
/// or on [`Worker::close`].
pub(crate) struct Worker {
    jobs: std::sync::mpsc::SyncSender<Job>,
}

impl Worker {
    /// Starts the thread `name` for `detector`.
    pub(crate) fn start(name: &str, mut detector: impl BlockingDetector) -> Result<Self, String> {
        let (jobs, queue) = std::sync::mpsc::sync_channel::<Job>(QUEUE);
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                for job in queue {
                    match job {
                        Job::Detect(jpeg, reply) => {
                            let _ = reply.send(detector.detect_blocking(&jpeg));
                        }
                        Job::Close(done) => {
                            drop(detector);
                            let _ = done.send(());
                            return;
                        }
                    }
                }
            })
            .map_err(|e| format!("cannot start the analysis thread: {e}"))?;
        Ok(Self { jobs })
    }

    /// Queues `jpeg` and waits for its analysis.
    pub(crate) fn detect<'a>(
        &'a self,
        jpeg: &'a [u8],
    ) -> BoxFuture<'a, Result<Vec<DetectedObject>, AiError>> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let queued = self
            .jobs
            .try_send(Job::Detect(jpeg.to_vec(), reply))
            .map_err(|e| match e {
                std::sync::mpsc::TrySendError::Full(_) => AiError::Provider(format!(
                    "{QUEUE} pictures already waiting: the model is too slow for the cameras' motion, picture skipped (a lighter model keeps up)"
                )),
                std::sync::mpsc::TrySendError::Disconnected(_) => stopped(),
            });
        Box::pin(async move {
            queued?;
            answer.await.map_err(|_| stopped())?
        })
    }

    /// Lets the pictures already queued finish, then drops the engine and
    /// what it holds (a Coral can be opened by one user only); later
    /// analyses fail. Returns once it is done.
    pub(crate) fn close(&self) -> BoxFuture<'_, ()> {
        let jobs = self.jobs.clone();
        Box::pin(async move {
            let (done, closed) = tokio::sync::oneshot::channel();
            // The queue may be full: wait for room off the async runtime.
            let sent = tokio::task::spawn_blocking(move || jobs.send(Job::Close(done)).is_ok())
                .await
                .unwrap_or(false);
            if sent {
                let _ = closed.await;
            }
        })
    }
}

fn stopped() -> AiError {
    AiError::Provider("analysis thread stopped".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Fake(Arc<AtomicBool>);

    impl BlockingDetector for Fake {
        fn detect_blocking(&mut self, jpeg: &[u8]) -> Result<Vec<DetectedObject>, AiError> {
            Ok(vec![DetectedObject {
                label: format!("{} bytes", jpeg.len()),
                score: 1.0,
                bbox: None,
                zone: None,
                plate: None,
                plate_owner: None,
                by_camera: false,
                parked: false,
            }])
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn analyses_then_releases_the_engine_on_close() {
        let dropped = Arc::new(AtomicBool::new(false));
        let worker = Worker::start("test", Fake(dropped.clone())).expect("worker");
        let found = worker.detect(b"abc").await.expect("analysis");
        assert_eq!(found[0].label, "3 bytes");
        worker.close().await;
        assert!(
            dropped.load(Ordering::SeqCst),
            "engine released before close returns"
        );
        assert!(worker.detect(b"abc").await.is_err());
        // Closing twice is harmless.
        worker.close().await;
    }
}
