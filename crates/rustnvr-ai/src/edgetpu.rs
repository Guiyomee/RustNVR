//! Built-in recognition on a Google Coral (Edge TPU, USB or PCIe): an SSD
//! model compiled for the Edge TPU (`*_edgetpu.tflite`, by default
//! SSDLite MobileDet COCO, the model of Frigate), run by TensorFlow Lite with
//! the Edge TPU delegate of libedgetpu (both loaded at start by
//! `rustnvr-tflite`, nothing linked).
//!
//! The `device` setting has the same meaning as in Frigate and pycoral:
//! `usb`, `usb:0`, `pci`, `pci:1`, or nothing for the first Edge TPU found.
//! `cpu` runs the model on the processor without the Coral (the twin of the
//! model without `_edgetpu`, to compare or test).
//!
//! Pre/post-processing (as in pycoral's `detect.py`): the picture is
//! stretched to the input (320×320 for MobileDet), RGB, uint8 (int8 models:
//! minus 128); the 4 outputs of `TFLite_Detection_PostProcess` are boxes
//! `[ymin, xmin, ymax, xmax]` as fractions, classes (COCO-91 ids), scores
//! and count.
//!
//! A Coral can be opened by one user only: the engine runs on one thread
//! ([`crate::worker`]) and is released by [`crate::ObjectDetector::close`]
//! before another one opens it. When an analysis fails (Coral unplugged),
//! the interpreter is dropped and opened again at a later picture, waiting
//! longer and longer between attempts (Frigate has to be restarted).

use crate::{AiError, BoxFuture, ObjectDetector};
use rustnvr_core::DetectedObject;
use rustnvr_tflite::{Bus, Delegate, Element, Interpreter, OpenError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Candidates below this score are dropped (the configured `min_score`
/// filters afterwards).
const CANDIDATE_SCORE: f32 = 0.2;

/// First and longest wait before opening the Coral again after a failure.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_LONGEST: Duration = Duration::from_secs(120);

/// Which Edge TPU to use, from the `device` setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The first Edge TPU found.
    Any,
    /// `usb`, `usb:1`, `pci`, `pci:0`: passed to libedgetpu as is.
    Device(String),
    /// No Edge TPU: TensorFlow Lite on the processor.
    Cpu,
}

impl Target {
    /// Parses the `device` setting (see the module documentation).
    pub fn parse(device: Option<&str>) -> Result<Self, String> {
        let Some(d) = device.map(str::trim).filter(|d| !d.is_empty()) else {
            return Ok(Self::Any);
        };
        if d == "cpu" {
            return Ok(Self::Cpu);
        }
        let (bus, index) = match d.split_once(':') {
            Some((bus, index)) => (bus, Some(index)),
            None => (d, None),
        };
        if matches!(bus, "usb" | "pci") && index.is_none_or(|i| i.parse::<u8>().is_ok()) {
            Ok(Self::Device(d.to_owned()))
        } else {
            Err(format!(
                "ai.provider.device {d:?}: expected usb, usb:0, pci, pci:0 or cpu"
            ))
        }
    }

    fn delegate(&self) -> Delegate<'_> {
        match self {
            Self::Any => Delegate::EdgeTpu(None),
            Self::Device(d) => Delegate::EdgeTpu(Some(d)),
            Self::Cpu => Delegate::None,
        }
    }
}

/// Threads of TensorFlow Lite for the operations left on the processor (the
/// final selection of boxes on a Coral; everything with `cpu`).
fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
}

/// TensorFlow Lite and libedgetpu, loaded once: their versions and where
/// they are, or why they cannot be loaded.
pub fn runtime() -> Result<String, String> {
    let (tflite, tflite_version) = rustnvr_tflite::tflite_library()?;
    let (edgetpu, edgetpu_version) = rustnvr_tflite::edgetpu_library()?;
    Ok(format!(
        "TensorFlow Lite {tflite_version} ({}), libedgetpu{} ({})",
        tflite.display(),
        edgetpu_version
            .map(|v| format!(" {}", v.chars().take(80).collect::<String>()))
            .unwrap_or_default(),
        edgetpu.display()
    ))
}

/// An open SSD model and its input.
struct Session {
    interpreter: Interpreter,
    width: usize,
    height: usize,
    int8: bool,
}

impl Session {
    fn open(model: &Path, target: &Target) -> Result<Self, String> {
        let interpreter =
            Interpreter::open(model, target.delegate(), threads()).map_err(|e| match e {
                OpenError::Device { ref present, .. } if present.is_empty() => format!(
                    "no Coral (Edge TPU) found: is it plugged in, and passed to the container or LXC (/dev/bus/usb, /dev/apex_0)? ({e})"
                ),
                OpenError::Device { .. } => format!(
                    "{e}: is the Coral used by another program (Frigate, CodeProject.AI), or is it another device?"
                ),
                OpenError::Prepare
                    if *target == Target::Cpu
                        && model.to_string_lossy().contains("_edgetpu") =>
                {
                    format!(
                        "{} is compiled for the Edge TPU: it needs the Coral (device = \"cpu\" takes the model without _edgetpu)",
                        model.display()
                    )
                }
                OpenError::Prepare => format!(
                    "TensorFlow Lite cannot run the model {} (TensorFlow Lite and libedgetpu versions must match: 2.17.1)",
                    model.display()
                ),
                other => other.to_string(),
            })?;
        let not_ssd = || {
            format!(
                "{}: not an SSD detection model (expected one 1×H×W×3 uint8 or int8 input and the 4 outputs of TFLite_Detection_PostProcess)",
                model.display()
            )
        };
        if interpreter.counts() != (1, 4) {
            return Err(not_ssd());
        }
        match interpreter.input(0) {
            Some((dims, kind @ (Element::U8 | Element::I8))) => match dims.as_slice() {
                [1, h, w, 3] if *h > 0 && *w > 0 => Ok(Self {
                    width: *w,
                    height: *h,
                    int8: kind == Element::I8,
                    interpreter,
                }),
                _ => Err(not_ssd()),
            },
            _ => Err(not_ssd()),
        }
    }

    /// Runs the model on the `rgb` picture (`width`×`height`).
    fn run(&mut self, rgb: &[u8], width: usize, height: usize) -> Result<Vec<Vec<f32>>, String> {
        let mut input = crate::picture::stretch_rgb(rgb, width, height, self.width, self.height);
        if self.int8 {
            for v in &mut input {
                *v ^= 0x80;
            }
        }
        self.interpreter.run(&input)
    }
}

/// One detection of the SSD outputs, before labels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Found {
    class: usize,
    score: f32,
    /// `[x0, y0, x1, y1]`, fractions of the picture.
    bbox: [f32; 4],
}

/// Reads the outputs of `TFLite_Detection_PostProcess`: boxes `N×4`, then
/// classes and scores (`N`), and the count (1), in the usual order (pycoral,
/// Frigate); the boxes and count are recognized by their size, and classes
/// told from scores (above 1) when the order differs.
fn read_detections(outputs: &[Vec<f32>]) -> Result<Vec<Found>, String> {
    let bad = || "unexpected outputs: not TFLite_Detection_PostProcess".to_owned();
    if outputs.len() != 4 {
        return Err(bad());
    }
    let count_at = outputs.iter().position(|o| o.len() == 1).ok_or_else(bad)?;
    let boxes_at = outputs
        .iter()
        .enumerate()
        .filter(|(i, o)| *i != count_at && !o.is_empty() && o.len() % 4 == 0)
        .max_by_key(|(_, o)| o.len())
        .map(|(i, _)| i)
        .ok_or_else(bad)?;
    let rest: Vec<usize> = (0..4)
        .filter(|i| *i != count_at && *i != boxes_at)
        .collect();
    let (mut classes, mut scores) = (&outputs[rest[0]], &outputs[rest[1]]);
    if scores.iter().any(|s| *s > 1.0) && classes.iter().all(|s| *s <= 1.0) {
        std::mem::swap(&mut classes, &mut scores);
    }
    let boxes = &outputs[boxes_at];
    let n = (outputs[count_at][0].max(0.0) as usize)
        .min(classes.len())
        .min(scores.len())
        .min(boxes.len() / 4);
    Ok((0..n)
        .filter(|&i| scores[i] >= CANDIDATE_SCORE && classes[i] >= 0.0)
        .map(|i| {
            let b = &boxes[i * 4..i * 4 + 4];
            Found {
                class: classes[i].round() as usize,
                score: scores[i],
                bbox: [b[1], b[0], b[3], b[2]].map(|v| v.clamp(0.0, 1.0)),
            }
        })
        .collect())
}

/// An Edge TPU model ready to run, opened again after a failure.
pub struct EdgeTpuDetector {
    model: PathBuf,
    target: Target,
    session: Option<Session>,
    /// Input of the model: width, height.
    input: (usize, usize),
    /// After a failure: when to try again, and the wait after that.
    retry: Option<(Instant, Duration)>,
    /// `Coral USB · Edge TPU`, `Coral PCIe · Edge TPU`, or the processor.
    device: String,
}

impl EdgeTpuDetector {
    /// Opens `model` on the Edge TPU of `device` (see [`Target::parse`]).
    pub fn load(model: &Path, device: Option<&str>) -> Result<Self, String> {
        let target = Target::parse(device)?;
        let session = Session::open(model, &target)?;
        let coral = |bus: Bus| match bus {
            Bus::Usb => "Coral USB · Edge TPU".to_owned(),
            Bus::Pci => "Coral PCIe · Edge TPU".to_owned(),
        };
        let device = match &target {
            _ if !session.interpreter.on_edgetpu() => "CPU · TensorFlow Lite".to_owned(),
            Target::Device(d) if d.starts_with("pci") => coral(Bus::Pci),
            Target::Device(_) => coral(Bus::Usb),
            _ => coral(
                rustnvr_tflite::edgetpu_devices()
                    .ok()
                    .and_then(|d| d.first().map(|(bus, _)| *bus))
                    .unwrap_or(Bus::Usb),
            ),
        };
        Ok(Self {
            model: model.to_owned(),
            input: (session.width, session.height),
            target,
            session: Some(session),
            retry: None,
            device,
        })
    }

    /// Input of the model: width, height.
    pub fn input_size(&self) -> (usize, usize) {
        self.input
    }

    /// Where it runs: `Coral USB · Edge TPU`, `Coral PCIe · Edge TPU` or
    /// `CPU · TensorFlow Lite`.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// The libraries in use and their versions, for the log.
    pub fn libraries(&self) -> String {
        let mut out = Vec::new();
        if let Ok((path, version)) = rustnvr_tflite::tflite_library() {
            out.push(format!("TensorFlow Lite {version} ({})", path.display()));
        }
        if self.target != Target::Cpu
            && let Ok((path, version)) = rustnvr_tflite::edgetpu_library()
        {
            out.push(format!(
                "libedgetpu {} ({})",
                version.unwrap_or_default(),
                path.display()
            ));
        }
        out.join(", ")
    }

    /// The open session, opening it again after a failure once the wait
    /// is over.
    fn session(&mut self) -> Result<&mut Session, AiError> {
        if self.session.is_none() {
            let (at, wait) = self.retry.unwrap_or((Instant::now(), RETRY_FIRST));
            let now = Instant::now();
            if now < at {
                return Err(AiError::Provider(format!(
                    "Coral unavailable, next attempt in {} s",
                    at.saturating_duration_since(now).as_secs().max(1)
                )));
            }
            match Session::open(&self.model, &self.target) {
                Ok(s) => {
                    tracing::info!(device = %self.device, "Coral opened again");
                    self.session = Some(s);
                    self.retry = None;
                }
                Err(e) => {
                    self.retry = Some((now + wait, (wait * 2).min(RETRY_LONGEST)));
                    return Err(AiError::Provider(e));
                }
            }
        }
        self.session
            .as_mut()
            .ok_or_else(|| AiError::Provider("Coral unavailable".to_owned()))
    }

    /// Objects in `jpeg`, with boxes as fractions of the picture. Blocking.
    pub fn detect_blocking(&mut self, jpeg: &[u8]) -> Result<Vec<DetectedObject>, AiError> {
        let (rgb, width, height) = crate::picture::decode_rgb(jpeg)?;
        let session = self.session()?;
        let outputs = match session.run(&rgb, width, height) {
            Ok(o) => o,
            Err(e) => {
                // Dropped: opened again at a later picture.
                self.session = None;
                self.retry = Some((Instant::now() + RETRY_FIRST, RETRY_FIRST * 2));
                tracing::warn!(error = %e, "Coral analysis failed: it will be opened again");
                return Err(AiError::Provider(format!("{e} (Coral unplugged?)")));
            }
        };
        Ok(read_detections(&outputs)
            .map_err(AiError::Provider)?
            .into_iter()
            .filter_map(|f| {
                Some(DetectedObject {
                    label: crate::labels::coco91(f.class)?.to_owned(),
                    score: f.score,
                    bbox: Some(f.bbox),
                    zone: None,
                    plate: None,
                    plate_owner: None,
                    by_camera: false,
                    parked: false,
                })
            })
            .collect())
    }
}

impl crate::worker::BlockingDetector for EdgeTpuDetector {
    fn detect_blocking(&mut self, jpeg: &[u8]) -> Result<Vec<DetectedObject>, AiError> {
        EdgeTpuDetector::detect_blocking(self, jpeg)
    }
}

/// An [`EdgeTpuDetector`] on its own thread.
pub struct SharedEdgeTpu {
    worker: crate::worker::Worker,
    device: String,
}

impl SharedEdgeTpu {
    /// Starts the analysis thread for `detector`.
    pub fn new(detector: EdgeTpuDetector) -> Result<Self, String> {
        let device = detector.device().to_owned();
        Ok(Self {
            worker: crate::worker::Worker::start("ai-edgetpu", detector)?,
            device,
        })
    }
}

impl ObjectDetector for SharedEdgeTpu {
    fn name(&self) -> &str {
        "edgetpu"
    }

    fn detect<'a>(&'a self, jpeg: &'a [u8]) -> BoxFuture<'a, Result<Vec<DetectedObject>, AiError>> {
        self.worker.detect(jpeg)
    }

    fn device(&self) -> Option<String> {
        Some(self.device.clone())
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.worker.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_setting() {
        assert_eq!(Target::parse(None), Ok(Target::Any));
        assert_eq!(Target::parse(Some(" ")), Ok(Target::Any));
        assert_eq!(Target::parse(Some("cpu")), Ok(Target::Cpu));
        for d in ["usb", "usb:0", "usb:12", "pci", "pci:1"] {
            assert_eq!(Target::parse(Some(d)), Ok(Target::Device(d.to_owned())));
        }
        for d in ["usb:", "usb:x", "gpu", "/dev/apex_0", "usb:0:1"] {
            assert!(Target::parse(Some(d)).is_err(), "{d}");
        }
    }

    #[test]
    fn reads_post_process_outputs() {
        // Two detections: a person (class 0) and a truck (class 7) with a
        // low score, plus a third slot beyond the count.
        let boxes = vec![
            0.1, 0.2, 0.5, 0.6, //
            0.0, 0.0, 1.2, 0.3, //
            0.0, 0.0, 0.0, 0.0,
        ];
        let classes = vec![0.0, 7.0, 3.0];
        let scores = vec![0.9, 0.25, 0.8];
        let count = vec![2.0];
        let found = read_detections(&[
            boxes.clone(),
            classes.clone(),
            scores.clone(),
            count.clone(),
        ])
        .expect("detections");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].class, 0);
        // [ymin, xmin, ymax, xmax] → [x0, y0, x1, y1].
        assert_eq!(found[0].bbox, [0.2, 0.1, 0.6, 0.5]);
        assert_eq!(found[1].class, 7);
        assert_eq!(found[1].bbox, [0.0, 0.0, 0.3, 1.0]);
        // Other order (TF2 exports): scores, boxes, count, classes.
        let other = read_detections(&[scores, boxes, count, classes]).expect("detections");
        assert_eq!(other, found);
    }

    #[test]
    fn weak_detections_are_dropped() {
        let found = read_detections(&[vec![0.0, 0.0, 1.0, 1.0], vec![0.0], vec![0.1], vec![1.0]])
            .expect("detections");
        assert!(found.is_empty());
        assert!(read_detections(&[vec![1.0]]).is_err());
    }

    #[test]
    fn a_missing_library_is_a_clear_error() {
        // No TensorFlow Lite in the test environment (or a path that does
        // not exist): the error names the library.
        let err = EdgeTpuDetector::load(Path::new("/nonexistent_edgetpu.tflite"), Some("usb"))
            .err()
            .expect("error");
        assert!(
            err.contains("libtensorflowlite_c.so") || err.contains("cannot read the model"),
            "{err}"
        );
    }
}
