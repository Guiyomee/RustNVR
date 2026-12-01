//! Replays the motion detection on a recording, to tune it on real pictures:
//!
//! ```sh
//! ffmpeg -i clip.mp4 -vf fps=5,scale=320:-2:flags=area,format=gray -f rawvideo - \
//!   | cargo run --release -p rustnvr-motion --example motion_replay -- \
//!     settings.json 320 180 5 [MIN_BLOB…]
//! ```
//!
//! `settings.json` is what `GET /api/v1/cameras/{id}/motion` returns. For
//! each minimum patch size given (0: the detection as it is), it prints the
//! pictures with motion and the events a 10 s post time would make.

use rustnvr_core::MotionSettings;
use rustnvr_motion::detector::Detector;
use rustnvr_motion::tracker::{Change, Tracker};
use std::io::Read as _;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [settings, width, height, fps, blobs @ ..] = &args[..] else {
        return Err("usage: motion_replay SETTINGS.json WIDTH HEIGHT FPS [MIN_BLOB…]".into());
    };
    let settings: MotionSettings =
        serde_json::from_str(&std::fs::read_to_string(settings).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let parse = |s: &String| s.parse::<usize>().map_err(|e| format!("{s}: {e}"));
    let (w, h, fps) = (parse(width)?, parse(height)?, parse(fps)?);
    let blobs: Vec<usize> = if blobs.is_empty() {
        vec![0]
    } else {
        blobs.iter().map(parse).collect::<Result<_, _>>()?
    };
    let mut frames = Vec::new();
    std::io::stdin()
        .read_to_end(&mut frames)
        .map_err(|e| e.to_string())?;
    let count = frames.len() / (w * h);
    let step_ms = 1000 / fps.max(1) as i64;
    println!("{count} pictures of {w}×{h} at {fps}/s");
    for blob in blobs {
        let mut detector = Detector::new(w, h, fps as u32, &settings);
        if blob > 0 {
            detector.set_min_blob(blob);
        }
        let mut tracker = Tracker::new(10_000, 600_000);
        let (mut moving, mut events, mut best) = (0, 0, 0.0f32);
        for (i, picture) in frames.chunks_exact(w * h).enumerate() {
            let a = detector.process(picture);
            moving += usize::from(a.motion);
            best = best.max(a.score);
            for change in tracker.update(i as i64 * step_ms, &a) {
                if let Change::Started { start_ms, .. } = change {
                    events += 1;
                    print!(" [{:.1} s]", start_ms as f64 / 1000.0);
                }
            }
        }
        println!();
        println!(
            "min_blob {blob:>4}: {moving:>4} pictures with motion, {events:>3} events, best score {best:.4}"
        );
    }
    Ok(())
}
