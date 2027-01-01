//! Optional object recognition ("AI") on event pictures.
//!
//! RustNVR ships no model and recognition is disabled by default. A provider
//! implements [`ObjectDetector`]: the HTTP API of DeepStack / CodeProject.AI
//! Server, run separately, (`onnx` feature) a YOLOX ONNX model run in
//! process by ONNX Runtime or tract ([`onnx`]), or (`edgetpu` feature) an
//! SSD model run on a Google Coral ([`edgetpu`]).

#[cfg(feature = "onnx")]
pub mod cuda;
#[cfg(feature = "edgetpu")]
pub mod edgetpu;
#[cfg(feature = "onnx")]
pub mod faces;
#[cfg(feature = "onnx")]
pub mod intel_driver;
#[cfg(any(feature = "onnx", feature = "edgetpu"))]
mod labels;
pub mod models;
#[cfg(feature = "onnx")]
pub mod onnx;
#[cfg(feature = "onnx")]
pub mod openvino;
#[cfg(feature = "onnx")]
mod ort_engine;
#[cfg(any(feature = "onnx", feature = "edgetpu"))]
mod picture;
#[cfg(feature = "onnx")]
pub use ort_engine::{Accelerator, Provider, loaded_library, set_accelerator};
#[cfg(feature = "onnx")]
pub mod plates;
pub mod vision;
#[cfg(any(feature = "onnx", feature = "edgetpu"))]
mod worker;

use rustnvr_core::config::{AiConfig, AiNight, AiProviderConfig};
use rustnvr_core::{DetectedObject, Secret};
use serde::Deserialize;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A boxed future, for providers used as trait objects.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Why an analysis failed.
#[derive(Debug, thiserror::Error)]
pub enum AiError {
    /// The provider could not be reached or answered with an HTTP error.
    #[error("provider unreachable: {0}")]
    Unreachable(String),
    /// The provider answered but reported a failure or an unreadable reply.
    #[error("provider error: {0}")]
    Provider(String),
    /// No answer within the configured delay.
    #[error("no answer within {0:?}")]
    Timeout(Duration),
    /// The provider answered with a redirect (its HTTP status), not followed.
    #[error(
        "the provider redirects to another address (HTTP {0}), not followed: set the final one"
    )]
    Redirected(u16),
}

/// Recognizes objects in a JPEG picture.
pub trait ObjectDetector: Send + Sync {
    /// Short provider name, for logs and the interface.
    fn name(&self) -> &str;
    /// Objects found in `jpeg`, with boxes as fractions of the picture.
    fn detect<'a>(&'a self, jpeg: &'a [u8]) -> BoxFuture<'a, Result<Vec<DetectedObject>, AiError>>;
    /// Where the analyses run (`CPU`, `GPU`…), when known: fixed for the
    /// built-in recognition, as reported by the last answer of a server.
    fn device(&self) -> Option<String> {
        None
    }
    /// Releases what the provider holds (a Coral can be opened by one user
    /// only), once the analyses already queued are done; later analyses
    /// fail. Nothing to do for most providers.
    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// How the analyses of an [`Analyzer`] went lately.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AiHealth {
    /// Analyses that failed in a row (0 after a success).
    pub failures: u32,
    /// Error of the last failure, while they fail.
    pub error: Option<String>,
    /// When the first of these failures happened.
    pub failing_since: Option<Instant>,
    /// When an analysis last succeeded.
    pub last_ok: Option<Instant>,
}

impl AiHealth {
    fn record<T>(&mut self, result: &Result<T, AiError>, now: Instant) {
        match result {
            Ok(_) => {
                *self = AiHealth {
                    last_ok: Some(now),
                    ..AiHealth::default()
                };
            }
            Err(e) => {
                self.failures = self.failures.saturating_add(1);
                self.error = Some(e.to_string());
                self.failing_since.get_or_insert(now);
            }
        }
    }
}

/// A provider with the filters of the configuration.
#[derive(Clone)]
pub struct Analyzer {
    detector: Arc<dyn ObjectDetector>,
    min_score: f32,
    /// A higher confidence at night, if set.
    night: Option<AiNight>,
    labels: Vec<String>,
    timeout: Duration,
    max_pictures: u32,
    interval: Duration,
    /// Then one picture every so often while the event lasts.
    watch: Option<Duration>,
    /// Shared by the clones of this analyzer.
    health: Arc<Mutex<AiHealth>>,
}

impl std::fmt::Debug for Analyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Analyzer")
            .field("provider", &self.detector.name())
            .finish_non_exhaustive()
    }
}

impl Analyzer {
    /// Analyzer for `config`; `None` when no provider is configured.
    pub fn from_config(
        config: &AiConfig,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, String> {
        let detector: Arc<dyn ObjectDetector> = match &config.provider {
            None => return Ok(None),
            Some(AiProviderConfig::DeepstackHttp { url, api_key_env }) => {
                let api_key = match api_key_env {
                    Some(var) => Some(Secret::new(env(var).ok_or_else(|| {
                        format!("ai.provider.api_key_env: environment variable {var:?} is not set")
                    })?)),
                    None => None,
                };
                Arc::new(DeepStackHttp::new(
                    url,
                    api_key,
                    // The lowest of the day and night thresholds: the
                    // filters keep what the time of day needs.
                    config
                        .night
                        .as_ref()
                        .map_or(config.min_score, |n| n.min_score.min(config.min_score)),
                    config.timeout(),
                )?)
            }
            #[cfg(feature = "onnx")]
            Some(AiProviderConfig::Onnx { model, .. }) => {
                let started = std::time::Instant::now();
                let detector = onnx::OnnxDetector::load(model)?;
                tracing::info!(
                    model = %model.display(),
                    input = detector.input_size(),
                    engine = detector.engine(),
                    device = detector.device(),
                    threads = detector.threads(),
                    library = detector.library().map(|p| p.display().to_string()),
                    ms = started.elapsed().as_millis() as u64,
                    "object recognition model loaded"
                );
                Arc::new(onnx::SharedOnnx::new(detector)?)
            }
            #[cfg(not(feature = "onnx"))]
            Some(AiProviderConfig::Onnx { .. }) => {
                return Err(
                    "ai.provider onnx: this RustNVR was built without the `onnx` feature"
                        .to_owned(),
                );
            }
            #[cfg(feature = "edgetpu")]
            Some(AiProviderConfig::Edgetpu { model, device }) => {
                let started = std::time::Instant::now();
                let detector = edgetpu::EdgeTpuDetector::load(model, device.as_deref())?;
                tracing::info!(
                    model = %model.display(),
                    device = detector.device(),
                    input = ?detector.input_size(),
                    libraries = detector.libraries(),
                    ms = started.elapsed().as_millis() as u64,
                    "object recognition model loaded"
                );
                Arc::new(edgetpu::SharedEdgeTpu::new(detector)?)
            }
            #[cfg(not(feature = "edgetpu"))]
            Some(AiProviderConfig::Edgetpu { .. }) => {
                return Err(
                    "ai.provider edgetpu: this RustNVR was built without the `edgetpu` feature"
                        .to_owned(),
                );
            }
        };
        Ok(Some(Self {
            max_pictures: config.max_pictures.max(1),
            night: config.night.clone(),
            interval: Duration::from_secs(config.interval_seconds.max(1)),
            watch: (config.watch_seconds > 0).then(|| Duration::from_secs(config.watch_seconds)),
            ..Self::new(
                detector,
                config.min_score,
                config.labels.clone(),
                config.timeout(),
            )
        }))
    }

    /// Analyzer around any provider.
    pub fn new(
        detector: Arc<dyn ObjectDetector>,
        min_score: f32,
        labels: Vec<String>,
        timeout: Duration,
    ) -> Self {
        Self {
            detector,
            min_score,
            night: None,
            labels,
            timeout,
            max_pictures: 1,
            interval: Duration::from_secs(3),
            watch: None,
            health: Arc::default(),
        }
    }

    /// How its analyses of events and crossings went lately (the tests of
    /// the settings do not count).
    pub fn health(&self) -> AiHealth {
        self.health
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Pictures to analyse per event at most, and the delay between them.
    pub fn schedule(&self) -> (u32, Duration) {
        (self.max_pictures, self.interval)
    }

    /// After those pictures, the delay between two pictures while the event
    /// lasts and nothing is recognized; `None`: no more pictures.
    pub fn watch(&self) -> Option<Duration> {
        self.watch
    }

    /// Provider name.
    pub fn provider(&self) -> &str {
        self.detector.name()
    }

    /// Where the analyses run (`CPU`, `GPU`…), when known.
    pub fn device(&self) -> Option<String> {
        self.detector.device()
    }

    /// Releases the device of the provider (a Coral) once the analyses
    /// already queued are done, before another analyzer opens it; this
    /// analyzer and its clones then fail.
    pub async fn close(&self) {
        self.detector.close().await;
    }

    /// Objects in `jpeg` that pass the filters, most confident first.
    /// `night_vision`: whether the camera films in night vision, when known
    /// (the night threshold may follow it).
    pub async fn analyze(
        &self,
        jpeg: &[u8],
        night_vision: Option<bool>,
    ) -> Result<Vec<DetectedObject>, AiError> {
        self.analyze_at_minute(jpeg, local_minute(), night_vision)
            .await
    }

    /// As [`Self::analyze`], with the confidence of the time `at_ms` (a
    /// picture analysed again later keeps the threshold of its own time).
    pub async fn analyze_as_of(
        &self,
        jpeg: &[u8],
        at_ms: i64,
        night_vision: Option<bool>,
    ) -> Result<Vec<DetectedObject>, AiError> {
        self.analyze_at_minute(jpeg, minute_of(at_ms), night_vision)
            .await
    }

    async fn analyze_at_minute(
        &self,
        jpeg: &[u8],
        minute: u16,
        night_vision: Option<bool>,
    ) -> Result<Vec<DetectedObject>, AiError> {
        let found = self.detect_all(jpeg).await;
        self.health
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record(&found, Instant::now());
        Ok(self.filter(found?, minute, night_vision))
    }

    /// Everything the provider finds in `jpeg`, before the filters (to try
    /// the settings), most confident first.
    pub async fn detect_all(&self, jpeg: &[u8]) -> Result<Vec<DetectedObject>, AiError> {
        let mut found = tokio::time::timeout(self.timeout, self.detector.detect(jpeg))
            .await
            .map_err(|_| AiError::Timeout(self.timeout))??;
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(found)
    }

    fn min_score_at(&self, minute: u16, night_vision: Option<bool>) -> f32 {
        match &self.night {
            Some(n) if n.is_night(minute, night_vision) => n.min_score,
            _ => self.min_score,
        }
    }

    /// Whether `o` passes the confidence (of this time of day, or of the
    /// camera's night vision) and label filters.
    pub fn keeps(&self, o: &DetectedObject, night_vision: Option<bool>) -> bool {
        self.keeps_at(o, local_minute(), night_vision)
    }

    fn keeps_at(&self, o: &DetectedObject, minute: u16, night_vision: Option<bool>) -> bool {
        o.score >= self.min_score_at(minute, night_vision)
            && (self.labels.is_empty() || self.labels.iter().any(|l| l == &o.label))
    }

    fn filter(
        &self,
        objects: Vec<DetectedObject>,
        minute: u16,
        night_vision: Option<bool>,
    ) -> Vec<DetectedObject> {
        let mut kept: Vec<DetectedObject> = objects
            .into_iter()
            .filter(|o| self.keeps_at(o, minute, night_vision))
            .collect();
        kept.sort_by(|a, b| b.score.total_cmp(&a.score));
        kept
    }
}

/// Minute of the day now (0..1440), in the local time of the server.
fn local_minute() -> u16 {
    let now = jiff::ZonedDateTime::now();
    u16::try_from(i32::from(now.hour()) * 60 + i32::from(now.minute())).unwrap_or(0)
}

/// Minute of the day (0..1440) of `at_ms`, in the local time of the server.
fn minute_of(at_ms: i64) -> u16 {
    match jiff::Timestamp::from_millisecond(at_ms) {
        Ok(at) => {
            let local = at.to_zoned_datetime(jiff::tz::TimeZone::system());
            u16::try_from(i32::from(local.hour()) * 60 + i32::from(local.minute())).unwrap_or(0)
        }
        Err(_) => local_minute(),
    }
}

/// Client of the DeepStack / CodeProject.AI Server object detection API:
/// `POST <url>/v1/vision/detection`, multipart field `image`.
pub struct DeepStackHttp {
    client: reqwest::Client,
    endpoint: String,
    /// Shown in logs instead of the URL.
    host: String,
    api_key: Option<Secret>,
    min_confidence: f32,
    /// `inferenceDevice` of the last answer (CodeProject.AI; DeepStack does
    /// not tell).
    last_device: std::sync::Mutex<Option<String>>,
}

#[derive(Deserialize)]
struct DeepStackReply {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    predictions: Vec<DeepStackPrediction>,
    #[serde(default)]
    error: Option<String>,
    /// CodeProject.AI: `CPU`, `GPU`, `GPU (CUDA)`…
    #[serde(default, rename = "inferenceDevice")]
    inference_device: Option<String>,
}

#[derive(Deserialize)]
struct DeepStackPrediction {
    label: String,
    confidence: f32,
    #[serde(default)]
    x_min: Option<f32>,
    #[serde(default)]
    y_min: Option<f32>,
    #[serde(default)]
    x_max: Option<f32>,
    #[serde(default)]
    y_max: Option<f32>,
}

impl DeepStackHttp {
    /// Client for the service at `url` (base URL, without the API path).
    pub fn new(
        url: &str,
        api_key: Option<Secret>,
        min_confidence: f32,
        timeout: Duration,
    ) -> Result<Self, String> {
        let parsed = reqwest::Url::parse(url).map_err(|_| "ai.provider.url is not a URL")?;
        let host = match (parsed.host_str(), parsed.port_or_known_default()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            _ => return Err("ai.provider.url has no host".to_owned()),
        };
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(timeout.min(Duration::from_secs(5)))
            // The address is set by an administrator: no redirection to
            // somewhere else, which would also get this address (it may
            // hold a key) as the referer.
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .build()
            .map_err(|e| format!("HTTP client: {}", e.without_url()))?;
        Ok(Self {
            client,
            endpoint: format!("{}/v1/vision/detection", url.trim_end_matches('/')),
            host,
            api_key,
            min_confidence,
            last_device: std::sync::Mutex::new(None),
        })
    }

    async fn request(&self, jpeg: &[u8]) -> Result<Vec<DetectedObject>, AiError> {
        // Errors never carry the URL (it may hold a key in its query).
        let http = |e: reqwest::Error| {
            AiError::Unreachable(format!("{} ({})", e.without_url(), self.host))
        };
        let image = reqwest::multipart::Part::bytes(jpeg.to_vec())
            .file_name("event.jpg")
            .mime_str("image/jpeg")
            .map_err(http)?;
        let mut form = reqwest::multipart::Form::new()
            .part("image", image)
            .text("min_confidence", self.min_confidence.to_string());
        if let Some(key) = &self.api_key {
            form = form.text("api_key", key.expose().to_owned());
        }
        let response = self
            .client
            .post(&self.endpoint)
            .multipart(form)
            .send()
            .await
            .map_err(http)?;
        if response.status().is_redirection() {
            return Err(AiError::Redirected(response.status().as_u16()));
        }
        let response = response.error_for_status().map_err(http)?;
        // A list of objects fits in a few KiB; a longer reply is refused.
        let (body, cut) = read_capped(response, MAX_REPLY)
            .await
            .map_err(|e| AiError::Provider(format!("unreadable reply: {}", e.without_url())))?;
        if cut {
            return Err(AiError::Provider("reply too large".to_owned()));
        }
        let reply: DeepStackReply = serde_json::from_slice(&body)
            .map_err(|e| AiError::Provider(format!("unreadable reply: {e}")))?;
        if !reply.success {
            return Err(AiError::Provider(
                reply.error.unwrap_or_else(|| "success = false".to_owned()),
            ));
        }
        if let Some(device) = reply.inference_device.filter(|d| !d.trim().is_empty()) {
            // A short, plain value only (it is shown in the interface).
            let device: String = device.trim().chars().take(40).collect();
            *self.last_device.lock().unwrap_or_else(|e| e.into_inner()) = Some(device);
        }
        let size = jpeg_size(jpeg);
        Ok(reply
            .predictions
            .into_iter()
            .map(|p| DetectedObject {
                bbox: match (size, p.x_min, p.y_min, p.x_max, p.y_max) {
                    (Some((w, h)), Some(x0), Some(y0), Some(x1), Some(y1)) => {
                        let (w, h) = (w as f32, h as f32);
                        Some([x0 / w, y0 / h, x1 / w, y1 / h].map(|v| v.clamp(0.0, 1.0)))
                    }
                    _ => None,
                },
                label: p.label,
                score: p.confidence,
                zone: None,
                plate: None,
                plate_owner: None,
                by_camera: false,
                parked: false,
            })
            .collect())
    }
}

impl ObjectDetector for DeepStackHttp {
    fn name(&self) -> &str {
        "deepstack_http"
    }

    fn detect<'a>(&'a self, jpeg: &'a [u8]) -> BoxFuture<'a, Result<Vec<DetectedObject>, AiError>> {
        Box::pin(self.request(jpeg))
    }

    fn device(&self) -> Option<String> {
        self.last_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Test pattern (320×240) sent by [`probe`].
const PROBE_JPEG: &[u8] = include_bytes!("probe.jpg");

/// What [`probe`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeReport {
    /// Time of the analysis, network included.
    pub ms: u64,
    /// Where it ran (`CPU`, `GPU`…), when the server tells (CodeProject.AI).
    pub device: Option<String>,
    /// Objects the server found on the test pattern (usually none).
    pub objects: usize,
}

/// Checks that a DeepStack / CodeProject.AI server answers at `url` and
/// that its object detection works, by analysing a test pattern. Nothing is
/// stored.
pub async fn probe(
    url: &str,
    api_key: Option<Secret>,
    timeout: Duration,
) -> Result<ProbeReport, AiError> {
    let server = DeepStackHttp::new(url, api_key, 0.5, timeout).map_err(AiError::Provider)?;
    let started = std::time::Instant::now();
    let found = tokio::time::timeout(timeout, server.request(PROBE_JPEG))
        .await
        .map_err(|_| AiError::Timeout(timeout))??;
    Ok(ProbeReport {
        ms: started.elapsed().as_millis() as u64,
        device: server.device(),
        objects: found.len(),
    })
}

/// Width and height of a JPEG picture, from its frame header.
pub fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    if jpeg.get(..2)? != [0xff, 0xd8] {
        return None;
    }
    let mut pos = 2;
    loop {
        if *jpeg.get(pos)? != 0xff {
            return None;
        }
        let marker = *jpeg.get(pos + 1)?;
        if marker == 0xff {
            pos += 1; // fill byte
            continue;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            pos += 2; // no length
            continue;
        }
        let len = usize::from(u16::from_be_bytes([
            *jpeg.get(pos + 2)?,
            *jpeg.get(pos + 3)?,
        ]));
        // Start of frame markers, except DHT (C4), JPG (C8) and DAC (CC).
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let h = u16::from_be_bytes([*jpeg.get(pos + 5)?, *jpeg.get(pos + 6)?]);
            let w = u16::from_be_bytes([*jpeg.get(pos + 7)?, *jpeg.get(pos + 8)?]);
            return Some((u32::from(w), u32::from(h)));
        }
        if marker == 0xda || len < 2 {
            return None; // image data before any frame header
        }
        pos += 2 + len;
    }
}

/// Largest reply read from an HTTP provider.
const MAX_REPLY: usize = 1 << 20;

/// Reads at most `max` bytes of `response`. The flag is true when the body
/// was longer and has been cut: a server cannot make us hold an endless reply.
async fn read_capped(
    mut response: reqwest::Response,
    max: usize,
) -> Result<(Vec<u8>, bool), reqwest::Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        let room = max - body.len();
        if chunk.len() > room {
            body.extend_from_slice(&chunk[..room]);
            return Ok((body, true));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((body, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::config::AiNightWhen;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A minimal JPEG header: SOI, an APP0 segment, SOF0 for 320×240.
    fn jpeg() -> Vec<u8> {
        let mut j = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00];
        j.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0xf0, 0x01, 0x40]);
        j.extend_from_slice(&[0; 9]);
        j.extend_from_slice(&[0xff, 0xd9]);
        j
    }

    struct Nothing;
    impl ObjectDetector for Nothing {
        fn name(&self) -> &str {
            "nothing"
        }
        fn detect<'a>(
            &'a self,
            _jpeg: &'a [u8],
        ) -> BoxFuture<'a, Result<Vec<DetectedObject>, AiError>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    /// Fails while its switch is on.
    struct Flaky(std::sync::atomic::AtomicBool);
    impl ObjectDetector for Flaky {
        fn name(&self) -> &str {
            "flaky"
        }
        fn detect<'a>(
            &'a self,
            _jpeg: &'a [u8],
        ) -> BoxFuture<'a, Result<Vec<DetectedObject>, AiError>> {
            let fail = self.0.load(std::sync::atomic::Ordering::Relaxed);
            Box::pin(async move {
                if fail {
                    Err(AiError::Unreachable("connection refused".into()))
                } else {
                    Ok(Vec::new())
                }
            })
        }
    }

    #[tokio::test]
    async fn failures_in_a_row_are_counted_until_a_success() {
        let flaky = Arc::new(Flaky(true.into()));
        let analyzer = Analyzer::new(flaky.clone(), 0.5, Vec::new(), Duration::from_secs(5));
        assert_eq!(analyzer.health(), AiHealth::default());
        let copy = analyzer.clone();
        for _ in 0..3 {
            assert!(copy.analyze(&jpeg(), None).await.is_err());
        }
        // Shared by the clones.
        let h = analyzer.health();
        assert_eq!(h.failures, 3);
        assert_eq!(
            h.error.as_deref(),
            Some("provider unreachable: connection refused")
        );
        assert!(h.failing_since.is_some() && h.last_ok.is_none());
        flaky.0.store(false, std::sync::atomic::Ordering::Relaxed);
        assert!(analyzer.analyze(&jpeg(), None).await.is_ok());
        let h = analyzer.health();
        assert_eq!((h.failures, h.error, h.failing_since), (0, None, None));
        assert!(h.last_ok.is_some());
        // The tests of the settings do not count.
        flaky.0.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(analyzer.detect_all(&jpeg()).await.is_err());
        assert_eq!(analyzer.health().failures, 0);
    }

    #[test]
    fn a_picture_analysed_again_keeps_the_threshold_of_its_time() {
        let mut analyzer = Analyzer::new(
            Arc::new(Nothing),
            0.5,
            vec!["car".into()],
            Duration::from_secs(5),
        );
        analyzer.night = Some(AiNight {
            min_score: 0.6,
            when: AiNightWhen::NightVision,
            from: "20:00".into(),
            to: "07:00".into(),
        });
        let car = vec![DetectedObject {
            label: "car".into(),
            score: 0.51,
            bbox: None,
            zone: None,
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        }];
        let late = 23 * 60 + 38;
        // Live at 23:38, the camera filming in colour: the day threshold.
        assert_eq!(analyzer.filter(car.clone(), late, Some(false)).len(), 1);
        // Night vision unknown: the hours, so the night threshold.
        assert!(analyzer.filter(car.clone(), late, None).is_empty());
        // The minute of a picture is its own local time, not now.
        let at = jiff::civil::date(2026, 12, 4)
            .at(23, 38, 55, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .expect("local time");
        assert_eq!(minute_of(at.timestamp().as_millisecond()), late);
    }

    #[test]
    fn a_higher_confidence_is_needed_at_night() {
        let mut analyzer = Analyzer::new(
            Arc::new(Nothing),
            0.5,
            vec!["person".into()],
            Duration::from_secs(5),
        );
        analyzer.night = Some(AiNight {
            min_score: 0.8,
            when: AiNightWhen::Hours,
            from: "20:00".into(),
            to: "07:00".into(),
        });
        let person = |score| DetectedObject {
            label: "person".into(),
            score,
            bbox: None,
            zone: None,
            plate: None,
            plate_owner: None,
            by_camera: false,
            parked: false,
        };
        let at = |h: u16, m: u16| h * 60 + m;
        // Day: 0.6 is enough; night (across midnight): it is not.
        assert!(analyzer.keeps_at(&person(0.6), at(12, 0), None));
        assert!(analyzer.keeps_at(&person(0.6), at(19, 59), None));
        assert!(!analyzer.keeps_at(&person(0.6), at(20, 0), None));
        assert!(!analyzer.keeps_at(&person(0.6), at(3, 0), None));
        assert!(analyzer.keeps_at(&person(0.85), at(3, 0), None));
        assert!(analyzer.keeps_at(&person(0.6), at(7, 0), None));
        assert_eq!(analyzer.min_score_at(at(23, 30), None), 0.8);
        // A night within the day (a dark garage, 13:00-15:00).
        analyzer.night = Some(AiNight {
            min_score: 0.9,
            when: AiNightWhen::Hours,
            from: "13:00".into(),
            to: "15:00".into(),
        });
        assert_eq!(analyzer.min_score_at(at(14, 0), None), 0.9);
        assert_eq!(analyzer.min_score_at(at(15, 0), None), 0.5);
        // Following the camera's night vision; the hours while not known.
        analyzer.night = Some(AiNight {
            min_score: 0.8,
            when: AiNightWhen::NightVision,
            from: "20:00".into(),
            to: "07:00".into(),
        });
        assert_eq!(analyzer.min_score_at(at(12, 0), Some(true)), 0.8);
        assert_eq!(analyzer.min_score_at(at(23, 0), Some(false)), 0.5);
        assert_eq!(analyzer.min_score_at(at(23, 0), None), 0.8);
        assert!(!analyzer.keeps_at(&person(0.6), at(12, 0), Some(true)));
        // Without a night: the day threshold all the time.
        analyzer.night = None;
        assert_eq!(analyzer.min_score_at(at(2, 0), None), 0.5);
        assert!(local_minute() < 1440);
    }

    #[test]
    fn reads_jpeg_size() {
        assert_eq!(jpeg_size(&jpeg()), Some((320, 240)));
        assert_eq!(jpeg_size(b"not a jpeg"), None);
        assert_eq!(jpeg_size(&[0xff, 0xd8, 0xff, 0xda, 0, 2]), None);
    }

    /// Serves one HTTP request with `reply`; returns the request it received.
    async fn one_shot_server(
        status: &'static str,
        reply: &'static str,
    ) -> (String, tokio::task::JoinHandle<Vec<u8>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let task = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.expect("accept");
            let mut req = Vec::new();
            let mut buf = [0u8; 4096];
            // Read the headers, then the announced body.
            loop {
                let n = s.read(&mut buf).await.expect("read");
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if req.len() >= end + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            s.write_all(resp.as_bytes()).await.expect("write");
            req
        });
        (url, task)
    }

    #[tokio::test]
    async fn calls_deepstack_api_and_filters() {
        let (url, server) = one_shot_server(
            "200 OK",
            r#"{"success":true,"predictions":[
                {"label":"car","confidence":0.55,"x_min":0,"y_min":0,"x_max":32,"y_max":24},
                {"label":"person","confidence":0.91,"x_min":160,"y_min":120,"x_max":320,"y_max":240},
                {"label":"dog","confidence":0.3,"x_min":0,"y_min":0,"x_max":1,"y_max":1}],
                "inferenceMs":12,"inferenceDevice":"GPU"}"#,
        )
        .await;
        let config = AiConfig {
            provider: Some(AiProviderConfig::DeepstackHttp {
                url: format!("{url}/"),
                api_key_env: Some("KEY".into()),
            }),
            min_score: 0.5,
            labels: vec!["person".into(), "car".into()],
            timeout_seconds: 5,
            max_pictures: 4,
            interval_seconds: 2,
            watch_seconds: 60,
            keep_pictures: false,
            plates: false,
            zoom: true,
            night: None,
            known_plates: Vec::new(),
            vision: None,
            faces: false,
        };
        let analyzer = Analyzer::from_config(&config, |_| Some("s3cret".into()))
            .expect("config")
            .expect("enabled");
        assert_eq!(analyzer.provider(), "deepstack_http");
        assert_eq!(analyzer.device(), None, "unknown before the first answer");
        assert_eq!(analyzer.schedule(), (4, Duration::from_secs(2)));
        assert_eq!(analyzer.watch(), Some(Duration::from_secs(60)));
        let found = analyzer.analyze(&jpeg(), None).await.expect("analyze");
        assert_eq!(
            found.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(),
            ["person", "car"]
        );
        assert_eq!(found[0].bbox, Some([0.5, 0.5, 1.0, 1.0]));
        assert_eq!(analyzer.device().as_deref(), Some("GPU"));
        assert_eq!(found[1].bbox, Some([0.0, 0.0, 0.1, 0.1]));

        let req = String::from_utf8_lossy(&server.await.expect("server")).to_string();
        assert!(
            req.starts_with("POST /v1/vision/detection HTTP/1.1"),
            "{req}"
        );
        assert!(req.contains("name=\"image\"; filename=\"event.jpg\""));
        assert!(req.contains("Content-Type: image/jpeg"));
        assert!(req.contains("name=\"min_confidence\"\r\n\r\n0.5"));
        assert!(req.contains("name=\"api_key\"\r\n\r\ns3cret"));
    }

    #[tokio::test]
    async fn reports_provider_failures() {
        let (url, _server) =
            one_shot_server("200 OK", r#"{"success":false,"error":"model not loaded"}"#).await;
        let d = DeepStackHttp::new(&url, None, 0.4, Duration::from_secs(5)).expect("client");
        let err = d.detect(&jpeg()).await.expect_err("failure");
        assert_eq!(err.to_string(), "provider error: model not loaded");

        let (url, _server) = one_shot_server("500 Internal Server Error", "{}").await;
        let d = DeepStackHttp::new(&url, None, 0.4, Duration::from_secs(5)).expect("client");
        let err = d.detect(&jpeg()).await.expect_err("http error");
        assert!(matches!(err, AiError::Unreachable(_)), "{err}");
        assert!(!err.to_string().contains("http://"), "{err}");
    }

    #[tokio::test]
    async fn probes_a_server_with_the_test_pattern() {
        assert_eq!(jpeg_size(PROBE_JPEG), Some((320, 240)));
        let (url, server) = one_shot_server(
            "200 OK",
            r#"{"success":true,"predictions":[],"inferenceDevice":"CPU","inferenceMs":40}"#,
        )
        .await;
        let report = probe(&url, None, Duration::from_secs(5))
            .await
            .expect("probe");
        assert_eq!((report.device.as_deref(), report.objects), (Some("CPU"), 0));
        let request = server.await.expect("server");
        let text = String::from_utf8_lossy(&request);
        assert!(text.starts_with("POST /v1/vision/detection "), "{text}");
        assert!(text.contains("name=\"image\""));

        // No server there.
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = closed.local_addr().expect("addr");
        drop(closed);
        let err = probe(&format!("http://{addr}"), None, Duration::from_secs(5))
            .await
            .expect_err("nothing listening");
        assert!(matches!(err, AiError::Unreachable(_)), "{err}");
        assert!(
            probe("pas une adresse", None, Duration::from_secs(1))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        // The server a redirect leads to: it must never be called.
        let other = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let target = other.local_addr().expect("addr");
        for status in ["302 Found", "307 Temporary Redirect"] {
            let status = format!("{status}\r\nlocation: http://{target}/k3y");
            let (url, server) = one_shot_server(status.leak(), "{}").await;
            let err = probe(&url, Some(Secret::new("k3y")), Duration::from_secs(5))
                .await
                .expect_err("a redirect is a failure");
            server.await.expect("server");
            assert!(matches!(err, AiError::Redirected(302 | 307)), "{err}");
            assert!(!err.to_string().contains("k3y"), "{err}");
        }
        let called = tokio::time::timeout(Duration::from_millis(300), other.accept()).await;
        assert!(called.is_err(), "the other server was called");
    }

    #[test]
    fn disabled_without_provider() {
        assert!(
            Analyzer::from_config(&AiConfig::default(), |_| None)
                .expect("ok")
                .is_none()
        );
    }
}
