//! Journeys between cameras (see `rustnvr_core::journey`): the arrows,
//! chosen by the administrators, and the journeys found by the application
//! (events grouped by `journey`).

use crate::dto::EventDto;
use crate::routes::ApiError;
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Path, State};
use rustnvr_core::DetectionEvent;
use rustnvr_core::journey::{JourneyDirection, JourneySettings, direction};
use serde::Serialize;
use std::sync::Arc;

fn database(state: &ApiState) -> Result<&rustnvr_storage::Database, ApiError> {
    state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("events are not available on this server"))
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    tracing::warn!(error = %e, "database error");
    ApiError::internal(e.to_string())
}

/// What a journey video shows of each of its cameras: `(index of the step,
/// from, to)` in ms since the Unix epoch. `before_ms` before the first
/// camera, the next one as soon as it sees the object, `after_ms` after the
/// last; at most `max_part_ms` per camera and `max_total_ms` in all.
/// `steps`: start and end of each event, in order.
pub fn video_periods(
    steps: &[(i64, Option<i64>)],
    before_ms: i64,
    after_ms: i64,
    max_part_ms: i64,
    max_total_ms: i64,
) -> Vec<(usize, i64, i64)> {
    /// A camera is shown 1 s at least.
    const SHORTEST_MS: i64 = 1_000;
    let mut out = Vec::new();
    let mut total = 0;
    for (i, (start, end)) in steps.iter().enumerate() {
        let from = if i == 0 { start - before_ms } else { *start };
        let to = match steps.get(i + 1) {
            Some((next, _)) => *next,
            None => end.unwrap_or(*start) + after_ms,
        };
        let length = (to - from)
            .clamp(SHORTEST_MS, max_part_ms.max(SHORTEST_MS))
            .min(max_total_ms - total);
        if length < SHORTEST_MS {
            break;
        }
        total += length;
        out.push((i, from, from + length));
    }
    out
}

/// One camera of a journey video: its recordings (`files`, played one after
/// the other), the part kept (`offset_ms`, `length_ms` from their start), the
/// privacy masks (FFmpeg filters, may be empty) and its banner.
pub struct VideoPart {
    /// Recordings of the camera, in order.
    pub files: Vec<std::path::PathBuf>,
    /// Start of the part, from the start of the first file.
    pub offset_ms: i64,
    /// Length of the part.
    pub length_ms: i64,
    /// Privacy masks as FFmpeg filters (`rustnvr_motion::mask_filters`).
    pub masks: String,
    /// « camera · time », written at the top left.
    pub banner: String,
}

/// How a journey video is encoded: every camera brought to `size` at `fps`,
/// H.264 at quality `crf`.
#[derive(Clone, Copy)]
pub struct VideoFormat {
    /// Width and height.
    pub size: (u32, u32),
    /// Pictures per second.
    pub fps: u32,
    /// x264 quality (lower: better and larger).
    pub crf: u8,
}

/// The FFmpeg filter graph of one camera of a journey video (its concat list
/// as input 0): cut to `(offset, length)` with `trim` (a concat input cannot
/// seek), masked (`masks`, may be empty), brought to `size` at `fps`, with
/// the banner of text file `t<index>.txt` (current folder) when `banners`, as
/// `[out]`. With `sound` (one camera of the journey at least has sound), its
/// sound as `[aout]` (48 kHz mono) cut the same way when `audio`, else
/// silence as long as its picture, so that every part has the same streams.
pub fn part_graph(
    index: usize,
    (masks, offset_ms, length_ms): (&str, i64, i64),
    (audio, sound): (bool, bool),
    format: VideoFormat,
    banners: bool,
) -> String {
    let seconds = |ms: i64| format!("{}.{:03}", ms / 1000, ms % 1000);
    let (w, h) = format.size;
    let mut f = vec![format!(
        "trim=start={}:duration={},setpts=PTS-STARTPTS",
        seconds(offset_ms),
        seconds(length_ms)
    )];
    if !masks.is_empty() {
        f.push(masks.to_owned());
    }
    f.push(format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease,\
         pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps={},format=yuv420p",
        format.fps
    ));
    if banners {
        f.push(format!(
            "drawtext=textfile=t{index}.txt:fontcolor=white:fontsize={}:\
             box=1:boxcolor=black@0.55:boxborderw=8:x=16:y=16",
            h / 21
        ));
    }
    let mut graph = format!("[0:v:0]{}[out]", f.join(","));
    if sound {
        let length = seconds(length_ms);
        if audio {
            graph.push_str(&format!(
                ";[0:a:0]atrim=start={}:duration={length},asetpts=PTS-STARTPTS,\
                 aresample=48000,aformat=sample_fmts=fltp:channel_layouts=mono,\
                 apad=whole_dur={length}[aout]",
                seconds(offset_ms)
            ));
        } else {
            graph.push_str(&format!(
                ";anullsrc=r=48000:cl=mono,atrim=duration={length},\
                 aformat=sample_fmts=fltp:channel_layouts=mono[aout]"
            ));
        }
    }
    graph
}

/// Makes the video of a journey in `out`: its cameras one after the other.
/// Each camera is converted alone (one FFmpeg at a time, in `work`), then
/// the parts are joined without converting again. One FFmpeg reading every
/// camera at once kept the pictures of the next cameras waiting in memory:
/// 1.3 to 1.7 GB, killed for lack of memory in a 2 GB LXC (2026-12-02); one
/// camera at a time stays at the memory of one (≈ 220 MB with a 2560×1920
/// camera). Err: FFmpeg's error output, or why it did not run.
pub async fn make_video(
    ffmpeg: &str,
    work: &std::path::Path,
    parts: &[VideoPart],
    out: &std::path::Path,
    format: VideoFormat,
    banners: bool,
    timeout: std::time::Duration,
) -> Result<(), String> {
    use std::process::Stdio;
    let deadline = tokio::time::Instant::now() + timeout;
    let run = |mut cmd: tokio::process::Command| async move {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let output = tokio::time::timeout_at(deadline, cmd.output())
            .await
            .map_err(|_| "conversion trop longue, abandonnée".to_owned())?
            .map_err(|e| format!("FFmpeg n'a pas pu être lancé : {e}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    };
    // The concat demuxer takes its streams from the first file of a list.
    let firsts: Vec<Option<std::path::PathBuf>> =
        parts.iter().map(|p| p.files.first().cloned()).collect();
    let audio = tokio::task::spawn_blocking(move || {
        firsts
            .iter()
            .map(|f| f.as_deref().is_some_and(rustnvr_recorder::scan::has_audio))
            .collect::<Vec<bool>>()
    })
    .await
    .map_err(|e| e.to_string())?;
    let sound = audio.contains(&true);
    let mut joined = String::from("ffconcat version 1.0\n");
    for (i, (part, audio)) in parts.iter().zip(&audio).enumerate() {
        let list: String = std::iter::once("ffconcat version 1.0\n".to_owned())
            .chain(
                part.files
                    .iter()
                    .map(|f| format!("file {}\n", concat_quote(f))),
            )
            .collect();
        let list_path = work.join(format!("l{i}.txt"));
        tokio::fs::write(&list_path, list)
            .await
            .map_err(|e| e.to_string())?;
        tokio::fs::write(work.join(format!("t{i}.txt")), &part.banner)
            .await
            .map_err(|e| e.to_string())?;
        let graph = part_graph(
            i,
            (&part.masks, part.offset_ms, part.length_ms),
            (*audio, sound),
            format,
            banners,
        );
        let mut cmd = tokio::process::Command::from(rustnvr_core::child::command(ffmpeg));
        // In the work folder: the banner is read from `t<i>.txt` there.
        cmd.current_dir(work)
            .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
            .args(["-f", "concat", "-safe", "0", "-i"])
            .arg(&list_path)
            .args(["-filter_complex", &graph, "-map", "[out]"]);
        if sound {
            cmd.args(["-map", "[aout]", "-c:a", "aac", "-b:a", "64k"]);
        } else {
            cmd.arg("-an");
        }
        cmd.args(["-c:v", "libx264", "-preset", "veryfast"])
            .args(["-crf", &format.crf.to_string(), "-f", "mp4"])
            .arg(work.join(format!("p{i}.mp4")));
        run(cmd).await?;
        joined.push_str(&format!("file p{i}.mp4\n"));
    }
    let joined_path = work.join("parts.txt");
    tokio::fs::write(&joined_path, joined)
        .await
        .map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::from(rustnvr_core::child::command(ffmpeg));
    cmd.current_dir(work)
        .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
        .args(["-f", "concat", "-safe", "0", "-i"])
        .arg(&joined_path)
        .args(["-c", "copy", "-movflags", "+faststart", "-f", "mp4"])
        .arg(out);
    run(cmd).await
}

/// `'…'` quoting for an FFmpeg concat list.
fn concat_quote(path: &std::path::Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

/// Local `HH:MM:SS` of a moment, for the banners of a journey video.
pub fn clock(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// `GET /journeys/settings`: the arrows between cameras, without those of
/// a camera deleted since (they would make every save of the page refused).
/// An account limited to some cameras sees only the arrows between them.
pub(crate) async fn settings(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
) -> Json<JourneySettings> {
    let cameras = state.cameras();
    let ids: Vec<&str> = cameras
        .iter()
        .map(|c| c.id.as_str())
        .filter(|id| crate::auth::sees(principal.as_ref(), id))
        .collect();
    Json(state.journeys().without_missing(&ids))
}

/// `PUT /journeys/settings` (administrators): replaces the arrows.
pub(crate) async fn set_settings(
    State(state): State<Arc<ApiState>>,
    Json(input): Json<JourneySettings>,
) -> Result<Json<JourneySettings>, ApiError> {
    let cameras = state.cameras();
    let ids: Vec<&str> = cameras.iter().map(|c| c.id.as_str()).collect();
    input.validate(&ids).map_err(ApiError::bad_request)?;
    let json = serde_json::to_string(&input).map_err(internal)?;
    database(&state)?
        .set_journey_settings(&json)
        .await
        .map_err(internal)?;
    state.set_journeys(input);
    Ok(Json(state.journeys()))
}

/// A journey (`GET /journeys/{id}`).
#[derive(Clone, Debug, Serialize)]
pub struct JourneyDto {
    /// Identifier: that of the event that started it (usually its first;
    /// an event the AI recognized later may come before it).
    pub id: String,
    /// Kind of object followed (`person`, `car`…); `null` when unknown.
    pub label: Option<String>,
    /// `arrival` or `departure` when every step agrees with the arrows of
    /// now; `null` otherwise.
    pub direction: Option<JourneyDirection>,
    /// Start of its first event.
    pub start_ms: i64,
    /// End of its last event; `null` while one is ongoing.
    pub end_ms: Option<i64>,
    /// Its events in order, one per camera.
    pub events: Vec<EventDto>,
}

/// The kind of object seen on every camera of the journey, or else on its
/// first one.
fn label(events: &[DetectionEvent]) -> Option<String> {
    let first = events.first()?;
    // A parked vehicle does not travel.
    fn counted(e: &DetectionEvent) -> impl Iterator<Item = &rustnvr_core::DetectedObject> {
        e.objects.iter().filter(|o| o.counts())
    }
    counted(first)
        .map(|o| &o.label)
        .find(|l| events.iter().all(|e| counted(e).any(|o| &o.label == *l)))
        .or_else(|| counted(first).next().map(|o| &o.label))
        .cloned()
}

/// The journey made of `events` (in order), as the API shows it.
pub(crate) fn journey_dto(
    id: i64,
    events: &[DetectionEvent],
    settings: &JourneySettings,
) -> Option<JourneyDto> {
    let first = events.first()?;
    let steps: Option<Vec<bool>> = events
        .windows(2)
        .map(|w| {
            settings
                .step(w[0].camera.as_str(), w[1].camera.as_str())
                .map(|s| s.forward)
        })
        .collect();
    let end_ms = if events.iter().all(|e| e.end_ms.is_some()) {
        events.iter().filter_map(|e| e.end_ms).max()
    } else {
        None
    };
    Some(JourneyDto {
        id: id.to_string(),
        label: label(events),
        direction: steps.and_then(|s| direction(&s)),
        start_ms: first.start_ms,
        end_ms,
        events: events.iter().map(EventDto::from).collect(),
    })
}

/// `GET /journeys/{id}`: a journey and its events (those of the cameras
/// the account sees).
pub(crate) async fn journey(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Path(id): Path<String>,
) -> Result<Json<JourneyDto>, ApiError> {
    let journey: i64 = id
        .parse()
        .map_err(|_| ApiError::bad_request("invalid journey identifier"))?;
    let events: Vec<DetectionEvent> = database(&state)?
        .journey_events(journey)
        .await
        .map_err(internal)?
        .into_iter()
        .filter(|e| crate::auth::sees(principal.as_ref(), e.camera.as_str()))
        .collect();
    journey_dto(journey, &events, &state.journeys())
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("no journey {id}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::journey::JourneyLink;
    use rustnvr_core::{CameraId, DetectedObject, EventKind};

    fn event(
        id: i64,
        camera: &str,
        start: i64,
        end: Option<i64>,
        labels: &[&str],
    ) -> DetectionEvent {
        DetectionEvent {
            id,
            camera: CameraId::new(camera).expect("id"),
            kind: EventKind::Motion,
            start_ms: start,
            end_ms: end,
            score: 0.1,
            zones: Vec::new(),
            has_thumbnail: false,
            objects: labels
                .iter()
                .map(|l| DetectedObject {
                    label: (*l).into(),
                    score: 0.9,
                    bbox: None,
                    zone: None,
                    plate: None,
                    plate_owner: None,
                    by_camera: false,
                    parked: false,
                })
                .collect(),
            journey: Some(1),
            description: None,
            person: None,
            person_score: None,
        }
    }

    #[test]
    fn describes_a_journey() {
        let settings = JourneySettings {
            links: vec![
                JourneyLink {
                    from: "sonnette".into(),
                    to: "entree".into(),
                    max_delay_s: 30,
                    both_ways: true,
                },
                JourneyLink {
                    from: "entree".into(),
                    to: "salon".into(),
                    max_delay_s: 30,
                    both_ways: true,
                },
            ],
        };
        let arrival = [
            event(1, "sonnette", 1_000, Some(5_000), &["car", "person"]),
            event(2, "entree", 9_000, Some(12_000), &["person"]),
            event(3, "salon", 14_000, Some(20_000), &["person"]),
        ];
        let j = journey_dto(1, &arrival, &settings).expect("journey");
        assert_eq!(j.label.as_deref(), Some("person"));
        assert_eq!(j.direction, Some(JourneyDirection::Arrival));
        assert_eq!((j.start_ms, j.end_ms), (1_000, Some(20_000)));
        assert_eq!(j.events.len(), 3);

        let leaving = [
            event(4, "salon", 1_000, Some(2_000), &["person"]),
            event(5, "entree", 3_000, None, &["person"]),
        ];
        let j = journey_dto(4, &leaving, &settings).expect("journey");
        assert_eq!(j.direction, Some(JourneyDirection::Departure));
        assert_eq!(j.end_ms, None, "still ongoing");

        // An arrow removed since: no direction.
        let j = journey_dto(1, &arrival, &JourneySettings::default()).expect("journey");
        assert_eq!(j.direction, None);
        assert!(journey_dto(9, &[], &settings).is_none());
    }

    #[test]
    fn cuts_and_joins_the_cameras_of_a_video() {
        let steps = [
            (10_000, Some(14_000)),
            (18_000, Some(30_000)),
            (26_000, Some(31_000)),
        ];
        // 2 s before; the next camera as soon as it sees it; 2 s after.
        assert_eq!(
            video_periods(&steps, 2_000, 2_000, 20_000, 60_000),
            [(0, 8_000, 18_000), (1, 18_000, 26_000), (2, 26_000, 33_000)]
        );
        // At most per camera, and in all.
        let long: Vec<(i64, Option<i64>)> = (0..5)
            .map(|i| (i * 100_000, Some(i * 100_000 + 90_000)))
            .collect();
        let periods = video_periods(&long, 2_000, 2_000, 20_000, 60_000);
        assert_eq!(periods.len(), 3);
        assert!(periods.iter().all(|(_, from, to)| to - from == 20_000));
        let format = VideoFormat {
            size: (1280, 720),
            fps: 25,
            crf: 23,
        };
        let g = part_graph(
            1,
            ("drawbox=x=0", 1_500, 8_000),
            (false, false),
            format,
            true,
        );
        assert!(
            g.starts_with(
                "[0:v:0]trim=start=1.500:duration=8.000,setpts=PTS-STARTPTS,drawbox=x=0,scale=1280:720"
            ),
            "{g}"
        );
        assert!(g.contains("fps=25") && g.contains("textfile=t1.txt"), "{g}");
        assert!(g.ends_with("[out]") && !g.contains("aout"), "{g}");
        assert!(!part_graph(0, ("", 0, 1_000), (false, false), format, false).contains("drawtext"));
        // Sound on one camera of the journey: its own, cut the same way…
        let g = part_graph(0, ("", 1_500, 8_000), (true, true), format, false);
        assert!(
            g.contains("[0:a:0]atrim=start=1.500:duration=8.000,asetpts=PTS-STARTPTS"),
            "{g}"
        );
        assert!(g.ends_with("apad=whole_dur=8.000[aout]"), "{g}");
        // … and silence as long as its picture for a camera without.
        let g = part_graph(1, ("", 0, 2_000), (false, true), format, false);
        assert!(
            g.contains("anullsrc=r=48000:cl=mono,atrim=duration=2.000"),
            "{g}"
        );
        assert!(!g.contains("[0:a:0]"), "{g}");
    }
}
