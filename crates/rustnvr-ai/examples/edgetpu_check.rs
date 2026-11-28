//! Runs the Coral recognition on JPEG files and prints what it finds, with
//! the time taken:
//! `cargo run --release --example edgetpu_check --features edgetpu --
//! [--device usb|usb:0|pci|cpu] model.tflite picture.jpg…`
//!
//! `--device cpu` runs the model on the processor with TensorFlow Lite,
//! without a Coral (with the model without `_edgetpu`).

use rustnvr_ai::edgetpu::EdgeTpuDetector;
use std::time::Instant;

fn main() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let device = match args.iter().position(|a| a == "--device") {
        Some(i) if i + 1 < args.len() => {
            let d = args.remove(i + 1);
            args.remove(i);
            Some(d)
        }
        _ => None,
    };
    let mut args = args.into_iter();
    let model = args
        .next()
        .ok_or("usage: edgetpu_check [--device usb|pci|cpu] MODEL.tflite PICTURE.jpg…")?;
    let started = Instant::now();
    let mut detector = EdgeTpuDetector::load(model.as_ref(), device.as_deref())?;
    println!(
        "model loaded in {} ms on {} (input {:?}; {})",
        started.elapsed().as_millis(),
        detector.device(),
        detector.input_size(),
        detector.libraries()
    );
    let mut times = Vec::new();
    for path in args {
        let jpeg = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
        let started = Instant::now();
        let found = detector.detect_blocking(&jpeg).map_err(|e| e.to_string())?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        times.push(ms);
        let labels: Vec<String> = found
            .iter()
            .filter(|o| o.score >= 0.4)
            .map(|o| {
                let b = o.bbox.unwrap_or_default();
                format!(
                    "{} {:.2} [{:.2},{:.2},{:.2},{:.2}]",
                    o.label, o.score, b[0], b[1], b[2], b[3]
                )
            })
            .collect();
        let name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
        println!("{name} {ms:.1} ms: {}", labels.join(", "));
    }
    if !times.is_empty() {
        times.sort_by(f64::total_cmp);
        println!(
            "{} pictures: {:.1}–{:.1} ms (median {:.1})",
            times.len(),
            times[0],
            times[times.len() - 1],
            times[times.len() / 2]
        );
    }
    Ok(())
}
