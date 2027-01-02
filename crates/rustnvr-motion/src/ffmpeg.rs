//! FFmpeg processes fed with fragmented MP4 built from live frames: grey
//! pictures for detection, JPEG snapshots.

use bytes::Bytes;
use rustnvr_core::{VideoFrame, VideoParams};
use rustnvr_recorder::fmp4;
use rustnvr_recorder::live_mux::{LiveMuxer, Push};
use rustnvr_stream::LiveTap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{
    AsyncBufReadExt as _, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader,
};
use tokio::process::{Child, ChildStderr, ChildStdin, Command};
use tokio::sync::Semaphore;
use tokio::sync::broadcast::error::RecvError;

/// Snapshots taken at the same time, at most (each runs one FFmpeg).
const MAX_CONCURRENT_SNAPSHOTS: usize = 2;
/// A snapshot taking longer is abandoned.
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest FFmpeg output accepted for a snapshot (one JPEG per decoded picture).
const MAX_SNAPSHOT_OUTPUT: usize = 64 << 20;

static SNAPSHOTS: Semaphore = Semaphore::const_new(MAX_CONCURRENT_SNAPSHOTS);

/// Size of the analysed picture: `max_width` wide at most, same aspect
/// ratio, even dimensions (required by most pixel formats).
pub fn analysis_size(params: &VideoParams, max_width: u32) -> (u32, u32) {
    let even = |v: u32| (v / 2 * 2).max(2);
    let src_w = params.width.max(2);
    let w = even(max_width.min(src_w));
    let h = even(
        u32::try_from(u64::from(w) * u64::from(params.height.max(2)) / u64::from(src_w))
            .unwrap_or(2),
    );
    (w, h)
}

/// Common arguments: fragmented MP4 on standard input, its first video track.
///
/// Never `-fflags nobuffer`: FFmpeg reads the first frame (the key frame) to
/// find the stream's parameters and, with `nobuffer`, throws it away. The
/// decoder then starts on frames that refer to it: H.265 pictures came out
/// damaged until the next key frame (« Could not find ref with POC 0 »),
/// which the motion detection took for motion and graphics cards refused.
fn base_args() -> Vec<String> {
    ["-hide_banner", "-nostats", "-loglevel", "error"]
        .iter()
        .chain(&[
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-threads",
            "1",
            "-f",
            "mp4",
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-an",
        ])
        .map(|s| (*s).to_owned())
        .collect()
}

/// Arguments decoding to `w`×`h` grey pictures, `fps` per second, on stdout.
pub fn grey_args(fps: u32, w: u32, h: u32) -> Vec<String> {
    let mut a = base_args();
    a.extend([
        "-vf".to_owned(),
        format!("fps={fps},scale={w}:{h}:flags=area,format=gray"),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-flush_packets".to_owned(),
        "1".to_owned(),
        "pipe:1".to_owned(),
    ]);
    a
}

/// Arguments writing every decoded picture as a JPEG on stdout.
///
/// The caller keeps the last one. Selecting it by number would be fragile:
/// the decoder may drop pictures (H.265 pictures following a CRA key frame
/// that reference the previous group of pictures). JPEG needs full-range
/// YUV, which recent FFmpeg versions no longer convert implicitly.
/// FFmpeg filters blacking out the privacy masks (`[x1, y1, x2, y2]`,
/// picture fractions), joined with commas; empty without masks. Each box is
/// rounded outwards to whole pixels: a mask never leaves a line of its edge
/// visible (the bands of a polygonal mask meet without a gap).
pub fn mask_filters(masks: &[[f32; 4]]) -> String {
    let down = |v: f32| (v.clamp(0.0, 1.0) * 10_000.0).floor() / 10_000.0;
    let up = |v: f32| (v.clamp(0.0, 1.0) * 10_000.0).ceil() / 10_000.0;
    masks
        .iter()
        .filter(|m| m[2] > m[0] && m[3] > m[1])
        .map(|&[x1, y1, x2, y2]| {
            let (x1, y1, x2, y2) = (down(x1), down(y1), up(x2), up(y2));
            format!(
                "drawbox=x=floor(iw*{x1:.4}):y=floor(ih*{y1:.4}):w=ceil(iw*{x2:.4})-floor(iw*{x1:.4}):h=ceil(ih*{y2:.4})-floor(ih*{y1:.4}):color=black:t=fill"
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Smallest side of a zoomed picture, in pixels of the stream: about what
/// the AI models take in (416 or 640), so that a zoom never makes a picture
/// smaller than the model.
const ZOOM_MIN_SIDE: f32 = 416.0;
/// The zoom is worth it only if it enlarges the moving thing at least this
/// much over the whole picture.
const ZOOM_MIN_GAIN: f32 = 1.5;

/// A square of the `width` × `height` picture around the motion `area`
/// (fractions), for the AI to look closer: twice the size of the area,
/// at least [`ZOOM_MIN_SIDE`] pixels, kept inside the picture. `None`
/// when twice the area does not fit in the picture (large motion) or the
/// square would not enlarge the moving thing [`ZOOM_MIN_GAIN`] times (small
/// picture): the whole picture is as good then.
pub fn zoom_region(area: [f32; 4], width: u32, height: u32) -> Option<[f32; 4]> {
    let (w, h) = (width as f32, height as f32);
    if w < 1.0 || h < 1.0 {
        return None;
    }
    let [x1, y1, x2, y2] = area.map(|v| v.clamp(0.0, 1.0));
    if x2 <= x1 || y2 <= y1 {
        return None;
    }
    let wanted = ((x2 - x1) * w).max((y2 - y1) * h) * 2.0;
    if wanted > w.min(h) {
        // Large motion: the whole picture shows it well enough.
        return None;
    }
    let side = wanted.max(ZOOM_MIN_SIDE).min(w.min(h));
    if w.max(h) / side < ZOOM_MIN_GAIN {
        return None;
    }
    let (cx, cy) = ((x1 + x2) / 2.0 * w, (y1 + y2) / 2.0 * h);
    let left = (cx - side / 2.0).clamp(0.0, w - side);
    let top = (cy - side / 2.0).clamp(0.0, h - side);
    Some([left / w, top / h, (left + side) / w, (top + side) / h])
}

/// The current picture of a live stream cropped to the square of
/// [`zoom_region`] around the motion `area`, as a JPEG at most `max_width`
/// wide, `masks` blacked out first. `Ok(None)` when a zoom would not help.
/// Returns the region taken (fractions of the whole picture).
pub async fn zoomed_jpeg(
    ffmpeg: &str,
    source: &LiveTap,
    area: [f32; 4],
    max_width: u32,
    masks: &[[f32; 4]],
) -> Result<Option<(Bytes, [f32; 4])>, String> {
    let input = tap_input(source)?;
    let Some(region) = zoom_region(area, input.width, input.height) else {
        return Ok(None);
    };
    let jpeg = last_picture(ffmpeg, &input, max_width, masks, Some(region)).await?;
    Ok(Some((jpeg, region)))
}

/// Arguments reading one JPEG (a photo given by the camera) on stdin and
/// writing it back at most `max_width` wide, `masks` blacked out.
fn photo_args(max_width: u32, masks: &[[f32; 4]]) -> Vec<String> {
    let input = [
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "error",
        "-threads",
        "1",
        "-f",
        "jpeg_pipe",
        "-i",
        "pipe:0",
        "-frames:v",
        "1",
    ];
    picture_args(
        input.iter().map(|s| (*s).to_owned()).collect(),
        None,
        max_width,
        masks,
        None,
    )
}

/// `input` arguments followed by the start of the pictures kept (`from`, in
/// seconds; `None`: all of them), the masks, the `crop` (fractions), the size
/// and the JPEG output. The others are dropped first: decoded only, neither
/// reduced nor encoded.
fn picture_args(
    mut a: Vec<String>,
    from: Option<f64>,
    max_width: u32,
    masks: &[[f32; 4]],
    crop: Option<[f32; 4]>,
) -> Vec<String> {
    let hide = mask_filters(masks);
    let hide = if hide.is_empty() {
        hide
    } else {
        format!("{hide},")
    };
    let crop = crop.map_or_else(String::new, |[x1, y1, x2, y2]| {
        format!(
            "crop=floor(iw*{:.4}):floor(ih*{:.4}):floor(iw*{x1:.4}):floor(ih*{y1:.4}),",
            x2 - x1,
            y2 - y1
        )
    });
    let keep = from.map_or_else(String::new, |t| format!("select='gte(t,{t:.3})',"));
    a.extend([
        "-vf".to_owned(),
        format!("{keep}{hide}{crop}scale='min({max_width},iw)':-2:out_range=full,format=yuvj420p"),
        "-f".to_owned(),
        "image2pipe".to_owned(),
        "-c:v".to_owned(),
        "mjpeg".to_owned(),
        "-q:v".to_owned(),
        "5".to_owned(),
        "pipe:1".to_owned(),
    ]);
    a
}

/// A running FFmpeg with its pipes.
pub struct Ffmpeg {
    /// The process (killed when dropped).
    pub child: Child,
    /// Input.
    pub stdin: ChildStdin,
    /// Output.
    pub stdout: tokio::process::ChildStdout,
    /// Last line FFmpeg wrote on stderr.
    pub last_error: Arc<Mutex<String>>,
}

impl Ffmpeg {
    /// Starts `ffmpeg` with `args`.
    pub fn spawn(ffmpeg: &str, args: &[String]) -> Result<Self, String> {
        let mut child = Command::from(rustnvr_core::child::command(ffmpeg))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("impossible de lancer FFmpeg ({ffmpeg:?}) : {e}"))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("FFmpeg : tubes indisponibles".to_owned());
        };
        let last_error = Arc::new(Mutex::new(String::new()));
        tokio::spawn(keep_last_line(stderr, last_error.clone()));
        Ok(Self {
            child,
            stdin,
            stdout,
            last_error,
        })
    }

    /// FFmpeg's last error line, if any.
    pub fn last_error(&self) -> String {
        self.last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

async fn keep_last_line(stderr: ChildStderr, last: Arc<Mutex<String>>) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        tracing::debug!(target: "ffmpeg", "{line}");
        *last.lock().unwrap_or_else(|e| e.into_inner()) = line;
    }
}

/// Why feeding stopped.
pub enum FeedEnd {
    /// The stream changed (new session or parameters) or the consumer lagged:
    /// start again from a key frame.
    Restart(&'static str),
    /// The tap was closed.
    Closed,
}

/// Writes the frames of `source` as fragmented MP4, starting with the init
/// segment of `first` (a key frame, written too), until the stream changes.
///
/// From `renew_at` on, it stops before the next key frame with
/// `Restart("renewed")`: FFmpeg's MP4 reader keeps a little state for every
/// frame it reads (about 2.7 MB per hour of video), so a long-running
/// process is replaced by a fresh one, which starts at that key frame.
pub async fn feed(
    first: VideoFrame,
    backlog: Vec<VideoFrame>,
    mut rx: tokio::sync::broadcast::Receiver<VideoFrame>,
    stdin: &mut (impl AsyncWrite + Unpin),
    renew_at: tokio::time::Instant,
) -> std::io::Result<FeedEnd> {
    stdin.write_all(&fmp4::init_segment(&first.params)).await?;
    let mut muxer = LiveMuxer::tolerant(&first);
    for f in std::iter::once(first).chain(backlog) {
        if !push(stdin, &mut muxer, f).await? {
            return Ok(FeedEnd::Restart("stream changed"));
        }
    }
    loop {
        match rx.recv().await {
            Ok(f) => {
                if f.is_key && tokio::time::Instant::now() >= renew_at {
                    return Ok(FeedEnd::Restart("renewed"));
                }
                if !push(stdin, &mut muxer, f).await? {
                    return Ok(FeedEnd::Restart("stream changed"));
                }
            }
            Err(RecvError::Lagged(_)) => return Ok(FeedEnd::Restart("detection lagging")),
            Err(RecvError::Closed) => return Ok(FeedEnd::Closed),
        }
    }
}

/// Muxes and writes one frame; false if the stream changed.
async fn push(
    stdin: &mut (impl AsyncWrite + Unpin),
    muxer: &mut LiveMuxer,
    f: VideoFrame,
) -> std::io::Result<bool> {
    match muxer.push(f) {
        Push::Nothing => Ok(true),
        Push::Fragment(b) => stdin.write_all(&b).await.map(|()| true),
        Push::Reset(reason) => {
            tracing::debug!(reason, "detection input restarts");
            Ok(false)
        }
    }
}

/// Reads exactly one `len`-byte picture; `None` at the end of the output.
pub async fn read_picture(
    stdout: &mut tokio::process::ChildStdout,
    buf: &mut [u8],
) -> std::io::Result<Option<()>> {
    match stdout.read_exact(buf).await {
        Ok(_) => Ok(Some(())),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e),
    }
}

/// The current picture of a live stream as a JPEG, at most `max_width` wide.
///
/// Decodes the frames since the last key frame (kept by the tap) and encodes
/// the last one. Fails when the stream has no recent key frame (camera
/// offline, or group of pictures too large to be kept). The privacy `masks`
/// (picture fractions) are blacked out.
pub async fn snapshot_jpeg(
    ffmpeg: &str,
    source: &LiveTap,
    max_width: u32,
    masks: &[[f32; 4]],
) -> Result<Bytes, String> {
    last_picture(ffmpeg, &tap_input(source)?, max_width, masks, None).await
}

/// The frames of a live stream since its last key frame.
struct TapInput {
    /// As an fMP4 input for FFmpeg.
    mp4: Bytes,
    /// Size of the picture.
    width: u32,
    height: u32,
    /// When the last frame starts, in seconds.
    last: f64,
}

/// The pictures of this last moment are encoded, and the last one is used:
/// a damaged last frame still leaves the one before.
const LAST_MOMENT_SECONDS: f64 = 0.1;

/// The last picture of `input` as a JPEG.
///
/// Every frame has to be decoded to get it, but reducing and encoding them
/// all took most of the processor time, for pictures nobody used.
async fn last_picture(
    ffmpeg: &str,
    input: &TapInput,
    max_width: u32,
    masks: &[[f32; 4]],
    crop: Option<[f32; 4]>,
) -> Result<Bytes, String> {
    let args = |from| picture_args(base_args(), from, max_width, masks, crop);
    let from = (input.last - LAST_MOMENT_SECONDS).max(0.0);
    match run_jpeg(ffmpeg, &args(Some(from)), input.mp4.clone()).await {
        // The last frames cannot be decoded: the last one that can.
        Err(NoJpeg::Nothing(detail)) => {
            tracing::debug!(
                detail,
                "no picture at the end of the stream, all are looked at"
            );
            jpeg_from(ffmpeg, &args(None), input.mp4.clone()).await
        }
        other => other.map_err(NoJpeg::message),
    }
}

/// The frames kept by `source` since its last key frame.
fn tap_input(source: &LiveTap) -> Result<TapInput, String> {
    let (frames, rx) = source.subscribe();
    drop(rx);
    let Some(first) = frames.first() else {
        return Err("aucune image récente (caméra hors ligne ?)".to_owned());
    };
    let (width, height) = (first.params.width, first.params.height);
    let mut input = fmp4::init_segment(&first.params);
    let mut muxer = LiveMuxer::tolerant(first);
    for f in frames {
        match muxer.push(f) {
            Push::Fragment(b) => input.extend_from_slice(&b),
            Push::Nothing => {}
            Push::Reset(reason) => return Err(format!("flux instable ({reason})")),
        }
    }
    let last = muxer.held_start_seconds();
    if let Some(b) = muxer.finish() {
        input.extend_from_slice(&b);
    }
    Ok(TapInput {
        mp4: input.into(),
        width,
        height,
        last,
    })
}

/// The first key frame kept by `source`, as an fMP4 input for FFmpeg (one
/// picture: enough to measure, much less to decode than [`snapshot_jpeg`]).
pub(crate) fn key_frame_input(source: &LiveTap) -> Result<Vec<u8>, String> {
    let (frames, rx) = source.subscribe();
    drop(rx);
    let Some(first) = frames.into_iter().next() else {
        return Err("aucune image récente (caméra hors ligne ?)".to_owned());
    };
    let mut input = fmp4::init_segment(&first.params);
    let mut muxer = LiveMuxer::tolerant(&first);
    if let Push::Fragment(b) = muxer.push(first) {
        input.extend_from_slice(&b);
    }
    if let Some(b) = muxer.finish() {
        input.extend_from_slice(&b);
    }
    Ok(input)
}

/// The first picture of `input` (fMP4) as raw `rgb24`, `width` × `height`.
pub(crate) async fn raw_picture(
    ffmpeg: &str,
    width: u32,
    height: u32,
    input: Vec<u8>,
) -> Result<Vec<u8>, String> {
    let mut args = base_args();
    args.extend([
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-vf".to_owned(),
        format!("scale={width}:{height}:flags=area,format=rgb24"),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "pipe:1".to_owned(),
    ]);
    let len = (width * height * 3) as usize;
    let _permit = SNAPSHOTS
        .acquire()
        .await
        .map_err(|_| "captures indisponibles".to_owned())?;
    let run = async {
        let mut p = Ffmpeg::spawn(ffmpeg, &args)?;
        let mut stdin = p.stdin;
        let writer = tokio::spawn(async move {
            let _ = stdin.write_all(&input).await;
            let _ = stdin.shutdown().await;
        });
        let mut output = vec![0u8; len];
        let read = read_picture(&mut p.stdout, &mut output).await;
        let _ = writer.await;
        let _ = p.child.wait().await;
        match read {
            Ok(Some(())) => Ok(output),
            Ok(None) => {
                let detail = p
                    .last_error
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                Err(format!("FFmpeg n'a pas produit d'image {detail}"))
            }
            Err(e) => Err(e.to_string()),
        }
    };
    tokio::time::timeout(SNAPSHOT_TIMEOUT, run)
        .await
        .map_err(|_| "image trop longue à décoder (délai dépassé)".to_owned())?
}

/// A photo given by the camera (JPEG), at most `max_width` wide, with the
/// privacy `masks` blacked out: one picture decoded, nothing else.
pub async fn photo_jpeg(
    ffmpeg: &str,
    jpeg: Bytes,
    max_width: u32,
    masks: &[[f32; 4]],
) -> Result<Bytes, String> {
    jpeg_from(ffmpeg, &photo_args(max_width, masks), jpeg).await
}

/// `jpeg` with the boxes `[x1, y1, x2, y2]` (fractions of the picture)
/// drawn in blue, as the interface shows them.
pub async fn boxed_jpeg(ffmpeg: &str, jpeg: Bytes, boxes: &[[f32; 4]]) -> Result<Bytes, String> {
    if boxes.is_empty() {
        return Ok(jpeg);
    }
    jpeg_from(ffmpeg, &boxed_args(boxes), jpeg).await
}

/// FFmpeg arguments drawing `boxes` on a JPEG read from standard input.
fn boxed_args(boxes: &[[f32; 4]]) -> Vec<String> {
    let mut filters: Vec<String> = boxes
        .iter()
        .map(|b| {
            let [x1, y1, x2, y2] = b.map(|v| v.clamp(0.0, 1.0));
            format!(
                "drawbox=x=iw*{x1:.4}:y=ih*{y1:.4}:w=iw*{:.4}:h=ih*{:.4}:color=0x3B82F6:t=max(2\\,iw/240)",
                (x2 - x1).max(0.0),
                (y2 - y1).max(0.0)
            )
        })
        .collect();
    filters.push("format=yuvj420p".to_owned());
    [
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "error",
        "-threads",
        "1",
        "-f",
        "jpeg_pipe",
        "-i",
        "pipe:0",
        "-vf",
        &filters.join(","),
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-c:v",
        "mjpeg",
        "-q:v",
        "3",
        "pipe:1",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Why there is no JPEG.
enum NoJpeg {
    /// FFmpeg ran and wrote no picture.
    Nothing(String),
    /// It could not run, or took too long.
    Failed(String),
}

impl NoJpeg {
    fn message(self) -> String {
        match self {
            Self::Nothing(m) | Self::Failed(m) => m,
        }
    }
}

/// Runs FFmpeg with `args` on `input` and returns the last JPEG it wrote.
async fn jpeg_from(ffmpeg: &str, args: &[String], input: Bytes) -> Result<Bytes, String> {
    run_jpeg(ffmpeg, args, input).await.map_err(NoJpeg::message)
}

/// [`jpeg_from`], telling why there is no picture.
async fn run_jpeg(ffmpeg: &str, args: &[String], input: Bytes) -> Result<Bytes, NoJpeg> {
    let _permit = SNAPSHOTS
        .acquire()
        .await
        .map_err(|_| NoJpeg::Failed("captures indisponibles".to_owned()))?;
    let run = async {
        let mut p = Ffmpeg::spawn(ffmpeg, args).map_err(NoJpeg::Failed)?;
        let mut stdin = p.stdin;
        // Write while reading, so that neither pipe can fill up and block.
        let writer = tokio::spawn(async move {
            let _ = stdin.write_all(&input).await;
            let _ = stdin.shutdown().await;
        });
        let mut output = Vec::new();
        (&mut p.stdout)
            .take(MAX_SNAPSHOT_OUTPUT as u64 + 1)
            .read_to_end(&mut output)
            .await
            .map_err(|e| NoJpeg::Failed(e.to_string()))?;
        let _ = writer.await;
        let status = p
            .child
            .wait()
            .await
            .map_err(|e| NoJpeg::Failed(e.to_string()))?;
        if output.len() > MAX_SNAPSHOT_OUTPUT {
            return Err(NoJpeg::Failed("capture trop volumineuse".to_owned()));
        }
        match last_jpeg(&output) {
            Some(jpeg) => Ok(Bytes::copy_from_slice(jpeg)),
            None => {
                let detail = p
                    .last_error
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                Err(NoJpeg::Nothing(format!(
                    "FFmpeg n'a pas produit d'image ({status}) {detail}"
                )))
            }
        }
    };
    tokio::time::timeout(SNAPSHOT_TIMEOUT, run)
        .await
        .map_err(|_| NoJpeg::Failed("capture trop longue (délai dépassé)".to_owned()))?
}

/// The last complete JPEG of concatenated JPEGs. Entropy-coded data escapes
/// 0xFF bytes, so an end-of-image marker followed by a start-of-image marker
/// only occurs between pictures.
fn last_jpeg(data: &[u8]) -> Option<&[u8]> {
    if !data.ends_with(&[0xff, 0xd9]) {
        return None;
    }
    let start = data
        .windows(4)
        .rposition(|w| w == [0xff, 0xd9, 0xff, 0xd8])
        .map_or(0, |i| i + 2);
    data[start..]
        .starts_with(&[0xff, 0xd8])
        .then(|| &data[start..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::VideoCodec;

    fn frame(seq: u64, is_key: bool) -> VideoFrame {
        VideoFrame {
            session: 1,
            seq,
            params: Arc::new(VideoParams {
                codec: VideoCodec::H264,
                rfc6381_codec: "avc1.42C01E".into(),
                width: 320,
                height: 240,
                clock_rate: 90_000,
                sample_entry: Bytes::from_static(&[0, 0, 0, 8, b'a', b'v', b'c', b'1']),
            }),
            pts: seq as i64 * 3600,
            is_key,
            wall_time: std::time::SystemTime::now(),
            loss: 0,
            audio: None,
            data: Bytes::from(vec![0; 10]),
        }
    }

    #[tokio::test]
    async fn feeding_is_renewed_at_a_key_frame_only() {
        let (tx, rx) = tokio::sync::broadcast::channel(16);
        // Already due: the non-key frames still go through, the key frame ends it.
        for seq in 1..4 {
            tx.send(frame(seq, false)).expect("send");
        }
        tx.send(frame(4, true)).expect("send");
        let mut out = Vec::new();
        let end = feed(
            frame(0, true),
            Vec::new(),
            rx,
            &mut out,
            tokio::time::Instant::now(),
        )
        .await
        .expect("feed");
        assert!(matches!(end, FeedEnd::Restart("renewed")));
        assert!(!out.is_empty());

        // Not due: the key frame is fed and the end of the tap closes it.
        let (tx, rx) = tokio::sync::broadcast::channel(16);
        tx.send(frame(1, false)).expect("send");
        tx.send(frame(2, true)).expect("send");
        drop(tx);
        let later = tokio::time::Instant::now() + Duration::from_secs(3600);
        let end = feed(frame(0, true), Vec::new(), rx, &mut Vec::new(), later)
            .await
            .expect("feed");
        assert!(matches!(end, FeedEnd::Closed));
    }

    #[test]
    fn draws_one_box_per_object() {
        let args = boxed_args(&[[0.25, 0.5, 0.75, 1.2]]);
        let vf = &args[args.iter().position(|a| a == "-vf").expect("-vf") + 1];
        assert_eq!(
            vf,
            "drawbox=x=iw*0.2500:y=ih*0.5000:w=iw*0.5000:h=ih*0.5000:color=0x3B82F6:t=max(2\\,iw/240),format=yuvj420p"
        );
    }

    #[test]
    fn zoom_region_around_small_motion_only() {
        // A cat of 70×50 pixels in a 2304×1296 picture: a square of 416
        // pixels around it (twice its size is smaller than that).
        let area = [
            1000.0 / 2304.0,
            600.0 / 1296.0,
            1070.0 / 2304.0,
            650.0 / 1296.0,
        ];
        let [x1, y1, x2, y2] = zoom_region(area, 2304, 1296).expect("zoom");
        let px = |v: f32, n: f32| (v * n).round();
        assert_eq!(px(x2, 2304.0) - px(x1, 2304.0), 416.0);
        assert_eq!(px(y2, 1296.0) - px(y1, 1296.0), 416.0);
        // Centred on the motion.
        assert_eq!(px(x1, 2304.0), 827.0);
        assert_eq!(px(y1, 1296.0), 417.0);
        // Near a corner: shifted inside the picture.
        let corner = zoom_region([0.0, 0.0, 0.01, 0.01], 2304, 1296).expect("zoom");
        assert_eq!(corner[0], 0.0);
        assert_eq!(corner[1], 0.0);
        let far = zoom_region([0.99, 0.99, 1.0, 1.0], 2304, 1296).expect("zoom");
        assert!(
            (far[2] - 1.0).abs() < 1e-6 && (far[3] - 1.0).abs() < 1e-6,
            "{far:?}"
        );
        // Large motion, or a small picture (a sub-stream): no zoom.
        assert_eq!(zoom_region([0.2, 0.2, 0.7, 0.9], 2304, 1296), None);
        assert_eq!(zoom_region([0.4, 0.4, 0.45, 0.45], 400, 300), None);
        // An empty area.
        assert_eq!(zoom_region([0.5, 0.5, 0.5, 0.6], 2304, 1296), None);
    }

    #[test]
    fn zoom_crops_after_masks_and_before_scaling() {
        let args = picture_args(
            base_args(),
            None,
            640,
            &[[0.0, 0.0, 0.1, 0.1]],
            Some([0.25, 0.5, 0.5, 1.0]),
        );
        let vf = &args[args.iter().position(|a| a == "-vf").expect("-vf") + 1];
        assert!(vf.starts_with("drawbox="), "{vf}");
        assert!(
            vf.contains(",crop=floor(iw*0.2500):floor(ih*0.5000):floor(iw*0.2500):floor(ih*0.5000),scale='min(640,iw)'"),
            "{vf}"
        );
    }

    #[test]
    fn masks_are_filled_before_scaling() {
        assert_eq!(mask_filters(&[]), "");
        let args = picture_args(base_args(), None, 640, &[[0.5, 0.0, 1.0, 0.25]], None);
        let vf = &args[args.iter().position(|a| a == "-vf").expect("-vf") + 1];
        assert!(
            vf.starts_with(
                "drawbox=x=floor(iw*0.5000):y=floor(ih*0.0000):w=ceil(iw*1.0000)-floor(iw*0.5000):h=ceil(ih*0.2500)-floor(ih*0.0000):color=black:t=fill,scale="
            ),
            "{vf}"
        );
    }

    /// Width and height read from the start-of-frame marker of a JPEG.
    fn jpeg_size(j: &[u8]) -> Option<(u16, u16)> {
        let mut i = 2;
        while i + 9 < j.len() {
            if j[i] != 0xff {
                return None;
            }
            let marker = j[i + 1];
            let len = usize::from(u16::from_be_bytes([j[i + 2], j[i + 3]]));
            if (0xc0..=0xc2).contains(&marker) {
                let h = u16::from_be_bytes([j[i + 5], j[i + 6]]);
                let w = u16::from_be_bytes([j[i + 7], j[i + 8]]);
                return Some((w, h));
            }
            i += 2 + len;
        }
        None
    }

    #[test]
    fn a_photo_is_read_as_a_jpeg() {
        let args = photo_args(1920, &[[0.0, 0.0, 0.5, 0.5]]);
        assert!(args.windows(2).any(|w| w == ["-f", "jpeg_pipe"]));
        let vf = &args[args.iter().position(|a| a == "-vf").expect("-vf") + 1];
        assert!(vf.contains("t=fill,scale='min(1920,iw)'"), "{vf}");
    }

    /// A real conversion: a 2560×1440 photo comes back 1920 wide, masked.
    #[tokio::test]
    async fn a_large_photo_is_reduced_and_masked() {
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=white:s=2560x1440",
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-c:v",
                "mjpeg",
                "pipe:1",
            ])
            .output();
        let Some(made) = made.ok().filter(|o| o.status.success()) else {
            eprintln!("ffmpeg missing: test skipped");
            return;
        };
        let photo = photo_jpeg(
            "ffmpeg",
            Bytes::from(made.stdout),
            1920,
            &[[0.0, 0.0, 0.5, 1.0]],
        )
        .await
        .expect("photo");
        assert_eq!(jpeg_size(&photo), Some((1920, 1080)));
        // A small photo keeps its size.
        let small = photo_jpeg("ffmpeg", photo.clone(), 4000, &[])
            .await
            .expect("photo");
        assert_eq!(jpeg_size(&small), Some((1920, 1080)));
        assert!(
            photo_jpeg("ffmpeg", Bytes::from_static(b"not a jpeg"), 1920, &[])
                .await
                .is_err()
        );
    }

    #[test]
    fn the_pictures_not_kept_are_dropped_first() {
        let args = picture_args(base_args(), Some(3.86), 640, &[[0.0, 0.0, 0.1, 0.1]], None);
        let vf = &args[args.iter().position(|a| a == "-vf").expect("-vf") + 1];
        assert!(vf.starts_with("select='gte(t,3.860)',drawbox="), "{vf}");
    }

    /// Four seconds of a moving picture: the last picture is the same as when
    /// all were encoded, and (nearly) alone to be.
    #[tokio::test]
    async fn only_the_last_picture_is_encoded() {
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("testsrc2=s=640x360:r=25:d=4")
            .args(["-c:v", "mpeg4", "-g", "100", "-movflags"])
            .args(["frag_keyframe+empty_moov", "-f", "mp4", "pipe:1"])
            .output();
        let Some(made) = made.ok().filter(|o| o.status.success()) else {
            eprintln!("ffmpeg missing: test skipped");
            return;
        };
        let mut input = TapInput {
            mp4: made.stdout.into(),
            width: 640,
            height: 360,
            last: 99.0 / 25.0,
        };
        let masks = [[0.0, 0.0, 0.5, 0.5]];
        let all = picture_args(base_args(), None, 320, &masks, None);
        let all = jpeg_from("ffmpeg", &all, input.mp4.clone())
            .await
            .expect("all");
        let last = last_picture("ffmpeg", &input, 320, &masks, None)
            .await
            .expect("last");
        assert_eq!(last, all);
        // Nothing decoded at the expected end: what there is.
        input.last = 60.0;
        let fallback = last_picture("ffmpeg", &input, 320, &masks, None)
            .await
            .expect("fallback");
        assert_eq!(fallback, all);
        // Nothing to decode at all.
        input.mp4 = Bytes::from_static(b"not a video");
        assert!(
            last_picture("ffmpeg", &input, 320, &masks, None)
                .await
                .is_err()
        );
    }

    #[test]
    fn keeps_the_last_jpeg() {
        let one = [0xff, 0xd8, 1, 0xff, 0x00, 0xff, 0xd9];
        let two = [0xff, 0xd8, 2, 0xff, 0xd9];
        let both: Vec<u8> = one.iter().chain(&two).copied().collect();
        assert_eq!(last_jpeg(&both), Some(&two[..]));
        assert_eq!(last_jpeg(&one), Some(&one[..]));
        assert_eq!(last_jpeg(&both[..both.len() - 1]), None, "truncated");
        assert_eq!(last_jpeg(b""), None);
    }

    #[test]
    fn analysis_keeps_aspect_ratio_with_even_sizes() {
        let p = |w, h| VideoParams {
            codec: VideoCodec::H265,
            rfc6381_codec: String::new(),
            width: w,
            height: h,
            clock_rate: 90_000,
            sample_entry: Bytes::new(),
        };
        assert_eq!(analysis_size(&p(768, 432), 320), (320, 180));
        assert_eq!(analysis_size(&p(1920, 1080), 320), (320, 180));
        assert_eq!(analysis_size(&p(640, 480), 320), (320, 240));
        assert_eq!(analysis_size(&p(200, 101), 320), (200, 100));
        assert!(
            grey_args(5, 320, 180)
                .iter()
                .any(|a| a == "fps=5,scale=320:180:flags=area,format=gray")
        );
    }

    /// Fragmented H.265 MP4 (a key frame every 2 s) read from a pipe with
    /// the detection's arguments decodes from its first key frame: with
    /// `-fflags nobuffer`, FFmpeg threw that frame away and the first
    /// pictures came out damaged (« Could not find ref with POC 0 »), seen
    /// as motion. Skipped without FFmpeg or libx265.
    #[test]
    fn the_detection_input_keeps_the_first_key_frame() {
        let source = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=10",
            ])
            .args([
                "-t",
                "4",
                "-c:v",
                "libx265",
                "-x265-params",
                "keyint=20:min-keyint=20:log-level=error",
            ])
            .args([
                "-tag:v",
                "hvc1",
                "-movflags",
                "frag_every_frame+empty_moov+default_base_moof",
            ])
            .args(["-f", "mp4", "-"])
            .output();
        let Some(source) = source
            .ok()
            .filter(|o| o.status.success() && !o.stdout.is_empty())
        else {
            eprintln!("FFmpeg or libx265 missing: skipped");
            return;
        };
        let mut child = std::process::Command::new("ffmpeg")
            .args(grey_args(5, 320, 180))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("ffmpeg runs");
        let mut stdin = child.stdin.take().expect("stdin");
        let input = source.stdout;
        let writer = std::thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(&input);
        });
        let out = child.wait_with_output().expect("ffmpeg ends");
        writer.join().expect("writer");
        let errors = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{errors}");
        assert!(!errors.contains("Could not find ref"), "{errors}");
        assert!(errors.trim().is_empty(), "{errors}");
        assert_eq!(out.stdout.len() % (320 * 180), 0);
        assert!(
            out.stdout.len() / (320 * 180) >= 19,
            "{} pictures",
            out.stdout.len() / (320 * 180)
        );
    }

    /// A polygonal mask blacked out by FFmpeg on a white picture (skipped
    /// without FFmpeg): no pixel of the polygon stays white.
    #[test]
    fn a_polygon_mask_hides_every_pixel_of_the_polygon() {
        let mask = rustnvr_core::PrivacyMask {
            name: "toit".into(),
            rect: [0.1, 0.1, 0.9, 0.8],
            points: vec![[0.5, 0.1], [0.9, 0.5], [0.6, 0.8], [0.1, 0.6]],
        };
        let (w, h) = (320usize, 180usize);
        let out = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("color=white:size={w}x{h}"))
            .args(["-frames:v", "1", "-vf"])
            .arg(format!("{},format=gray", mask_filters(&mask.rects())))
            .args(["-f", "rawvideo", "-"])
            .output();
        let Some(out) = out.ok().filter(|o| o.status.success()) else {
            eprintln!("FFmpeg missing: skipped");
            return;
        };
        assert_eq!(out.stdout.len(), w * h);
        let mut hidden_outside = 0;
        for y in 0..h {
            for x in 0..w {
                // Four points inside the pixel: any in the polygon counts.
                let touched =
                    [(0.2, 0.2), (0.8, 0.2), (0.2, 0.8), (0.8, 0.8)]
                        .iter()
                        .any(|&(dx, dy)| {
                            mask.contains((x as f32 + dx) / w as f32, (y as f32 + dy) / h as f32)
                        });
                let value = out.stdout[y * w + x];
                if touched {
                    assert!(value < 32, "pixel ({x}, {y}) of the polygon shows: {value}");
                } else if value < 32 {
                    hidden_outside += 1;
                }
            }
        }
        // Wider than the polygon along its slanted sides, but not the box.
        let polygon_area = 0.5 * 0.7 * 0.8 * (w * h) as f64;
        assert!(
            f64::from(hidden_outside) < polygon_area * 0.25,
            "{hidden_outside} pixels hidden outside"
        );
    }
}
