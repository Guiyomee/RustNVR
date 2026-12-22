//! Pictures for MCP clients: a few at a time, never larger than
//! `mcp.max_image_px`, and never above [`MAX_PICTURE_BYTES`].

use crate::routes::ApiError;
use crate::state::ApiState;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt as _;

/// Largest picture sent to a client (base64 makes it a third larger).
pub(crate) const MAX_PICTURE_BYTES: usize = 4 * 1024 * 1024;
/// Longest wait for a free picture slot.
const SLOT_WAIT: Duration = Duration::from_secs(20);
/// Longest FFmpeg run to shrink a picture.
const SCALE_TIMEOUT: Duration = Duration::from_secs(20);

/// A slot to make a picture, waited for at most [`SLOT_WAIT`].
pub(crate) async fn slot(state: &ApiState) -> Result<tokio::sync::SemaphorePermit<'_>, ApiError> {
    match tokio::time::timeout(SLOT_WAIT, state.mcp_pictures.acquire()).await {
        Ok(Ok(permit)) => Ok(permit),
        _ => Err(ApiError::unavailable(
            "trop d'images demandées en même temps : réessayez dans un instant",
        )),
    }
}

/// Width and height of a JPEG, read from its frame header.
pub(crate) fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut i = 2;
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            return None;
        }
        let marker = data[i + 1];
        // Fill bytes, and markers without a length.
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([data[i + 2], data[i + 3]]));
        // Start of frame (baseline, progressive…), not DHT/JPG/DAC.
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let h = u16::from_be_bytes([*data.get(i + 5)?, *data.get(i + 6)?]);
            let w = u16::from_be_bytes([*data.get(i + 7)?, *data.get(i + 8)?]);
            return Some((u32::from(w), u32::from(h)));
        }
        i += 2 + len;
    }
    None
}

/// `jpeg`, shrunk with FFmpeg when its largest side is above `max_px`.
pub(crate) async fn fit(state: &ApiState, jpeg: Vec<u8>, max_px: u32) -> Result<Vec<u8>, ApiError> {
    let Some((w, h)) = jpeg_size(&jpeg) else {
        return check_size(jpeg);
    };
    if w.max(h) <= max_px {
        return check_size(jpeg);
    }
    if !state.ffmpeg_ok() {
        return check_size(jpeg);
    }
    let scale = if w >= h {
        format!("scale={max_px}:-2")
    } else {
        format!("scale=-2:{max_px}")
    };
    let ffmpeg = state.live_settings().ffmpeg;
    let mut cmd = tokio::process::Command::from(rustnvr_core::child::command(&ffmpeg));
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error"])
        .args(["-f", "mjpeg", "-i", "pipe:0", "-vf", &scale])
        .args(["-frames:v", "1", "-q:v", "4", "-f", "mjpeg", "pipe:1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| ApiError::unavailable(format!("FFmpeg n'a pas pu être lancé : {e}")))?;
    let Some(mut stdin) = child.stdin.take() else {
        return Err(ApiError::internal("FFmpeg sans entrée"));
    };
    let run = async move {
        // Written while FFmpeg reads, then closed so that it finishes.
        let write = async move {
            let _ = stdin.write_all(&jpeg).await;
            drop(stdin);
        };
        let (_, output) = tokio::join!(write, child.wait_with_output());
        output
    };
    match tokio::time::timeout(SCALE_TIMEOUT, run).await {
        Ok(Ok(out)) if out.status.success() && !out.stdout.is_empty() => check_size(out.stdout),
        Ok(Ok(_)) => Err(ApiError::internal("réduction de l'image impossible")),
        Ok(Err(e)) => Err(ApiError::unavailable(format!("FFmpeg : {e}"))),
        Err(_) => Err(ApiError::unavailable("réduction de l'image trop longue")),
    }
}

fn check_size(jpeg: Vec<u8>) -> Result<Vec<u8>, ApiError> {
    if jpeg.len() > MAX_PICTURE_BYTES {
        return Err(ApiError::unavailable("image trop lourde pour être envoyée"));
    }
    Ok(jpeg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_size_of_a_jpeg() {
        // SOI, an APP0 of 4 bytes, then a baseline frame header 640×360.
        let data = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01,
            0x68, 0x02, 0x80, 0x03,
        ];
        assert_eq!(jpeg_size(&data), Some((640, 360)));
        assert_eq!(jpeg_size(b"not a picture"), None);
    }
}
