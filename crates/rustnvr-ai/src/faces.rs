//! Built-in face detection and recognition (`onnx` feature).
//!
//! Two ONNX models, run in process (ONNX Runtime when its library is
//! installed, else tract), both on the processor by default:
//!
//! - **YuNet** (`face_detection_yunet`, MIT): finds faces in a picture and,
//!   for each, five landmarks (eyes, nose, mouth corners). Input `1×3×640×640`
//!   (BGR), outputs `cls_*`, `obj_*`, `bbox_*`, `kps_*` on strides 8/16/32.
//! - **SFace** (`face_recognition_sface`, Apache-2.0): a MobileFaceNet that
//!   turns an aligned `112×112` face into a 128-D embedding. Two embeddings of
//!   the same person have a high cosine similarity; of different people, low.
//!
//! RustNVR ships no model: both are downloaded from the OpenCV Zoo, as YOLOX
//! is. This module decodes, aligns (a similarity transform onto the ArcFace
//! reference landmarks, like OpenCV's `alignCrop`) and matches faces; it never
//! touches recording. See docs/CONCEPTION_VISAGES.md.

use crate::AiError;
use std::path::Path;

/// Side of the YuNet square input, in pixels.
const DETECT_SIZE: usize = 640;
/// Side of the SFace input (aligned face), in pixels.
const ALIGN_SIZE: usize = 112;
/// Length of an SFace embedding.
pub const EMBEDDING_LEN: usize = 128;
/// Default detection confidence below which a face is dropped.
pub const SCORE_THRESHOLD: f32 = 0.7;
/// Boxes overlapping more than this (same face) are merged by NMS.
const NMS_IOU: f32 = 0.3;
/// Cosine similarity at or above which two faces are the same person
/// (OpenCV's documented SFace threshold).
pub const SAME_PERSON_COSINE: f32 = 0.363;
/// Default minimum face side, as a fraction of the picture's shorter side: a
/// smaller face gives a poor, noisy embedding, so it is dropped before grouping.
pub const MIN_FACE_FRACTION: f32 = 0.04;
/// Default cosine similarity at or above which a live face is labelled as a
/// known person (the same "same person" threshold as [`SAME_PERSON_COSINE`]).
pub const RECOGNITION_THRESHOLD: f32 = 0.363;
/// Default cosine similarity below which a live face is called unknown. Between
/// this and [`RECOGNITION_THRESHOLD`] is a grey zone: no decision either way.
pub const UNKNOWN_SCORE: f32 = 0.3;

/// The five reference landmarks SFace expects, for a 112×112 aligned face
/// (ArcFace standard: left eye, right eye, nose, left mouth, right mouth).
const REFERENCE: [(f32, f32); 5] = [
    (38.2946, 51.6963),
    (73.5318, 51.5014),
    (56.0252, 71.7366),
    (41.5493, 92.3655),
    (70.7299, 92.2041),
];

/// One face found in a picture.
#[derive(Clone, Debug)]
pub struct Face {
    /// Box as fractions of the picture: `[x0, y0, x1, y1]`, each 0..=1.
    pub bbox: [f32; 4],
    /// Detection confidence, 0..=1.
    pub score: f32,
    /// The L2-normalized 128-D embedding (empty until computed).
    pub embedding: Vec<f32>,
}

/// Cosine similarity of two L2-normalized embeddings (their dot product).
/// 1.0 is identical; see [`SAME_PERSON_COSINE`].
#[must_use]
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The two models, ready to find and recognize faces.
pub struct FaceEngine {
    detector: crate::onnx::OnnxDetector,
    recognizer: crate::onnx::OnnxDetector,
}

impl FaceEngine {
    /// Loads the YuNet detector and the SFace recognizer. A few hundred ms.
    pub fn load(detector: &Path, recognizer: &Path) -> Result<Self, String> {
        Ok(Self {
            detector: crate::onnx::OnnxDetector::load(detector)?,
            recognizer: crate::onnx::OnnxDetector::load(recognizer)?,
        })
    }

    /// Finds every face in `jpeg` and computes its embedding, with the default
    /// confidence and minimum-size filters. Blocking: run it off the async
    /// runtime. Faces are returned most-confident first.
    pub fn faces_blocking(&self, jpeg: &[u8]) -> Result<Vec<Face>, AiError> {
        self.faces_blocking_tuned(jpeg, SCORE_THRESHOLD, MIN_FACE_FRACTION)
    }

    /// Like [`Self::faces_blocking`] but with a chosen minimum detection
    /// confidence (`min_score`) and minimum face side as a fraction of the
    /// picture's shorter side (`min_fraction`): both let the scan drop weak and
    /// tiny faces whose embedding would be too noisy to group.
    pub fn faces_blocking_tuned(
        &self,
        jpeg: &[u8],
        min_score: f32,
        min_fraction: f32,
    ) -> Result<Vec<Face>, AiError> {
        let (rgb, width, height) = crate::picture::decode_rgb(jpeg)?;
        let (input, ratio) = letterbox_bgr(&rgb, width, height, DETECT_SIZE);
        let raw = self.detector.run_face_detect(input, DETECT_SIZE)?;
        let detections = decode(&raw, ratio, width, height, min_score);
        let kept = nms(detections);
        let min_side = min_fraction * width.min(height) as f32;
        kept.into_iter()
            .filter(|d| (d.x1 - d.x0).min(d.y1 - d.y0) >= min_side)
            .map(|d| {
                let aligned = align(&rgb, width, height, &d.landmarks);
                let embedding = self.recognizer.run_face_embed(aligned)?;
                Ok(Face {
                    bbox: [
                        (d.x0 / width as f32).clamp(0.0, 1.0),
                        (d.y0 / height as f32).clamp(0.0, 1.0),
                        (d.x1 / width as f32).clamp(0.0, 1.0),
                        (d.y1 / height as f32).clamp(0.0, 1.0),
                    ],
                    score: d.score,
                    embedding: normalize(embedding),
                })
            })
            .collect()
    }

    /// Where each model computes (`CPU`, `GPU Intel`…), for the log.
    #[must_use]
    pub fn devices(&self) -> (&'static str, &'static str) {
        (self.detector.device(), self.recognizer.device())
    }
}

/// One YuNet detection, in picture pixels, before NMS.
#[derive(Clone, Debug)]
struct Detection {
    score: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    /// Five (x, y) landmarks in picture pixels.
    landmarks: [(f32, f32); 5],
}

/// `rgb` fitted into a `size×size` square, aspect kept (letterbox), as the
/// **BGR** planar `1×3×size×size` float input YuNet expects (it was trained on
/// OpenCV BGR). Returns the input and the scale used (picture px = model px /
/// ratio). Padding is at the bottom-right, so model (0,0) maps to picture
/// (0,0): a landmark at model `(mx, my)` is at picture `(mx / ratio, my /
/// ratio)`.
fn letterbox_bgr(rgb: &[u8], width: usize, height: usize, size: usize) -> (Vec<f32>, f32) {
    let ratio = (size as f32 / width as f32).min(size as f32 / height as f32);
    let (w, h) = (
        ((width as f32 * ratio).round() as usize).clamp(1, size),
        ((height as f32 * ratio).round() as usize).clamp(1, size),
    );
    let plane = size * size;
    let mut out = vec![0.0f32; 3 * plane];
    let sample = |x: usize, y: usize, c: usize| f32::from(rgb[(y * width + x) * 3 + c]);
    for y in 0..h {
        let sy = ((y as f32 + 0.5) / ratio - 0.5).clamp(0.0, (height - 1) as f32);
        let (y0, fy) = (sy.floor() as usize, sy.fract());
        let y1 = (y0 + 1).min(height - 1);
        for x in 0..w {
            let sx = ((x as f32 + 0.5) / ratio - 0.5).clamp(0.0, (width - 1) as f32);
            let (x0, fx) = (sx.floor() as usize, sx.fract());
            let x1 = (x0 + 1).min(width - 1);
            // BGR planar: plane 0 = B (source channel 2), 1 = G, 2 = R.
            for (plane_index, c) in [2usize, 1, 0].into_iter().enumerate() {
                let top = sample(x0, y0, c) * (1.0 - fx) + sample(x1, y0, c) * fx;
                let bottom = sample(x0, y1, c) * (1.0 - fx) + sample(x1, y1, c) * fx;
                out[plane_index * plane + y * size + x] = top * (1.0 - fy) + bottom * fy;
            }
        }
    }
    (out, ratio)
}

/// Decodes YuNet's per-stride heads (`cls`, `obj`, `bbox`, `kps` for strides
/// 8/16/32) into detections in picture pixels. `raw` is the twelve output
/// tensors in that order. Coordinates are divided by `ratio` to undo the
/// letterbox, then clamped to the picture.
fn decode(
    raw: &[Vec<f32>],
    ratio: f32,
    width: usize,
    height: usize,
    min_score: f32,
) -> Vec<Detection> {
    // raw layout, as the model declares its outputs:
    // 0..3 cls_8/16/32, 3..6 obj_*, 6..9 bbox_*, 9..12 kps_*.
    let mut out = Vec::new();
    for (si, &stride) in [8usize, 16, 32].iter().enumerate() {
        let cells = DETECT_SIZE / stride;
        let cls = &raw[si];
        let obj = &raw[3 + si];
        let bbox = &raw[6 + si];
        let kps = &raw[9 + si];
        let s = stride as f32;
        for gy in 0..cells {
            for gx in 0..cells {
                let idx = gy * cells + gx;
                let Some(&c) = cls.get(idx) else { continue };
                let Some(&o) = obj.get(idx) else { continue };
                let score = (c * o).sqrt();
                if score < min_score {
                    continue;
                }
                let b = &bbox[idx * 4..idx * 4 + 4];
                // YuNet box: offsets from the cell's top-left, in strides.
                let cx = (gx as f32 + b[0]) * s;
                let cy = (gy as f32 + b[1]) * s;
                let w = b[2].exp() * s;
                let h = b[3].exp() * s;
                let (px0, py0) = ((cx - w / 2.0) / ratio, (cy - h / 2.0) / ratio);
                let (px1, py1) = ((cx + w / 2.0) / ratio, (cy + h / 2.0) / ratio);
                let mut landmarks = [(0.0f32, 0.0f32); 5];
                let k = &kps[idx * 10..idx * 10 + 10];
                for (j, lm) in landmarks.iter_mut().enumerate() {
                    let lx = (gx as f32 + k[j * 2]) * s / ratio;
                    let ly = (gy as f32 + k[j * 2 + 1]) * s / ratio;
                    *lm = (lx, ly);
                }
                out.push(Detection {
                    score,
                    x0: px0.clamp(0.0, width as f32),
                    y0: py0.clamp(0.0, height as f32),
                    x1: px1.clamp(0.0, width as f32),
                    y1: py1.clamp(0.0, height as f32),
                    landmarks,
                });
            }
        }
    }
    out
}

fn iou(a: &Detection, b: &Detection) -> f32 {
    let w = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0);
    let h = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0);
    let inter = w * h;
    let area = |d: &Detection| (d.x1 - d.x0).max(0.0) * (d.y1 - d.y0).max(0.0);
    inter / (area(a) + area(b) - inter).max(f32::EPSILON)
}

/// Keeps the most confident box among those that overlap (same face).
fn nms(mut detections: Vec<Detection>) -> Vec<Detection> {
    detections.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Detection> = Vec::new();
    for d in detections {
        if kept.iter().all(|k| iou(k, &d) <= NMS_IOU) {
            kept.push(d);
        }
    }
    kept
}

/// L2-normalizes an embedding so cosine similarity is a dot product.
fn normalize(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        .sqrt()
        .max(f32::EPSILON);
    for x in &mut v {
        *x /= norm;
    }
    v
}

/// Warps the face at `landmarks` onto a `112×112` BGR planar input for SFace,
/// using the similarity transform (rotation + uniform scale + translation)
/// that best maps the five detected landmarks to the ArcFace reference. This
/// is what OpenCV's `alignCrop` does; the least-squares similarity follows
/// Umeyama (1991).
fn align(rgb: &[u8], width: usize, height: usize, landmarks: &[(f32, f32); 5]) -> Vec<f32> {
    let (a, b, tx, ty) = similarity_transform(landmarks, &REFERENCE);
    // The transform maps picture -> aligned; invert it to sample the picture
    // for each aligned pixel. For a similarity [[a,-b],[b,a]] + t, the inverse
    // is (1/det) applied to the rotation, det = a² + b².
    let det = a * a + b * b;
    let inv = if det.abs() < f32::EPSILON {
        0.0
    } else {
        1.0 / det
    };
    let plane = ALIGN_SIZE * ALIGN_SIZE;
    let mut out = vec![0.0f32; 3 * plane];
    let sample = |x: usize, y: usize, c: usize| f32::from(rgb[(y * width + x) * 3 + c]);
    for ay in 0..ALIGN_SIZE {
        for ax in 0..ALIGN_SIZE {
            // aligned (ax, ay) -> picture (sx, sy) via the inverse transform.
            let dx = ax as f32 - tx;
            let dy = ay as f32 - ty;
            let sx = (a * dx + b * dy) * inv;
            let sy = (-b * dx + a * dy) * inv;
            if sx < 0.0 || sy < 0.0 || sx > (width - 1) as f32 || sy > (height - 1) as f32 {
                continue; // outside the picture: leave black
            }
            let (x0, fx) = (sx.floor() as usize, sx.fract());
            let (y0, fy) = (sy.floor() as usize, sy.fract());
            let x1 = (x0 + 1).min(width - 1);
            let y1 = (y0 + 1).min(height - 1);
            for (plane_index, c) in [2usize, 1, 0].into_iter().enumerate() {
                let top = sample(x0, y0, c) * (1.0 - fx) + sample(x1, y0, c) * fx;
                let bottom = sample(x0, y1, c) * (1.0 - fx) + sample(x1, y1, c) * fx;
                out[plane_index * plane + ay * ALIGN_SIZE + ax] = top * (1.0 - fy) + bottom * fy;
            }
        }
    }
    out
}

/// Least-squares similarity transform mapping `from` onto `to` (Umeyama,
/// without reflection): returns `(a, b, tx, ty)` for
/// `x' = a·x − b·y + tx`, `y' = b·x + a·y + ty`.
fn similarity_transform(from: &[(f32, f32); 5], to: &[(f32, f32); 5]) -> (f32, f32, f32, f32) {
    let n = from.len() as f32;
    let mean = |p: &[(f32, f32); 5]| {
        let (sx, sy) = p
            .iter()
            .fold((0.0, 0.0), |(ax, ay), &(x, y)| (ax + x, ay + y));
        (sx / n, sy / n)
    };
    let (fmx, fmy) = mean(from);
    let (tmx, tmy) = mean(to);
    // Variance of `from` and the cross-covariance terms.
    let mut var = 0.0;
    let mut sa = 0.0; // Σ (fx·tx + fy·ty)
    let mut sb = 0.0; // Σ (fx·ty − fy·tx)
    for (&(fx, fy), &(tx, ty)) in from.iter().zip(to.iter()) {
        let (cfx, cfy) = (fx - fmx, fy - fmy);
        let (ctx, cty) = (tx - tmx, ty - tmy);
        var += cfx * cfx + cfy * cfy;
        sa += cfx * ctx + cfy * cty;
        sb += cfx * cty - cfy * ctx;
    }
    let var = var.max(f32::EPSILON);
    let a = sa / var;
    let b = sb / var;
    let tx = tmx - (a * fmx - b * fmy);
    let ty = tmy - (b * fmx + a * fmy);
    (a, b, tx, ty)
}

/// Cuts the face at `bbox` (fractions of the picture) out of `jpeg`, with a
/// margin around it, and re-encodes it as a JPEG no wider or taller than
/// `max_side`, for a reference thumbnail. Blocking. `margin` is a fraction of
/// the box size added on every side (0.3 = 30 %).
pub fn crop_face_jpeg(
    jpeg: &[u8],
    bbox: [f32; 4],
    margin: f32,
    max_side: u32,
) -> Result<Vec<u8>, AiError> {
    let (rgb, width, height) = crate::picture::decode_rgb(jpeg)?;
    let (w, h) = (width as f32, height as f32);
    let bw = (bbox[2] - bbox[0]).max(0.0);
    let bh = (bbox[3] - bbox[1]).max(0.0);
    // Enlarge by the margin, then clamp to the picture.
    let x0 = (((bbox[0] - bw * margin) * w).floor() as i64).clamp(0, width as i64 - 1) as usize;
    let y0 = (((bbox[1] - bh * margin) * h).floor() as i64).clamp(0, height as i64 - 1) as usize;
    let x1 =
        (((bbox[2] + bw * margin) * w).ceil() as i64).clamp(x0 as i64 + 1, width as i64) as usize;
    let y1 =
        (((bbox[3] + bh * margin) * h).ceil() as i64).clamp(y0 as i64 + 1, height as i64) as usize;
    let (cw, ch) = (x1 - x0, y1 - y0);
    // Nearest-neighbour downscale so the longest side is at most max_side.
    let scale = (max_side as f32 / cw.max(ch) as f32).min(1.0);
    let ow = ((cw as f32 * scale).round() as usize).max(1);
    let oh = ((ch as f32 * scale).round() as usize).max(1);
    let mut out = vec![0u8; ow * oh * 3];
    for oy in 0..oh {
        let sy = y0 + ((oy * ch) / oh).min(ch - 1);
        for ox in 0..ow {
            let sx = x0 + ((ox * cw) / ow).min(cw - 1);
            let si = (sy * width + sx) * 3;
            let di = (oy * ow + ox) * 3;
            out[di..di + 3].copy_from_slice(&rgb[si..si + 3]);
        }
    }
    let mut jpeg_out = Vec::new();
    let encoder = jpeg_encoder::Encoder::new(&mut jpeg_out, 85);
    encoder
        .encode(&out, ow as u16, oh as u16, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| AiError::Provider(format!("cannot encode the face thumbnail: {e}")))?;
    Ok(jpeg_out)
}

/// One enrolled person in the in-memory index: their id, name and reference
/// embeddings (L2-normalized, [`EMBEDDING_LEN`] each).
#[derive(Clone, Debug)]
pub struct IndexedPerson {
    /// The person's database id.
    pub id: i64,
    /// Their name, as typed by the maintainer.
    pub name: String,
    /// Their reference embeddings.
    pub embeddings: Vec<Vec<f32>>,
}

/// The thresholds of live recognition (cosine similarity, see
/// [`RECOGNITION_THRESHOLD`] and [`UNKNOWN_SCORE`]).
#[derive(Clone, Copy, Debug)]
pub struct RecognitionThresholds {
    /// At or above this, a face is labelled as the matched person.
    pub recognition: f32,
    /// Below this, a face is called unknown; between the two, no decision.
    pub unknown: f32,
}

impl Default for RecognitionThresholds {
    fn default() -> Self {
        Self {
            recognition: RECOGNITION_THRESHOLD,
            unknown: UNKNOWN_SCORE,
        }
    }
}

/// What one live face was recognized as.
#[derive(Clone, Debug, PartialEq)]
pub enum Recognition {
    /// Matched a known person (their id, name and the cosine score).
    Known {
        /// The matched person's id.
        id: i64,
        /// The matched person's name.
        name: String,
        /// The cosine similarity of the best match (0..=1).
        score: f32,
    },
    /// No match: clearly not any enrolled person (best score below `unknown`).
    Unknown {
        /// The best cosine similarity seen (below the unknown threshold).
        score: f32,
    },
    /// In the grey zone between the two thresholds: no decision.
    Uncertain {
        /// The best cosine similarity seen (between the two thresholds).
        score: f32,
    },
}

/// The enrolled people held in memory, to recognize live faces against. Built
/// from the database (one `IndexedPerson` per person) and replaced whole when
/// the enrolment changes; comparison is nearest reference face per person.
#[derive(Clone, Debug, Default)]
pub struct FaceIndex {
    people: Vec<IndexedPerson>,
}

impl FaceIndex {
    /// Builds the index from the enrolled people.
    #[must_use]
    pub fn new(people: Vec<IndexedPerson>) -> Self {
        Self { people }
    }

    /// Whether the index holds no reference embedding at all (nothing to match).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.people.iter().all(|p| p.embeddings.is_empty())
    }

    /// How many people the index holds (with or without reference faces).
    #[must_use]
    pub fn people_count(&self) -> usize {
        self.people.len()
    }

    /// How many reference faces the index holds across all people.
    #[must_use]
    pub fn face_count(&self) -> usize {
        self.people.iter().map(|p| p.embeddings.len()).sum()
    }

    /// Recognizes one face embedding against the enrolled people: the best
    /// cosine similarity to any person's nearest reference face decides. The
    /// embedding must be L2-normalized and [`EMBEDDING_LEN`] long.
    #[must_use]
    pub fn recognize(&self, embedding: &[f32], t: RecognitionThresholds) -> Recognition {
        let mut best: Option<(&IndexedPerson, f32)> = None;
        for person in &self.people {
            for reference in &person.embeddings {
                let s = cosine(embedding, reference);
                if best.is_none_or(|(_, b)| s > b) {
                    best = Some((person, s));
                }
            }
        }
        match best {
            Some((p, score)) if score >= t.recognition => Recognition::Known {
                id: p.id,
                name: p.name.clone(),
                score,
            },
            Some((_, score)) if score < t.unknown => Recognition::Unknown { score },
            Some((_, score)) => Recognition::Uncertain { score },
            None => Recognition::Unknown { score: 0.0 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_of_identical_is_one() {
        let v = normalize(vec![1.0, 2.0, 3.0, 4.0]);
        assert!((cosine(&v, &v) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn cosine_of_orthogonal_is_zero() {
        let a = normalize(vec![1.0, 0.0]);
        let b = normalize(vec![0.0, 1.0]);
        assert!(cosine(&a, &b).abs() < 1e-5);
    }

    /// A 2-D unit vector at angle `deg`, standing in for an embedding.
    fn at(deg: f32) -> Vec<f32> {
        let r = deg.to_radians();
        normalize(vec![r.cos(), r.sin()])
    }

    #[test]
    fn recognize_matches_the_nearest_person() {
        // Alice near 0°, Bob near 90°. The query sits almost on Alice.
        let index = FaceIndex::new(vec![
            IndexedPerson {
                id: 1,
                name: "Alice".to_owned(),
                embeddings: vec![at(0.0), at(5.0)],
            },
            IndexedPerson {
                id: 2,
                name: "Bob".to_owned(),
                embeddings: vec![at(90.0)],
            },
        ]);
        let t = RecognitionThresholds::default();
        match index.recognize(&at(2.0), t) {
            Recognition::Known { id, name, score } => {
                assert_eq!(id, 1);
                assert_eq!(name, "Alice");
                assert!(score > t.recognition);
            }
            other => panic!("expected Alice, got {other:?}"),
        }
    }

    #[test]
    fn recognize_calls_a_far_face_unknown() {
        let index = FaceIndex::new(vec![IndexedPerson {
            id: 1,
            name: "Alice".to_owned(),
            embeddings: vec![at(0.0)],
        }]);
        // 80° away: cosine ≈ 0.17, below the unknown threshold.
        assert!(matches!(
            index.recognize(&at(80.0), RecognitionThresholds::default()),
            Recognition::Unknown { .. }
        ));
    }

    #[test]
    fn recognize_is_uncertain_in_the_grey_zone() {
        let index = FaceIndex::new(vec![IndexedPerson {
            id: 1,
            name: "Alice".to_owned(),
            embeddings: vec![at(0.0)],
        }]);
        // ~68° → cosine ≈ 0.37? pick an angle landing between the thresholds.
        let t = RecognitionThresholds {
            recognition: 0.5,
            unknown: 0.2,
        };
        // 60° → cosine 0.5 exactly is Known; use 65° → ~0.42, in the grey zone.
        assert!(matches!(
            index.recognize(&at(65.0), t),
            Recognition::Uncertain { .. }
        ));
    }

    #[test]
    fn empty_index_recognizes_nothing() {
        let index = FaceIndex::default();
        assert!(index.is_empty());
        assert!(matches!(
            index.recognize(&at(0.0), RecognitionThresholds::default()),
            Recognition::Unknown { .. }
        ));
    }

    #[test]
    fn similarity_maps_the_points_it_is_built_from() {
        // A known rotation+scale+translation of the reference points.
        let (sa, sb, stx, sty) = (1.3f32, 0.2, 10.0, -5.0);
        let moved: [(f32, f32); 5] = std::array::from_fn(|i| {
            let (x, y) = REFERENCE[i];
            (sa * x - sb * y + stx, sb * x + sa * y + sty)
        });
        // Recovering the transform from `moved` to REFERENCE, then applying it
        // to `moved`, must give REFERENCE back.
        let (a, b, tx, ty) = similarity_transform(&moved, &REFERENCE);
        for i in 0..5 {
            let (mx, my) = moved[i];
            let x = a * mx - b * my + tx;
            let y = b * mx + a * my + ty;
            assert!((x - REFERENCE[i].0).abs() < 1e-2, "x {i}");
            assert!((y - REFERENCE[i].1).abs() < 1e-2, "y {i}");
        }
    }
}
