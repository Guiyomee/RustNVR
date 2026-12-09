//! Runs the built-in recognition on JPEG files and prints what it finds,
//! with the time taken: `cargo run --release --example onnx_check --features
//! onnx -- model.onnx picture.jpg…`
//!
//! With `RUSTNVR_OPENVINO=<folder>`, the OpenVINO package is installed in
//! `<folder>/openvino` (downloaded once) and the model is offered to the
//! OpenVINO device `RUSTNVR_OPENVINO_DEVICE` (`GPU` by default; `CPU` runs
//! OpenVINO on the processor). With `RUSTNVR_CUDA=<folder>`, the CUDA
//! package is installed in `<folder>/cuda` and the model offered to the
//! NVIDIA card.

use rustnvr_ai::onnx::OnnxDetector;
use std::time::Instant;

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let model = args
        .next()
        .ok_or("usage: onnx_check MODEL.onnx PICTURE.jpg…")?;
    if let Some(data) = std::env::var_os("RUSTNVR_CUDA") {
        let data = std::path::PathBuf::from(data);
        let library = match rustnvr_ai::cuda::installed(&data) {
            Some(library) => library,
            None => {
                let started = Instant::now();
                let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
                let library = runtime.block_on(rustnvr_ai::cuda::install(&data))?;
                println!("CUDA installed in {} s", started.elapsed().as_secs());
                library
            }
        };
        rustnvr_ai::set_accelerator(Some(rustnvr_ai::Accelerator {
            library,
            provider: rustnvr_ai::Provider::Cuda,
        }));
    } else if let Some(data) = std::env::var_os("RUSTNVR_OPENVINO") {
        let data = std::path::PathBuf::from(data);
        let library = match rustnvr_ai::openvino::installed(&data) {
            Some(library) => library,
            None => {
                let started = Instant::now();
                let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
                let library = runtime.block_on(rustnvr_ai::openvino::install(&data))?;
                println!("OpenVINO installed in {} s", started.elapsed().as_secs());
                library
            }
        };
        let device = std::env::var("RUSTNVR_OPENVINO_DEVICE").unwrap_or_else(|_| "GPU".into());
        rustnvr_ai::set_accelerator(Some(rustnvr_ai::Accelerator {
            library,
            provider: rustnvr_ai::Provider::OpenVino {
                device,
                cache_dir: rustnvr_ai::openvino::dir(&data).join("cache"),
            },
        }));
    }
    let started = Instant::now();
    let detector = OnnxDetector::load(model.as_ref())?;
    println!(
        "model loaded in {} ms (input {}×{}) on {} ({})",
        started.elapsed().as_millis(),
        detector.input_size(),
        detector.input_size(),
        detector.device(),
        detector.engine()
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
