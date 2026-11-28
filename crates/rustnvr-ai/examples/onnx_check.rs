//! Runs the built-in recognition on JPEG files and prints what it finds,
//! with the time taken: `cargo run --release --example onnx_check --features
//! onnx -- [--accelerator auto|cpu|cuda|openvino] model.onnx picture.jpg…`

use rustnvr_ai::onnx::OnnxDetector;
use rustnvr_core::config::Accelerator;
use std::time::Instant;

fn main() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let accelerator = match args.iter().position(|a| a == "--accelerator") {
        Some(i) if i + 1 < args.len() => {
            let value = args.remove(i + 1);
            args.remove(i);
            match value.as_str() {
                "auto" => Accelerator::Auto,
                "cpu" => Accelerator::Cpu,
                "cuda" => Accelerator::Cuda,
                "openvino" => Accelerator::Openvino,
                other => {
                    return Err(format!(
                        "--accelerator {other}: auto, cpu, cuda or openvino"
                    ));
                }
            }
        }
        _ => Accelerator::Auto,
    };
    let mut args = args.into_iter();
    let model = args.next().ok_or(
        "usage: onnx_check [--accelerator auto|cpu|cuda|openvino] MODEL.onnx PICTURE.jpg…",
    )?;
    let started = Instant::now();
    let detector = OnnxDetector::load_on(model.as_ref(), accelerator)?;
    println!(
        "model loaded in {} ms (input {}×{}) on {}",
        started.elapsed().as_millis(),
        detector.input_size(),
        detector.input_size(),
        detector.device()
    );
    if let Some(why) = detector.fallback() {
        println!("not on the graphics card: {why}");
    }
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
        println!("{name} {ms:.0} ms: {}", labels.join(", "));
    }
    if !times.is_empty() {
        times.sort_by(f64::total_cmp);
        println!(
            "{} pictures: min {:.0} ms, median {:.0} ms, max {:.0} ms",
            times.len(),
            times[0],
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
    Ok(())
}
