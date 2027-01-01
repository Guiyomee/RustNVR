//! Runs the built-in face detection + recognition on JPEG files and prints,
//! for each, the faces found, then the cosine similarity of every pair of
//! biggest faces — to check the Rust pipeline against the OpenCV prototype:
//! `cargo run --release --example faces_check --features onnx -- \
//!   yunet.onnx sface.onnx face1.jpg face2.jpg…`
//!
//! Same person: high cosine (≥ ~0.363); different people: low.

use rustnvr_ai::faces::{self, FaceEngine};
use std::time::Instant;

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let detector = args
        .next()
        .ok_or("usage: faces_check YUNET.onnx SFACE.onnx PICTURE.jpg…")?;
    let recognizer = args.next().ok_or("missing SFACE.onnx")?;
    let pictures: Vec<String> = args.collect();
    if pictures.is_empty() {
        return Err("give at least one picture".into());
    }

    let started = Instant::now();
    let engine = FaceEngine::load(detector.as_ref(), recognizer.as_ref())?;
    let (det_dev, rec_dev) = engine.devices();
    println!(
        "models loaded in {} ms (detector on {det_dev}, recognizer on {rec_dev})",
        started.elapsed().as_millis()
    );

    // The biggest face of each picture, to compare pictures to each other.
    let mut best: Vec<(String, Vec<f32>)> = Vec::new();
    let mut total_ms = 0u128;
    for path in &pictures {
        let jpeg = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let t0 = Instant::now();
        let faces = engine.faces_blocking(&jpeg).map_err(|e| e.to_string())?;
        let ms = t0.elapsed().as_millis();
        total_ms += ms;
        let name = std::path::Path::new(path)
            .file_name()
            .map_or(path.as_str(), |n| n.to_str().unwrap_or(path));
        if faces.is_empty() {
            println!("{name:28} : no face ({ms} ms)");
            continue;
        }
        println!("{name:28} : {} face(s), {ms} ms", faces.len());
        for (i, f) in faces.iter().enumerate() {
            println!(
                "    face {i}: score {:.2}, box [{:.2},{:.2},{:.2},{:.2}]",
                f.score, f.bbox[0], f.bbox[1], f.bbox[2], f.bbox[3]
            );
        }
        // The first face is the most confident; keep the biggest instead.
        let biggest = faces
            .iter()
            .max_by(|a, b| {
                let area = |f: &faces::Face| (f.bbox[2] - f.bbox[0]) * (f.bbox[3] - f.bbox[1]);
                area(a).total_cmp(&area(b))
            })
            .expect("non-empty");
        best.push((name.to_owned(), biggest.embedding.clone()));
    }

    println!(
        "\ncosine similarity of every pair (same person ≥ {:.3}):",
        faces::SAME_PERSON_COSINE
    );
    for i in 0..best.len() {
        for j in (i + 1)..best.len() {
            let c = faces::cosine(&best[i].1, &best[j].1);
            let verdict = if c >= faces::SAME_PERSON_COSINE {
                "SAME"
            } else {
                "different"
            };
            println!(
                "  {:24} <-> {:24} : {c:.3}  {verdict}",
                best[i].0, best[j].0
            );
        }
    }
    if !pictures.is_empty() {
        println!(
            "\naverage {} ms per picture",
            total_ms / pictures.len() as u128
        );
    }
    Ok(())
}
