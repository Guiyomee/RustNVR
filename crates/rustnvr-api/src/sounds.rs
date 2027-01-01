//! Sounds played through a camera's loudspeaker (as « Parler »
//! does, [`rustnvr_stream::loudspeaker`]).
//!
//! * A library of sounds, in `<config folder>/sounds`: each one a WAV file
//!   already in the camera's form (8 kHz, mono, 16 bits), and `index.json`
//!   with their names. A file sent (`POST /sounds?name=…`, MP3, WAV, OGG,
//!   M4A, WebM…) is converted once, by FFmpeg (without it, WAV only), its
//!   silences at both ends cut and its level brought to the same peak.
//! * Three sounds come with RustNVR (`builtin-chime`, `builtin-beep`,
//!   `builtin-alarm`), made by the code: no file, nothing to remove.
//! * `POST /cameras/{id}/sounds/{sound}/play` opens the loudspeaker and sends
//!   the sound in real time; the same rights and the same « one at a time »
//!   as talking. `POST /cameras/{id}/sounds/stop` stops it.

use crate::auth::Principal;
use crate::routes::{ApiError, control};
use crate::state::ApiState;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rustnvr_stream::Loudspeaker;
use rustnvr_stream::backchannel::RATE;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::path::{Path as FsPath, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// Longest sound kept.
pub(crate) const MAX_SECONDS: u32 = 60;
/// Largest file sent.
pub(crate) const MAX_UPLOAD_BYTES: usize = 10 * 1024 * 1024;
/// Most sounds in the library (those of RustNVR not counted).
const MAX_SOUNDS: usize = 50;
/// Longest name.
const MAX_NAME: usize = 64;
const INDEX: &str = "index.json";
const BUILTIN_PREFIX: &str = "builtin-";
/// The sounds of RustNVR: identifier and name (the interface translates
/// them by identifier).
const BUILTINS: [(&str, &str); 3] = [
    ("builtin-chime", "Chime"),
    ("builtin-beep", "Beep"),
    ("builtin-alarm", "Alarm"),
];
/// FFmpeg may take this long to convert a file.
const CONVERT_TIMEOUT: Duration = Duration::from_secs(60);
/// Each RTSP step with the camera waits this long at most.
const CAMERA_TIMEOUT: Duration = Duration::from_secs(8);
/// Samples sent every 20 ms.
const PACKET: usize = 160;
/// Silence sent before a sound: a camera wakes its loudspeaker up when the
/// sound starts and loses the first moments (a Reolink doorbell, 16/12,
/// played nothing of sounds of 0.4 s and 1 s after 100 ms).
const LEAD_IN_SECONDS: f32 = 1.0;
/// Silence sent after a sound, before closing: the camera holds a second or
/// two of sound before playing it, and drops what it holds when the
/// session closes; this silence pushes the end of the sound out (a whoosh
/// of 0.4 s was heard only so, 16/12, where waiting without sending lost
/// it).
const TAIL_SECONDS: f32 = 2.0;
/// Loudest sample after the level is brought up or down (-1 dBFS).
const PEAK: f32 = 0.89 * 32_767.0;

/// The library, and the sounds being played.
#[derive(Default)]
pub(crate) struct Sounds {
    /// `<config folder>/sounds`; unset: only the sounds of RustNVR.
    dir: OnceLock<PathBuf>,
    /// One change of the library at a time.
    write: tokio::sync::Mutex<()>,
    /// How to stop the sound playing on each camera.
    playing: Mutex<HashMap<String, CancellationToken>>,
    /// Names of the sounds of RustNVR in every language, lower case: no
    /// sound of the library may take one (Home Assistant would offer two
    /// « Carillon » and play the first).
    reserved: OnceLock<Vec<String>>,
}

impl Sounds {
    pub(crate) fn set_dir(&self, dir: PathBuf) {
        let _ = self.dir.set(dir);
    }

    fn dir(&self) -> Option<PathBuf> {
        self.dir.get().cloned()
    }

    pub(crate) fn set_reserved_names(&self, names: Vec<String>) {
        let names = names.iter().map(|n| n.trim().to_lowercase()).collect();
        let _ = self.reserved.set(names);
    }

    /// Whether `name` is that of a sound of RustNVR (any language).
    fn reserved(&self, name: &str) -> bool {
        let name = name.trim().to_lowercase();
        BUILTINS.iter().any(|(_, n)| n.to_lowercase() == name)
            || self.reserved.get().is_some_and(|r| r.contains(&name))
    }

    fn playing(&self) -> std::sync::MutexGuard<'_, HashMap<String, CancellationToken>> {
        self.playing.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A sound of the library, as stored in `index.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Stored {
    id: String,
    name: String,
    duration_ms: u64,
    created_ms: i64,
}

/// A sound, in `GET /sounds`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SoundDto {
    /// Identifier (`[a-z0-9-]`).
    pub(crate) id: String,
    /// Name given to it (for those of RustNVR, an English name the interface
    /// translates by identifier).
    pub(crate) name: String,
    /// Length.
    pub(crate) duration_ms: u64,
    /// Comes with RustNVR: cannot be renamed or removed.
    pub(crate) builtin: bool,
}

/// Answer of `GET /sounds`.
#[derive(Serialize)]
pub(crate) struct SoundsDto {
    sounds: Vec<SoundDto>,
    /// Longest sound kept, in seconds.
    max_seconds: u32,
    /// Largest file sent, in bytes.
    max_bytes: usize,
    /// Files of any format are converted (FFmpeg); `false`: WAV only.
    any_format: bool,
    /// The library can be changed (a configuration folder to keep it in).
    writable: bool,
}

/// Answer of `POST /cameras/{id}/sounds/{sound}/play`.
#[derive(Serialize)]
pub(crate) struct PlayDto {
    /// Length of the sound sent.
    pub(crate) duration_ms: u64,
}

fn duration_ms(samples: usize) -> u64 {
    samples as u64 * 1000 / u64::from(RATE)
}

fn is_builtin(id: &str) -> bool {
    id.starts_with(BUILTIN_PREFIX)
}

/// A sound identifier as written in a path: never a way out of the folder.
fn valid_id(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A name as typed, cleaned; or why not.
fn clean_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!("nom attendu, {MAX_NAME} caractères au plus"));
    }
    Ok(name.to_owned())
}

/// An identifier for `name`, not taken by `taken` nor by those of RustNVR.
fn new_id(name: &str, taken: &[Stored]) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        let c = match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let mut base: String = slug.trim_end_matches('-').chars().take(40).collect();
    if base.is_empty() || is_builtin(&base) {
        base = format!("son-{base}").trim_end_matches('-').to_owned();
    }
    let free = |id: &str| !taken.iter().any(|s| s.id == id);
    if free(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| free(id))
        .unwrap_or(base)
}

// --- Sounds of RustNVR ------------------------------------------------------

/// Samples at 8 kHz (from -1 to 1) brought to the usual peak, as 16 bits.
fn to_pcm(samples: &[f32]) -> Vec<i16> {
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let gain = if peak > 0.0 { PEAK / peak } else { 0.0 };
    // Within ±PEAK: fits in 16 bits.
    samples.iter().map(|s| (s * gain).round() as i16).collect()
}

fn secs(seconds: f32) -> usize {
    (seconds * RATE as f32) as usize
}

/// Two bell notes, « ding-dong ».
fn chime() -> Vec<i16> {
    let mut out = vec![0f32; secs(2.0)];
    for (freq, start, length) in [(659.25f32, 0.0f32, 1.0f32), (523.25, 0.6, 1.4)] {
        let first = secs(start);
        for i in 0..secs(length) {
            let t = i as f32 / RATE as f32;
            // A short attack, then a bell's decay, with its octave.
            let envelope = (t * 200.0).min(1.0) * (-t * 3.0).exp();
            let v = (TAU * freq * t).sin() + 0.3 * (2.0 * TAU * freq * t).sin();
            if let Some(o) = out.get_mut(first + i) {
                *o += envelope * v;
            }
        }
    }
    to_pcm(&out)
}

/// Three short beeps.
fn beep() -> Vec<i16> {
    let mut out = Vec::new();
    for _ in 0..3 {
        let n = secs(0.15);
        let fade = secs(0.005);
        out.extend((0..n).map(|i| {
            let t = i as f32 / RATE as f32;
            let edge = (i.min(n - i) as f32 / fade as f32).min(1.0);
            edge * (TAU * 1000.0 * t).sin()
        }));
        out.extend(std::iter::repeat_n(0.0, secs(0.12)));
    }
    to_pcm(&out)
}

/// A siren going up and down for three seconds.
fn alarm() -> Vec<i16> {
    let mut phase = 0f32;
    let out: Vec<f32> = (0..secs(3.0))
        .map(|i| {
            let t = i as f32 / RATE as f32;
            // 700 Hz → 1300 Hz → 700 Hz every 0.75 s.
            let cycle = (t / 0.75).fract();
            let ramp = 1.0 - (2.0 * cycle - 1.0).abs();
            phase = (phase + TAU * (700.0 + 600.0 * ramp) / RATE as f32) % TAU;
            phase.sin()
        })
        .collect();
    to_pcm(&out)
}

fn builtin_samples(id: &str) -> Option<Vec<i16>> {
    match id {
        "builtin-chime" => Some(chime()),
        "builtin-beep" => Some(beep()),
        "builtin-alarm" => Some(alarm()),
        _ => None,
    }
}

// --- WAV ------------------------------------------------------------------

/// A WAV file of 16-bit mono samples at 8 kHz.
fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    // At most 60 s at 8 kHz: far below 4 GiB.
    let data = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + samples.len() * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// A 16-bit PCM WAV file: its rate, channels and interleaved samples.
fn parse_wav(b: &[u8]) -> Option<(u32, u16, Vec<i16>)> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let u16_at = |at: usize| b.get(at..at + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
    let u32_at = |at: usize| {
        b.get(at..at + 4)
            .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    };
    let mut format = None;
    let mut at = 12;
    while at + 8 <= b.len() {
        let id = &b[at..at + 4];
        let size = usize::try_from(u32_at(at + 4)?).ok()?;
        let body = at + 8;
        let end = body.checked_add(size)?.min(b.len());
        if id == b"fmt " {
            let kind = u16_at(body)?;
            let channels = u16_at(body + 2)?;
            let rate = u32_at(body + 4)?;
            let bits = u16_at(body + 14)?;
            // PCM, or « extensible » holding PCM.
            if (kind != 1 && kind != 0xFFFE) || bits != 16 || channels == 0 || rate == 0 {
                return None;
            }
            format = Some((rate, channels));
        } else if id == b"data" {
            let (rate, channels) = format?;
            let samples = b[body..end]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|x| i16::from_le_bytes(*x))
                .collect();
            return Some((rate, channels, samples));
        }
        // Chunks are padded to an even length.
        at = end + (size & 1);
    }
    None
}

/// Interleaved samples to mono at 8 kHz: channels averaged, then each output
/// sample the mean of the input ones it covers (or between two, when the
/// input is slower).
pub(crate) fn to_mono_8k(rate: u32, channels: u16, interleaved: &[i16]) -> Vec<f32> {
    let channels = usize::from(channels);
    let mono: Vec<f32> = interleaved
        .chunks_exact(channels)
        .map(|c| c.iter().map(|&s| f32::from(s)).sum::<f32>() / channels as f32)
        .collect();
    if rate == RATE || mono.is_empty() {
        return mono;
    }
    let step = f64::from(rate) / f64::from(RATE);
    let count = (mono.len() as f64 / step) as usize;
    (0..count)
        .map(|j| {
            let start = j as f64 * step;
            let end = start + step;
            if step >= 1.0 {
                let a = start as usize;
                let b = (end.ceil() as usize).min(mono.len()).max(a + 1);
                mono[a..b].iter().sum::<f32>() / (b - a) as f32
            } else {
                let a = start as usize;
                let frac = (start - a as f64) as f32;
                let next = mono.get(a + 1).copied().unwrap_or(mono[a]);
                mono[a] * (1.0 - frac) + next * frac
            }
        })
        .collect()
}

/// A decoded sound (8 kHz mono, any level) made ready to keep: silences at
/// both ends cut, at most [`MAX_SECONDS`], brought to the usual peak.
pub(crate) fn finish(samples: &[f32]) -> Result<Vec<i16>, String> {
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    if peak < 100.0 {
        return Err("le son est vide (silence)".to_owned());
    }
    // Below 2 % of the peak at the ends: silence or noise before speaking.
    let floor = peak / 50.0;
    let margin = secs(0.02);
    let first = samples.iter().position(|s| s.abs() > floor).unwrap_or(0);
    let last = samples
        .iter()
        .rposition(|s| s.abs() > floor)
        .unwrap_or(samples.len() - 1);
    let kept = &samples[first.saturating_sub(margin)..(last + 1 + margin).min(samples.len())];
    if kept.len() > secs(MAX_SECONDS as f32) {
        return Err(format!("le son dure plus de {MAX_SECONDS} s"));
    }
    Ok(to_pcm(kept))
}

/// Forms of sound files FFmpeg may read (its demuxers): files of their own,
/// never lists of other files.
const SOUND_FORMATS: &str = "mp3,wav,w64,ogg,flac,mov,mp4,m4a,matroska,webm,aac,aiff,caf,amr,asf,ac3,eac3,au,avi,mpeg,mpegts";

/// Decodes a file sent with FFmpeg, to mono 8 kHz.
async fn decode_with_ffmpeg(ffmpeg: &str, dir: &FsPath, bytes: &[u8]) -> Result<Vec<f32>, String> {
    let mut name = [0u8; 8];
    getrandom::fill(&mut name).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(
        ".upload-{}.tmp",
        name.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ));
    tokio::fs::write(&tmp, bytes)
        .await
        .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    let mut cmd = Command::from(rustnvr_core::child::command(ffmpeg));
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error"])
        // The file sent, and nothing it would point to: no playlist, no
        // other file or address.
        .args(["-protocol_whitelist", "file"])
        .args(["-format_whitelist", SOUND_FORMATS])
        .arg("-i")
        .arg(&tmp)
        .args([
            "-map",
            "0:a:0",
            "-vn",
            "-t",
            "61",
            "-ac",
            "1",
            "-ar",
            "8000",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(CONVERT_TIMEOUT, cmd.output()).await;
    let _ = tokio::fs::remove_file(&tmp).await;
    let output = output
        .map_err(|_| "conversion trop longue".to_owned())?
        .map_err(|e| format!("cannot start FFmpeg: {e}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let last = crate::hwaccel::failure_reason(&detail).unwrap_or_default();
        return Err(format!(
            "FFmpeg ne lit pas ce fichier comme un son : {last}"
        ));
    }
    Ok(output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|x| f32::from(i16::from_le_bytes(*x)))
        .collect())
}

// --- The library on disk -----------------------------------------------------

fn read_index(dir: &FsPath) -> Vec<Stored> {
    match std::fs::read(dir.join(INDEX)) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "sound list unreadable: starting from none");
            Vec::new()
        }),
        Err(_) => Vec::new(),
    }
}

/// Writes `bytes` to `path` through a temporary file.
fn write_atomic(path: &FsPath, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, path)
}

fn write_index(dir: &FsPath, sounds: &[Stored]) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(sounds).map_err(std::io::Error::other)?;
    write_atomic(&dir.join(INDEX), &json)
}

fn dto(s: &Stored) -> SoundDto {
    SoundDto {
        id: s.id.clone(),
        name: s.name.clone(),
        duration_ms: s.duration_ms,
        builtin: false,
    }
}

/// Every sound: those of RustNVR first, then the library.
async fn all(state: &ApiState) -> Vec<SoundDto> {
    let mut list: Vec<SoundDto> = BUILTINS
        .iter()
        .map(|(id, name)| SoundDto {
            id: (*id).to_owned(),
            name: (*name).to_owned(),
            duration_ms: builtin_samples(id).map_or(0, |s| duration_ms(s.len())),
            builtin: true,
        })
        .collect();
    if let Some(dir) = state.sounds.dir() {
        let stored = tokio::task::spawn_blocking(move || read_index(&dir))
            .await
            .unwrap_or_default();
        list.extend(stored.iter().map(dto));
    }
    list
}

/// The samples of sound `id`.
async fn samples_of(state: &ApiState, id: &str) -> Result<Vec<i16>, ApiError> {
    let missing = || ApiError::not_found(format!("aucun son {id:?}"));
    if let Some(s) = builtin_samples(id) {
        return Ok(s);
    }
    if !valid_id(id) {
        return Err(missing());
    }
    let dir = state.sounds.dir().ok_or_else(missing)?;
    let path = dir.join(format!("{id}.wav"));
    let bytes = tokio::fs::read(&path).await.map_err(|_| missing())?;
    parse_wav(&bytes)
        .map(|(_, _, s)| s)
        .ok_or_else(|| ApiError::internal(format!("son {id:?} illisible")))
}

/// Home Assistant offers the sounds as options: they changed.
fn library_changed(state: &ApiState) {
    let _ = state.events.send(rustnvr_core::NvrEvent::CamerasChanged);
}

/// A sound that can be played through the loudspeakers (for Home Assistant
/// and the AI assistant).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundInfo {
    /// Identifier (`[a-z0-9-]`); those of RustNVR start with `builtin-`.
    pub id: String,
    /// Name given to it; for those of RustNVR, an English name (`Chime`).
    pub name: String,
    /// Comes with RustNVR.
    pub builtin: bool,
}

impl ApiState {
    /// Every sound that can be played through the loudspeakers: those of
    /// RustNVR first.
    pub async fn sound_list(&self) -> Vec<SoundInfo> {
        all(self)
            .await
            .into_iter()
            .map(|s| SoundInfo {
                id: s.id,
                name: s.name,
                builtin: s.builtin,
            })
            .collect()
    }

    /// Plays `sound` (its identifier, or its name in any case) through the
    /// loudspeaker of `camera`; its length in milliseconds once the camera
    /// accepted. No account check: for Home Assistant (MQTT) and callers
    /// that checked the rights.
    pub async fn play_sound(self: &Arc<Self>, camera: &str, sound: &str) -> Result<u64, String> {
        let wanted = sound.trim();
        let id = self
            .sound_list()
            .await
            .into_iter()
            .find(|s| s.id == wanted || s.name.to_lowercase() == wanted.to_lowercase())
            .map(|s| s.id)
            .ok_or_else(|| format!("aucun son {wanted:?}"))?;
        start(self, camera, &id)
            .await
            .map_err(|e| e.message().to_owned())
    }

    /// Stops the sound playing through the loudspeaker of `camera`, if any.
    pub fn stop_sound(&self, camera: &str) {
        if let Some(token) = self.sounds.playing().get(camera) {
            token.cancel();
        }
    }
}

// --- Routes ------------------------------------------------------------------

/// `GET /sounds`.
pub(crate) async fn list(State(state): State<Arc<ApiState>>) -> Json<SoundsDto> {
    Json(SoundsDto {
        sounds: all(&state).await,
        max_seconds: MAX_SECONDS,
        max_bytes: MAX_UPLOAD_BYTES,
        any_format: state.ffmpeg_ok(),
        writable: state.sounds.dir().is_some(),
    })
}

/// Query of `POST /sounds`.
#[derive(Deserialize)]
pub(crate) struct UploadQuery {
    name: String,
}

/// `POST /sounds?name=…`: the file in the body, with a sound or video type
/// (`audio/mpeg`, `audio/webm`…) or `application/octet-stream`. A page of
/// another site cannot send those without a CORS preflight (never granted).
pub(crate) async fn upload(
    State(state): State<Arc<ApiState>>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<SoundDto>), ApiError> {
    let kind = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !(kind.starts_with("audio/")
        || kind.starts_with("video/")
        || kind.starts_with("application/octet-stream"))
    {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "envoyez le fichier avec un type audio/… ou application/octet-stream",
        ));
    }
    let name = clean_name(&query.name).map_err(ApiError::bad_request)?;
    let dir = state.sounds.dir().ok_or_else(|| {
        ApiError::unavailable("pas de dossier de configuration où garder les sons")
    })?;
    if body.is_empty() {
        return Err(ApiError::bad_request("fichier vide"));
    }
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::internal(format!("cannot create {}: {e}", dir.display())))?;
    let decoded = if state.ffmpeg_ok() {
        decode_with_ffmpeg(&state.live_settings().ffmpeg, &dir, &body).await
    } else {
        parse_wav(&body)
            .map(|(rate, channels, s)| to_mono_8k(rate, channels, &s))
            .ok_or_else(|| "sans FFmpeg, seuls les fichiers WAV 16 bits sont acceptés".to_owned())
    }
    .map_err(ApiError::bad_request)?;
    let samples = finish(&decoded).map_err(ApiError::bad_request)?;

    let _write = state.sounds.write.lock().await;
    let created_ms = crate::state::unix_ms(std::time::SystemTime::now());
    let reserved = state.sounds.reserved(&name);
    let stored = tokio::task::spawn_blocking(move || -> Result<Stored, ApiError> {
        let mut index = read_index(&dir);
        if index.len() >= MAX_SOUNDS {
            return Err(ApiError::bad_request(format!("{MAX_SOUNDS} sons au plus")));
        }
        let taken = index
            .iter()
            .any(|s| s.name.to_lowercase() == name.to_lowercase());
        if reserved || taken {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "conflict",
                format!("un son s'appelle déjà {name:?}"),
            ));
        }
        let sound = Stored {
            id: new_id(&name, &index),
            name,
            duration_ms: duration_ms(samples.len()),
            created_ms,
        };
        write_atomic(&dir.join(format!("{}.wav", sound.id)), &wav_bytes(&samples))
            .map_err(|e| ApiError::internal(e.to_string()))?;
        index.push(sound.clone());
        write_index(&dir, &index).map_err(|e| ApiError::internal(e.to_string()))?;
        Ok(sound)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    tracing::info!(sound = %stored.id, duration_ms = stored.duration_ms, "sound added");
    library_changed(&state);
    Ok((StatusCode::CREATED, Json(dto(&stored))))
}

/// Body of `PUT /sounds/{id}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RenameInput {
    name: String,
}

/// `PUT /sounds/{id}`: renames a sound of the library.
pub(crate) async fn rename(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    Json(input): Json<RenameInput>,
) -> Result<Json<SoundDto>, ApiError> {
    if is_builtin(&id) {
        return Err(ApiError::bad_request(
            "les sons de RustNVR ne se renomment pas",
        ));
    }
    let name = clean_name(&input.name).map_err(ApiError::bad_request)?;
    let dir = state
        .sounds
        .dir()
        .ok_or_else(|| ApiError::not_found(format!("aucun son {id:?}")))?;
    let _write = state.sounds.write.lock().await;
    let reserved = state.sounds.reserved(&name);
    let sound = tokio::task::spawn_blocking(move || -> Result<Stored, ApiError> {
        let mut index = read_index(&dir);
        let taken = index
            .iter()
            .any(|s| s.id != id && s.name.to_lowercase() == name.to_lowercase());
        if reserved || taken {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "conflict",
                format!("un son s'appelle déjà {name:?}"),
            ));
        }
        let sound = index
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| ApiError::not_found(format!("aucun son {id:?}")))?;
        sound.name = name;
        let sound = sound.clone();
        write_index(&dir, &index).map_err(|e| ApiError::internal(e.to_string()))?;
        Ok(sound)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    library_changed(&state);
    Ok(Json(dto(&sound)))
}

/// `DELETE /sounds/{id}`.
pub(crate) async fn remove(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if is_builtin(&id) {
        return Err(ApiError::bad_request(
            "les sons de RustNVR ne se suppriment pas",
        ));
    }
    if !valid_id(&id) {
        return Err(ApiError::not_found(format!("aucun son {id:?}")));
    }
    let dir = state
        .sounds
        .dir()
        .ok_or_else(|| ApiError::not_found(format!("aucun son {id:?}")))?;
    let _write = state.sounds.write.lock().await;
    tokio::task::spawn_blocking(move || -> Result<(), ApiError> {
        let mut index = read_index(&dir);
        let before = index.len();
        index.retain(|s| s.id != id);
        if index.len() == before {
            return Err(ApiError::not_found(format!("aucun son {id:?}")));
        }
        write_index(&dir, &index).map_err(|e| ApiError::internal(e.to_string()))?;
        // `id` passed `valid_id` and is in the index: never a path.
        let _ = std::fs::remove_file(dir.join(format!("{id}.wav")));
        Ok(())
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;
    library_changed(&state);
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /sounds/{id}/audio`: the sound as a WAV file, to listen to it.
pub(crate) async fn audio(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let samples = samples_of(&state, &id).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        wav_bytes(&samples),
    )
        .into_response())
}

/// `POST /cameras/{id}/sounds/{sound}/play`.
pub(crate) async fn play(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
    Path((camera, sound)): Path<(String, String)>,
) -> Result<(StatusCode, Json<PlayDto>), ApiError> {
    if !crate::talk::may_talk(&state, principal.as_deref()).await {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "ce compte n'a pas le droit de parler par les caméras",
        ));
    }
    let duration_ms = start(&state, &camera, &sound).await?;
    Ok((StatusCode::ACCEPTED, Json(PlayDto { duration_ms })))
}

/// `POST /cameras/{id}/sounds/stop`: stops the sound playing on the camera
/// (not someone talking).
pub(crate) async fn stop(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<Principal>>,
    Path(camera): Path<String>,
) -> Result<StatusCode, ApiError> {
    if !crate::talk::may_talk(&state, principal.as_deref()).await {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "ce compte n'a pas le droit de parler par les caméras",
        ));
    }
    state.stop_sound(&camera);
    Ok(StatusCode::NO_CONTENT)
}

/// Plays sound `sound` on camera `camera`: opens its backchannel (an error
/// if the camera refuses), then sends the sound in real time in the
/// background. Its length. Rights are checked by the caller.
pub(crate) async fn start(
    state: &Arc<ApiState>,
    camera: &str,
    sound: &str,
) -> Result<u64, ApiError> {
    if state.camera(camera).is_none() {
        return Err(ApiError::not_found(format!("no camera {camera:?}")));
    }
    let samples = samples_of(state, sound).await?;
    send(state, camera, sound, samples).await
}

/// Sends `samples` (8 kHz mono, `what` in the log) through the loudspeaker
/// of `camera`, as [`start`] does.
pub(crate) async fn send(
    state: &Arc<ApiState>,
    camera: &str,
    what: &str,
    mut samples: Vec<i16>,
) -> Result<u64, ApiError> {
    let (target, _) = control(state)?
        .target(camera.to_owned())
        .await
        .ok_or_else(|| ApiError::not_found("pas de flux RTSP pour cette caméra"))?;
    let speaking = state.talk.reserve(camera).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "conflict",
            "quelqu'un parle déjà par cette caméra",
        )
    })?;
    let mut back = match Loudspeaker::open(&target, CAMERA_TIMEOUT).await {
        Ok(b) => b,
        Err(e) => {
            crate::talk::refused(state, camera, e.to_string());
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "camera_refused",
                format!("la caméra n'a pas ouvert son haut-parleur : {e}"),
            ));
        }
    };
    // Silence first (cameras cut the very start) and after (it pushes the
    // end out of the camera's buffer), in whole packets.
    samples.splice(0..0, std::iter::repeat_n(0, secs(LEAD_IN_SECONDS)));
    let end = (samples.len() + secs(TAIL_SECONDS)).div_ceil(PACKET) * PACKET;
    samples.resize(end, 0);
    let duration = duration_ms(samples.len());
    let stop = CancellationToken::new();
    state
        .sounds
        .playing()
        .insert(camera.to_owned(), stop.clone());
    tracing::info!(%camera, sound = %what, duration_ms = duration, "playing a sound through the camera");
    let state = state.clone();
    let camera = camera.to_owned();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        let mut stopped = false;
        for packet in samples.chunks(PACKET) {
            tokio::select! {
                _ = tick.tick() => {}
                () = stop.cancelled() => { stopped = true; break; }
                () = state.shutdown.cancelled() => { stopped = true; break; }
            }
            if let Err(e) = back.send(packet).await {
                tracing::warn!(%camera, error = %e, "sound through the camera stopped");
                stopped = true;
                break;
            }
        }
        back.close().await;
        state.sounds.playing().remove(&camera);
        drop(speaking);
        tracing::info!(%camera, stopped, "sound through the camera ended");
    });
    Ok(duration)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[tokio::test]
    async fn ffmpeg_reads_sounds_but_no_list_of_files() {
        use std::process::Command as Run;
        let dir = tempfile::tempdir().unwrap();
        if Run::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let at = |name: &str| dir.path().join(name);
        for name in [
            "a.wav", "a.mp3", "a.ogg", "a.flac", "a.m4a", "a.webm", "a.aac", "a.aiff", "a.mp4",
        ] {
            let made = Run::new("ffmpeg")
                .args(["-loglevel", "error", "-f", "lavfi", "-i"])
                .arg("sine=frequency=440:duration=1")
                .arg(at(name))
                .status()
                .unwrap();
            if !made.success() {
                continue; // an FFmpeg without that encoder
            }
            let bytes = std::fs::read(at(name)).unwrap();
            let sound = decode_with_ffmpeg("ffmpeg", dir.path(), &bytes).await;
            let samples = sound.unwrap_or_else(|e| panic!("{name}: {e}")).len();
            assert!((7_000..10_000).contains(&samples), "{name}: {samples}");
        }
        // Lists that would make FFmpeg open another file.
        let wav = at("a.wav");
        for list in [
            format!("ffconcat version 1.0\nfile '{}'\n", wav.display()),
            format!(
                "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\n{}\n#EXT-X-ENDLIST\n",
                wav.display()
            ),
        ] {
            let read = decode_with_ffmpeg("ffmpeg", dir.path(), list.as_bytes()).await;
            assert!(read.is_err(), "{list}");
        }
    }

    #[test]
    fn the_sounds_of_rustnvr_are_made_by_the_code() {
        for (id, _) in BUILTINS {
            let s = builtin_samples(id).unwrap();
            assert!(
                s.len() > secs(0.5) && s.len() <= secs(3.0),
                "{id}: {}",
                s.len()
            );
            let peak = s.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!((29_000..=29_200).contains(&peak), "{id}: peak {peak}");
        }
        assert!(builtin_samples("builtin-other").is_none());
    }

    #[test]
    fn a_wav_file_is_read_back_as_written() {
        let samples: Vec<i16> = (0..800).map(|i| (i * 37 % 2000 - 1000) as i16).collect();
        let (rate, channels, back) = parse_wav(&wav_bytes(&samples)).unwrap();
        assert_eq!((rate, channels), (RATE, 1));
        assert_eq!(back, samples);
        assert!(parse_wav(b"RIFF\0\0\0\0WAVEjunk").is_none());
        assert!(parse_wav(b"not a wav file at all").is_none());
    }

    #[test]
    fn stereo_16_khz_becomes_mono_8_khz() {
        // One second of stereo at 16 kHz: left 1000, right 3000.
        let interleaved: Vec<i16> = (0..16_000).flat_map(|_| [1000i16, 3000]).collect();
        let mono = to_mono_8k(16_000, 2, &interleaved);
        assert_eq!(mono.len(), 8_000);
        assert!(mono.iter().all(|&s| (s - 2000.0).abs() < 0.01));
        // Slower than 8 kHz: stretched.
        let slow = to_mono_8k(4_000, 1, &[500i16; 4_000]);
        assert_eq!(slow.len(), 8_000);
    }

    #[test]
    fn a_sound_is_trimmed_and_brought_to_the_same_level() {
        let mut s = vec![0f32; secs(1.0)];
        s.extend((0..secs(0.5)).map(|i| 3000.0 * (TAU * 440.0 * i as f32 / RATE as f32).sin()));
        s.extend(std::iter::repeat_n(10f32, secs(1.0)));
        let out = finish(&s).unwrap();
        // The silences around are cut (20 ms kept on each side).
        assert!(out.len() <= secs(0.5) + 2 * secs(0.02) + 1, "{}", out.len());
        let peak = out.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!((29_000..=29_200).contains(&peak), "{peak}");
        assert!(finish(&[20f32].repeat(secs(1.0))).is_err(), "silence");
        assert!(finish(&[5000f32].repeat(secs(61.0))).is_err(), "too long");
    }

    #[test]
    fn names_and_identifiers() {
        assert_eq!(clean_name("  Bonjour  ").unwrap(), "Bonjour");
        assert!(clean_name("").is_err());
        assert!(clean_name(&"a".repeat(65)).is_err());
        assert!(clean_name("a\nb").is_err());
        let taken = vec![Stored {
            id: "deposez-le-colis".into(),
            name: "x".into(),
            duration_ms: 1,
            created_ms: 0,
        }];
        assert_eq!(new_id("Déposez le colis !", &[]), "deposez-le-colis");
        assert_eq!(new_id("Déposez le colis", &taken), "deposez-le-colis-2");
        assert_eq!(new_id("builtin-chime", &[]), "son-builtin-chime");
        assert_eq!(new_id("???", &[]), "son");
        assert!(valid_id("deposez-le-colis-2"));
        assert!(!valid_id("../config"));
        assert!(!valid_id("a/b"));
        assert!(!valid_id(""));
    }
}
