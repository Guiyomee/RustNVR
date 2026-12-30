//! Time-lapse rules of the cameras ([`rustnvr_core::timelapse`]): besides
//! the daily time-lapse, videos made in a style of their own and gathered
//! by day, week, month, quarter, half-year or year.
//!
//! Each night, once the hours a rule keeps are over, the pictures of that
//! day are taken from the recordings in one FFmpeg run — key frames only,
//! one every `every_s` seconds at most, masks burned in, at the rule's
//! height — into `<root>/.timelapse/<camera>/rules/<rule>/pictures/<day>/`
//! (a `done` file marks a day taken, even without pictures, with how long
//! its hours had recordings). When a period ends, its pictures make the
//! video `<period>.mp4` next to them, with `<period>.cover` (the share of
//! the hours that had recordings, in percent: a camera recording only on
//! motion leaves gaps), the pictures are deleted, and the video is
//! announced on the event bus (MQTT
//! `<prefix>/<camera>/timelapse`, JSON webhooks `timelapse`). Videos are
//! deleted `keep_days` after their period. One time-lapse at a time with the
//! daily ones, at a low priority.

use super::Shared;
use super::timelapse::{self as daily, STOPPED, TOO_LONG, attempts_after};
use rustnvr_api::timelapse::{COVER, DIR, Job, period_days, period_name, rule_dir, rule_job};
use rustnvr_core::timelapse::{ON_DEMAND_ID, TimelapsePeriod, TimelapseRule, TimelapseStyle};
use rustnvr_core::{CameraId, NvrEvent, TimelapseReady};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// Folder of the pictures of a rule, and the mark of a day taken.
const PICTURES: &str = "pictures";
const DONE: &str = "done";
/// Mark of a day whose pictures took too long: only taken again when asked
/// from the interface.
const GIVEN_UP: &str = "given-up";
/// A day is taken this long after the end of its hours (its last segment
/// closed).
const MARGIN_MS: i64 = 15 * 60_000;
/// Days looked back for pictures to take and periods ended.
const LOOK_BACK_DAYS: i64 = 3;
/// First look after startup, then every…
const FIRST_LOOK: Duration = Duration::from_secs(12 * 60);
const LOOK_EVERY: Duration = Duration::from_secs(30 * 60);
/// An event of `Action` is taken with this much before and after it.
const ACTION_PAD_MS: i64 = 1_000;
/// A day or a video that failed is tried this many times a night at most.
const ATTEMPTS: u32 = 2;
/// An FFmpeg run taking longer is abandoned.
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(3 * 3600);
/// Pictures of a day are deleted after this many days in any case.
const PICTURES_KEPT_DAYS: i64 = 400;
/// Videos of a rule no longer set are deleted after this many days.
const ORPHAN_KEEP_DAYS: i64 = 30;

/// The local time `minutes` after the start of `day` (past 1440: the next
/// day), ms since the Unix epoch.
fn at(day: jiff::civil::Date, minutes: u32) -> Option<i64> {
    let civil = day
        .to_datetime(jiff::civil::Time::midnight())
        .checked_add(jiff::Span::new().minutes(i64::from(minutes)))
        .ok()?;
    Some(
        civil
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}

/// The hours `rule` keeps on `day`, ms.
fn window(rule: &TimelapseRule, day: jiff::civil::Date) -> Option<(i64, i64)> {
    let (from, to) = rule.window_min();
    Some((at(day, from)?, at(day, to)?))
}

/// Ranges in order, the overlapping ones joined, the empty ones left out.
fn merge(mut ranges: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    ranges.retain(|(a, b)| b > a);
    ranges.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The moments of the recordings `rule` takes in `window`: the window, or
/// the events (`(start, end)`) inside it for `Action`.
fn ranges(
    rule: &TimelapseRule,
    window: (i64, i64),
    events: &[(i64, Option<i64>)],
) -> Vec<(i64, i64)> {
    match rule.style {
        TimelapseStyle::Action => merge(
            events
                .iter()
                .map(|(s, e)| {
                    (
                        (s - ACTION_PAD_MS).max(window.0),
                        (e.unwrap_or(*s) + ACTION_PAD_MS).min(window.1),
                    )
                })
                .collect(),
        ),
        _ => vec![window],
    }
}

/// A file of an FFmpeg concat list, with where to start and stop in it
/// (seconds from its start; `None`: from its start, to its end).
#[derive(Debug, PartialEq)]
struct Entry {
    file: PathBuf,
    inpoint: Option<f64>,
    outpoint: Option<f64>,
}

/// The parts of the `segments` (`(file, start, end)`, in order) covering
/// `ranges`.
fn entries(ranges: &[(i64, i64)], segments: &[(PathBuf, i64, i64)]) -> Vec<Entry> {
    let mut out = Vec::new();
    for &(from, to) in ranges {
        for (file, start, end) in segments {
            if *end <= from || *start >= to {
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let secs = |ms: i64| ms as f64 / 1000.0;
            out.push(Entry {
                file: file.clone(),
                inpoint: (from > *start).then(|| secs(from - start)),
                outpoint: (to < *end).then(|| secs(to - start)),
            });
        }
    }
    out
}

/// How long `ranges` last, in milliseconds.
fn length_ms(ranges: &[(i64, i64)]) -> i64 {
    ranges.iter().map(|(a, b)| (b - a).max(0)).sum()
}

/// What the `done` file of a day says: how long its hours had recordings,
/// and how long they last (ms). `None` for a day taken before it said so.
fn day_cover(dir: &Path) -> Option<(i64, i64)> {
    let text = std::fs::read_to_string(dir.join(DONE)).ok()?;
    let mut n = text.split_whitespace().map(str::parse::<i64>);
    Some((n.next()?.ok()?, n.next()?.ok()?))
}

/// Share of the hours that had recordings over `days` (`(covered, length)`
/// ms), in percent; `None` when nothing is known.
fn cover_percent(days: &[(i64, i64)]) -> Option<u8> {
    let length: i64 = days.iter().map(|d| d.1).sum();
    if length <= 0 {
        return None;
    }
    let covered: i64 = days.iter().map(|d| d.0.clamp(0, d.1)).sum();
    u8::try_from((covered * 100 / length).clamp(0, 100)).ok()
}

/// How long the `segments` cover `ranges`, in milliseconds.
fn covered_ms(ranges: &[(i64, i64)], segments: &[(PathBuf, i64, i64)]) -> i64 {
    ranges
        .iter()
        .flat_map(|&(from, to)| {
            segments
                .iter()
                .map(move |(_, start, end)| (to.min(*end) - from.max(*start)).max(0))
        })
        .sum()
}

fn concat_list(entries: &[Entry]) -> String {
    let mut list = String::from("ffconcat version 1.0\n");
    for e in entries {
        list.push_str(&format!("file {}\n", super::clips::quote(&e.file)));
        if let Some(i) = e.inpoint {
            list.push_str(&format!("inpoint {i:.3}\n"));
        }
        if let Some(o) = e.outpoint {
            list.push_str(&format!("outpoint {o:.3}\n"));
        }
    }
    list
}

/// Filters taking the pictures of a day: a key frame every `every_s`
/// seconds at most (none repeated), the masks, the height.
fn picture_filters(rule: &TimelapseRule, masks: &str) -> String {
    let mut f = Vec::new();
    if rule.style != TimelapseStyle::SameTime {
        f.push(format!(
            "select='isnan(prev_selected_t)+gte(t-prev_selected_t,{})'",
            rule.every_s
        ));
    }
    if !masks.is_empty() {
        f.push(masks.to_owned());
    }
    f.push(match rule.height {
        0 => "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_owned(),
        h => format!("scale=-2:'min({h},ih)'"),
    });
    f.join(",")
}

/// Filters of a video of pictures: `fps` a second (see the daily
/// time-lapse for why the pictures are numbered first).
fn video_filters(fps: u32) -> String {
    format!("scale=trunc(iw/2)*2:trunc(ih/2)*2,settb=1/{fps},setpts=N,fps={fps}")
}

/// FFmpeg below the recording, `nice` when the system has it.
fn low_priority(ffmpeg: &str) -> tokio::process::Command {
    if Path::new("/usr/bin/nice").exists() {
        let mut c = tokio::process::Command::from(rustnvr_core::child::command("/usr/bin/nice"));
        c.args(["-n", "19"]).arg(ffmpeg);
        c
    } else {
        tokio::process::Command::from(rustnvr_core::child::command(ffmpeg))
    }
}

/// Runs an FFmpeg command to its end; its last error line when it fails.
/// With `-progress pipe:1` in `cmd` and `total_s` > 0, `progress` gets the
/// share done (0 to 1) as FFmpeg goes.
async fn run_ffmpeg(
    mut cmd: tokio::process::Command,
    total_s: f64,
    progress: &mut (dyn FnMut(f64) + Send),
) -> Result<(), String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("FFmpeg n'a pas pu être lancé : {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let errors = tokio::spawn(async move {
        let mut text = Vec::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_end(&mut text).await;
        }
        text
    });
    let work = async {
        if let Some(out) = stdout {
            let mut lines = tokio::io::BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                // `out_time_ms` is in microseconds too (older FFmpeg).
                let us = line
                    .strip_prefix("out_time_us=")
                    .or_else(|| line.strip_prefix("out_time_ms="))
                    .and_then(|v| v.trim().parse::<f64>().ok());
                if let Some(us) = us
                    && total_s > 0.0
                {
                    progress((us / 1e6 / total_s).clamp(0.0, 1.0));
                }
            }
        }
        child.wait().await
    };
    let status = tokio::time::timeout(FFMPEG_TIMEOUT, work)
        .await
        .map_err(|_| TOO_LONG.to_owned())?
        .map_err(|e| format!("FFmpeg interrompu : {e}"))?;
    let stderr = errors.await.unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&stderr)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("échec de FFmpeg")
        .chars()
        .take(160)
        .collect())
}

/// Takes the pictures of `entries` into `dir` (`NNNNNN.jpg`).
async fn take_pictures(
    ffmpeg: &str,
    list: &Path,
    dir: &Path,
    filters: &str,
    one: bool,
    total_s: f64,
    progress: &mut (dyn FnMut(f64) + Send),
) -> Result<(), String> {
    let mut cmd = low_priority(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
        .args(["-progress", "pipe:1", "-nostats"])
        .args(["-f", "concat", "-safe", "0", "-skip_frame", "nokey", "-i"])
        .arg(list)
        .args(["-map", "0:v:0", "-an", "-vf", filters])
        .args(["-fps_mode", "passthrough", "-threads", "2"]);
    if one {
        cmd.args(["-frames:v", "1"]);
    }
    cmd.args(["-c:v", "mjpeg", "-q:v", "4", "-f", "image2"])
        .args(["-start_number", "1"])
        .arg(dir.join("%06d.jpg"));
    run_ffmpeg(cmd, total_s, progress).await
}

/// Makes the video `out` from the pictures listed in `list`.
async fn make_video(ffmpeg: &str, list: &Path, out: &Path, fps: u32) -> Result<(), String> {
    let mut cmd = low_priority(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
        .args(["-f", "concat", "-safe", "0", "-i"])
        .arg(list)
        .args(["-an", "-vf", &video_filters(fps)])
        .args(["-r", &fps.to_string(), "-threads", "2"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "26"])
        .args([
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ])
        .arg(out);
    run_ffmpeg(cmd, 0.0, &mut |_| {}).await
}

/// The pictures of a day folder, in order.
fn pictures_of(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Folder of `rule` of `camera`: where pictures of it are waiting for
/// their video, else on the destination of the last recording of
/// `from_ms`..`to_ms` (with the recordings, not on a small system disk),
/// else where it already is, else on the first destination.
async fn home(
    shared: &Shared,
    roots: &[(String, PathBuf)],
    camera: &str,
    rule: &str,
    (from_ms, to_ms): (i64, i64),
) -> Option<PathBuf> {
    let sub = rule_dir(camera, rule);
    let dirs: Vec<(&str, PathBuf)> = roots
        .iter()
        .map(|(id, r)| (id.as_str(), r.join(DIR).join(&sub)))
        .collect();
    let waiting =
        |d: &Path| std::fs::read_dir(d.join(PICTURES)).is_ok_and(|mut r| r.next().is_some());
    if let Some((_, d)) = dirs.iter().find(|(_, d)| waiting(d)) {
        return Some(d.clone());
    }
    if let Some(db) = shared.database.as_ref()
        && let Ok(segments) = db.segments(camera, from_ms, to_ms).await
        && let Some(last) = segments.iter().max_by_key(|s| s.start_ms)
        && let Some((_, d)) = dirs.iter().find(|(id, _)| *id == last.destination)
    {
        return Some(d.clone());
    }
    dirs.iter()
        .find(|(_, d)| d.is_dir())
        .or_else(|| dirs.first())
        .map(|(_, d)| d.clone())
}

/// Whether a video `name` of `rule` exists on some destination.
fn video_exists(roots: &[(String, PathBuf)], camera: &str, rule: &str, name: &str) -> bool {
    let sub = rule_dir(camera, rule);
    roots
        .iter()
        .any(|(_, r)| r.join(DIR).join(&sub).join(format!("{name}.mp4")).is_file())
}

/// Whether the video of the period holding `day` is made: the period is
/// over and its video there. Its pictures are then deleted (see [`purge`])
/// and must not be taken again.
fn period_made(
    roots: &[(String, PathBuf)],
    camera: &str,
    rule: &TimelapseRule,
    day: jiff::civil::Date,
    today: jiff::civil::Date,
) -> bool {
    let name = period_name(rule.period, day);
    period_days(rule.period, &name).is_some_and(|(_, last)| last < today)
        && video_exists(roots, camera, &rule.id, &name)
}

/// Whether the period holding `day` ended longer ago than the rule keeps
/// its videos: a video made for it would be deleted at once by [`purge`],
/// then made again at the next look (a rule kept 1 or 2 days, for the days
/// looked back at).
fn period_expired(rule: &TimelapseRule, day: jiff::civil::Date, today: jiff::civil::Date) -> bool {
    let name = period_name(rule.period, day);
    let limit = today
        .checked_sub(jiff::Span::new().days(i64::from(rule.keep_days)))
        .ok();
    period_days(rule.period, &name).is_some_and(|(_, last)| limit.is_some_and(|limit| last < limit))
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Whether the hours of `rule` on `day` are over (and their last segment
/// closed).
fn day_over(rule: &TimelapseRule, day: jiff::civil::Date) -> bool {
    window(rule, day).is_some_and(|(_, end)| end + MARGIN_MS <= now_ms())
}

/// Whether the pictures of the day folder `dir` took too long before.
fn given_up(dir: &Path) -> bool {
    dir.join(GIVEN_UP).is_file()
}

/// Takes the pictures of `rule` on `day` into `home` if not done yet; how
/// many there are. A day given up on is only taken again with `asked`.
async fn take_day(
    shared: &Shared,
    camera: &CameraId,
    rule: &TimelapseRule,
    day: jiff::civil::Date,
    home: &Path,
    asked: bool,
    progress: &mut (dyn FnMut(f64) + Send),
) -> Result<usize, String> {
    let dir = home.join(PICTURES).join(day.to_string());
    if dir.join(DONE).is_file() {
        return Ok(pictures_of(&dir).len());
    }
    if !asked && given_up(&dir) {
        return Err(TOO_LONG.to_owned());
    }
    let db = shared
        .database
        .as_ref()
        .ok_or("base de données indisponible")?;
    let win = window(rule, day).ok_or("jour invalide")?;
    let events: Vec<(i64, Option<i64>)> = if rule.style == TimelapseStyle::Action {
        db.events(&rustnvr_storage::EventFilter {
            camera: Some(camera.clone()),
            from_ms: win.0,
            to_ms: win.1,
            limit: rustnvr_storage::MAX_EVENTS_PER_QUERY,
            ..Default::default()
        })
        .await
        .map_err(|e| e.to_string())?
        .iter()
        .map(|e| (e.start_ms, e.end_ms))
        .collect()
    } else {
        Vec::new()
    };
    let ranges = ranges(rule, win, &events);
    // Started again from nothing: what a stopped run left.
    let _ = tokio::fs::remove_dir_all(&dir).await;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| e.to_string())?;
    let mut list = Vec::new();
    let mut covered = 0;
    if let (Some(first), Some(last)) = (ranges.first(), ranges.last()) {
        let roots = daily::roots(shared);
        let segments: Vec<(PathBuf, i64, i64)> = super::clips::chain(
            db.segments(camera.as_str(), first.0, last.1)
                .await
                .map_err(|e| e.to_string())?,
        )
        .iter()
        .filter_map(|s| {
            let root = &roots.iter().find(|(d, _)| *d == s.destination)?.1;
            Some((
                root.join(&s.camera).join(&s.day).join(&s.file),
                s.start_ms,
                s.end_ms,
            ))
        })
        .collect();
        list = entries(&ranges, &segments);
        covered = covered_ms(&ranges, &segments);
    }
    if !list.is_empty() {
        let masks = super::detection::camera_settings(shared, camera)
            .await
            .mask_rects();
        #[allow(clippy::cast_precision_loss)]
        let covered_s = covered as f64 / 1000.0;
        let list_path = dir.join("list.txt");
        tokio::fs::write(&list_path, concat_list(&list))
            .await
            .map_err(|e| e.to_string())?;
        let result = take_pictures(
            &shared.ffmpeg,
            &list_path,
            &dir,
            &picture_filters(rule, &rustnvr_motion::mask_filters(&masks)),
            rule.style == TimelapseStyle::SameTime,
            covered_s,
            progress,
        )
        .await;
        let _ = tokio::fs::remove_file(&list_path).await;
        if result.as_ref().is_err_and(|e| e == TOO_LONG) {
            let _ = tokio::fs::write(dir.join(GIVEN_UP), b"").await;
        }
        result?;
    }
    tokio::fs::write(
        dir.join(DONE),
        format!("{covered} {}\n", length_ms(&ranges)),
    )
    .await
    .map_err(|e| e.to_string())?;
    let n = pictures_of(&dir).len();
    debug!(camera = %camera, rule = %rule.id, day = %day, pictures = n, "time-lapse pictures taken");
    Ok(n)
}

/// The rule `rule` of `camera`, from its settings.
async fn rule_of(shared: &Shared, camera: &CameraId, rule: &str) -> Option<TimelapseRule> {
    super::detection::camera_settings(shared, camera)
        .await
        .timelapses
        .into_iter()
        .find(|r| r.id == rule)
}

/// Makes the video `name` of `rule` of `camera` (replacing it), from the
/// days of its period up to yesterday, and announces it. Where it is goes
/// to the API while it is made, and why it failed if it does. `asked`: from
/// the interface, the days given up on are taken again.
pub(super) async fn make(
    shared: &Shared,
    camera: &CameraId,
    rule: &TimelapseRule,
    name: &str,
    asked: bool,
) -> Result<PathBuf, String> {
    let key = rule_job(&rule.id, name);
    daily::report(shared, camera, &key, Some(Job::Waiting));
    let token = CancellationToken::new();
    let id = daily::NEXT_JOB.fetch_add(1, Ordering::Relaxed);
    daily::running().insert((camera.to_string(), key.clone()), (id, token.clone()));
    let result = tokio::select! {
        r = make_it(shared, camera, rule, name, &key, asked) => r,
        () = token.cancelled() => Err(STOPPED.to_owned()),
    };
    {
        let mut running = daily::running();
        let k = (camera.to_string(), key.clone());
        if running.get(&k).is_some_and(|(i, _)| *i == id) {
            running.remove(&k);
        }
    }
    match &result {
        Ok(path) => {
            daily::report(shared, camera, &key, None);
            announce(
                shared,
                camera,
                (&rule.id, &rule.name),
                name,
                path,
                &format!(
                    "/api/v1/cameras/{camera}/timelapse-rules/{}/{name}",
                    rule.id
                ),
            )
            .await;
        }
        Err(e) if e == STOPPED => {
            daily::report(shared, camera, &key, None);
            for (_, root) in daily::roots(shared) {
                let dir = root.join(DIR).join(rule_dir(camera.as_str(), &rule.id));
                let _ = tokio::fs::remove_file(dir.join(format!("{name}.mp4.part"))).await;
                let _ = tokio::fs::remove_file(dir.join(format!("{name}.txt"))).await;
            }
            info!(camera = %camera, rule = %rule.id, video = %name, "time-lapse stopped");
        }
        Err(e) => daily::report(shared, camera, &key, Some(Job::Failed(e.clone()))),
    }
    result
}

async fn make_it(
    shared: &Shared,
    camera: &CameraId,
    rule: &TimelapseRule,
    name: &str,
    key: &str,
    asked: bool,
) -> Result<PathBuf, String> {
    if !shared.ffmpeg_ok {
        return Err("FFmpeg indisponible".to_owned());
    }
    let (first, last) = period_days(rule.period, name).ok_or("période invalide")?;
    let yesterday = jiff::ZonedDateTime::now()
        .date()
        .yesterday()
        .map_err(|e| e.to_string())?;
    let last = last.min(yesterday);
    if first > last {
        return Err("cette période n'a pas encore commencé".to_owned());
    }
    let roots = daily::roots(shared);
    let span = window(rule, last).ok_or("jour invalide")?;
    let home = home(shared, &roots, camera.as_str(), &rule.id, span)
        .await
        .ok_or("aucun stockage")?;
    let _permit = daily::ONE_AT_A_TIME
        .acquire()
        .await
        .map_err(|e| e.to_string())?;
    let days: Vec<jiff::civil::Date> = first
        .series(jiff::Span::new().days(1))
        .take_while(|d| *d <= last)
        .collect();
    let mut problem = None;
    #[allow(clippy::cast_precision_loss)]
    let count = days.len() as f64;
    for (i, day) in days.iter().enumerate() {
        // 0 to 90 % for the pictures, the rest for the video.
        #[allow(clippy::cast_precision_loss)]
        let done = i as f64;
        let mut shown = u8::MAX;
        let mut progress = |share: f64| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let percent = ((done + share) / count * 90.0).clamp(0.0, 90.0) as u8;
            if percent != shown {
                shown = percent;
                daily::report(shared, camera, key, Some(Job::Making(percent)));
            }
        };
        progress(0.0);
        if !day_over(rule, *day) {
            continue;
        }
        if let Err(e) = take_day(shared, camera, rule, *day, &home, asked, &mut progress).await {
            warn!(camera = %camera, rule = %rule.id, day = %day, error = %e, "time-lapse pictures not taken");
            problem.get_or_insert(e);
        }
    }
    daily::report(shared, camera, key, Some(Job::Making(90)));
    let pictures: Vec<PathBuf> = days
        .iter()
        .flat_map(|d| pictures_of(&home.join(PICTURES).join(d.to_string())))
        .collect();
    let cover = cover_percent(
        &days
            .iter()
            .filter_map(|d| day_cover(&home.join(PICTURES).join(d.to_string())))
            .collect::<Vec<_>>(),
    );
    if pictures.is_empty() {
        return Err(problem.unwrap_or_else(|| "aucune image sur cette période".to_owned()));
    }
    let list: String = std::iter::once("ffconcat version 1.0\n".to_owned())
        .chain(
            pictures
                .iter()
                .map(|p| format!("file {}\n", super::clips::quote(p))),
        )
        .collect();
    let list_path = home.join(format!("{name}.txt"));
    let part = home.join(format!("{name}.mp4.part"));
    let out = home.join(format!("{name}.mp4"));
    tokio::fs::write(&list_path, list)
        .await
        .map_err(|e| e.to_string())?;
    let result = make_video(&shared.ffmpeg, &list_path, &part, rule.fps).await;
    let _ = tokio::fs::remove_file(&list_path).await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(e);
    }
    tokio::fs::rename(&part, &out)
        .await
        .map_err(|e| e.to_string())?;
    let cover_path = home.join(format!("{name}.{COVER}"));
    match cover {
        Some(c) => {
            let _ = tokio::fs::write(&cover_path, format!("{c}\n")).await;
        }
        None => {
            let _ = tokio::fs::remove_file(&cover_path).await;
        }
    }
    // It replaces the one of the same name left on another destination.
    for (_, root) in &roots {
        let dir = root.join(DIR).join(rule_dir(camera.as_str(), &rule.id));
        let old = dir.join(format!("{name}.mp4"));
        if old != out && tokio::fs::remove_file(&old).await.is_ok() {
            let _ = tokio::fs::remove_file(dir.join(format!("{name}.{COVER}"))).await;
            debug!(path = %old.display(), "time-lapse replaced on another destination");
        }
    }
    info!(camera = %camera, rule = %rule.id, video = %name, pictures = pictures.len(), cover = ?cover, "time-lapse made");
    Ok(out)
}

/// Announces a video ready, with a copy needing no account while the event
/// clips are on: the video `name` of the rule `rule` (`(id, name)`; an empty
/// id for the daily time-lapse), at `path` on disk and `api_path` in the
/// API.
pub(super) async fn announce(
    shared: &Shared,
    camera: &CameraId,
    (rule_id, rule_name): (&str, &str),
    name: &str,
    path: &Path,
    api_path: &str,
) {
    let clips = shared.mqtt.lock().await.config.clips.clone();
    let bytes = tokio::fs::metadata(path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let mut url = None;
    if clips.enabled
        && let Some(key) = super::event_clips::new_key()
    {
        let dir = super::event_clips::dir(&shared.data_dir);
        let copy = dir.join(format!("{key}.mp4"));
        let made = tokio::fs::create_dir_all(&dir).await.is_ok()
            && (tokio::fs::hard_link(path, &copy).await.is_ok()
                || tokio::fs::copy(path, &copy).await.is_ok());
        if made {
            url = Some(clips.url(&format!("/api/v1/clips/{key}.mp4")));
        } else {
            warn!(camera = %camera, rule = %rule_id, "time-lapse not copied for its address without account");
        }
    }
    let _ = shared
        .engine
        .events
        .send(NvrEvent::Timelapse(TimelapseReady {
            camera: camera.clone(),
            rule: rule_id.to_owned(),
            rule_name: rule_name.to_owned(),
            video: name.to_owned(),
            path: clips.url(api_path),
            url,
            bytes,
        }));
}

/// Makes the video `name` of the rule `rule` of `camera` in the background
/// (from the API).
pub(super) async fn make_now(
    shared: Arc<Shared>,
    camera: CameraId,
    rule: String,
    name: String,
) -> Result<(), String> {
    let rule = rule_of(&shared, &camera, &rule)
        .await
        .ok_or("ce time-lapse n'existe pas (ou plus) pour cette caméra")?;
    let (first, _) =
        period_days(rule.period, &name).ok_or("ce nom n'est pas une période de ce time-lapse")?;
    if first >= jiff::ZonedDateTime::now().date() {
        return Err("cette période n'a pas encore commencé".to_owned());
    }
    daily::report(
        &shared,
        &camera,
        &rule_job(&rule.id, &name),
        Some(Job::Waiting),
    );
    tokio::spawn(async move {
        if let Err(e) = make(&shared, &camera, &rule, &name, true).await
            && e != STOPPED
        {
            warn!(camera = %camera, rule = %rule.id, video = %name, error = %e, "time-lapse not made");
        }
    });
    Ok(())
}

/// Makes the video `name` of `camera` once with the settings of `rule` (from
/// the API), in the background. Its pictures are taken again each time and
/// deleted after; one at a time per camera.
pub(super) async fn make_once(
    shared: Arc<Shared>,
    camera: CameraId,
    mut rule: TimelapseRule,
    name: String,
) -> Result<(), String> {
    rule.id = ON_DEMAND_ID.to_owned();
    rule.name = "À la demande".to_owned();
    rule.keep_days = u32::try_from(ORPHAN_KEEP_DAYS).unwrap_or(30);
    let problems = rule.problems();
    if !problems.is_empty() {
        return Err(problems.join(" ; "));
    }
    let (first, _) =
        period_days(rule.period, &name).ok_or("ce nom n'est pas une période de ce time-lapse")?;
    if first >= jiff::ZonedDateTime::now().date() {
        return Err("cette période n'a pas encore commencé".to_owned());
    }
    let prefix = format!("{ON_DEMAND_ID}/");
    if daily::running()
        .keys()
        .any(|(c, k)| c == camera.as_str() && k.starts_with(&prefix))
    {
        return Err("un time-lapse à la demande est déjà en route pour cette caméra".to_owned());
    }
    daily::report(
        &shared,
        &camera,
        &rule_job(&rule.id, &name),
        Some(Job::Waiting),
    );
    tokio::spawn(async move {
        // Pictures of another time, maybe with other settings: taken again.
        let clear = |shared: &Shared| {
            for (_, root) in daily::roots(shared) {
                let dir = root
                    .join(DIR)
                    .join(rule_dir(camera.as_str(), ON_DEMAND_ID))
                    .join(PICTURES);
                let _ = std::fs::remove_dir_all(dir);
            }
        };
        clear(&shared);
        if let Err(e) = make(&shared, &camera, &rule, &name, true).await
            && e != STOPPED
        {
            warn!(camera = %camera, video = %name, error = %e, "time-lapse on demand not made");
        }
        clear(&shared);
    });
    Ok(())
}

/// The last day of the period of `name`, whatever its kind.
fn period_end(name: &str) -> Option<jiff::civil::Date> {
    TimelapsePeriod::ALL
        .into_iter()
        .find_map(|p| period_days(p, name))
        .map(|(_, last)| last)
}

/// Deletes the videos past their time, the pictures of the periods made
/// (or too old), and the pictures of the rules no longer set. Blocking.
fn purge(
    roots: &[(String, PathBuf)],
    rules: &HashMap<(String, String), TimelapseRule>,
    today: jiff::civil::Date,
) {
    let days_ago = |n: i64| today.checked_sub(jiff::Span::new().days(n)).ok();
    for (_, root) in roots {
        let Ok(cameras) = std::fs::read_dir(root.join(DIR)) else {
            continue;
        };
        for cam in cameras.flatten() {
            let camera = cam.file_name().to_string_lossy().into_owned();
            let Ok(dirs) = std::fs::read_dir(cam.path().join(rustnvr_api::timelapse::RULES_DIR))
            else {
                continue;
            };
            for dir in dirs.flatten() {
                let id = dir.file_name().to_string_lossy().into_owned();
                let rule = rules.get(&(camera.clone(), id));
                let keep = rule.map_or(ORPHAN_KEEP_DAYS, |r| i64::from(r.keep_days));
                for f in std::fs::read_dir(dir.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let name = f.file_name().to_string_lossy().into_owned();
                    let period = name
                        .strip_suffix(".mp4")
                        .or_else(|| name.strip_suffix(&format!(".{COVER}")));
                    let Some(end) = period.and_then(period_end) else {
                        continue;
                    };
                    if days_ago(keep).is_some_and(|limit| end < limit) {
                        match std::fs::remove_file(f.path()) {
                            Ok(()) => debug!(path = %f.path().display(), "old time-lapse removed"),
                            Err(e) => {
                                warn!(path = %f.path().display(), error = %e, "old time-lapse not removed")
                            }
                        }
                    }
                }
                // Those on demand clear their own pictures (one may be on
                // its way).
                if dir.file_name() == ON_DEMAND_ID {
                    continue;
                }
                let pictures = dir.path().join(PICTURES);
                for d in std::fs::read_dir(&pictures).into_iter().flatten().flatten() {
                    let Some(day) = d
                        .file_name()
                        .to_str()
                        .and_then(|n| n.parse::<jiff::civil::Date>().ok())
                    else {
                        continue;
                    };
                    let made = rule.is_some_and(|r| {
                        let name = period_name(r.period, day);
                        period_expired(r, day, today)
                            || (period_days(r.period, &name).is_some_and(|(_, last)| last < today)
                                && dir.path().join(format!("{name}.mp4")).is_file())
                    });
                    let old = days_ago(PICTURES_KEPT_DAYS).is_some_and(|limit| day < limit);
                    if (rule.is_none() || made || old) && std::fs::remove_dir_all(d.path()).is_ok()
                    {
                        debug!(path = %d.path().display(), "time-lapse pictures removed");
                    }
                }
            }
        }
    }
}

/// Every half hour: the pictures of the last days, the videos of the
/// periods just ended, then what is past its time removed.
pub(super) async fn run(shared: Arc<Shared>, cancel: CancellationToken) {
    let mut failed: HashMap<(CameraId, String), u32> = HashMap::new();
    let mut wait = FIRST_LOOK;
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
        }
        wait = LOOK_EVERY;
        let work: Vec<(CameraId, Vec<TimelapseRule>)> = {
            let state = shared.state.lock().await;
            state
                .configs
                .iter()
                .filter(|c| c.enabled)
                .filter_map(|c| {
                    let rules = &state.motion.get(&c.id)?.timelapses;
                    (!rules.is_empty()).then(|| (c.id.clone(), rules.clone()))
                })
                .collect()
        };
        let today = jiff::ZonedDateTime::now().date();
        let roots = daily::roots(&shared);
        for (camera, rules) in &work {
            for rule in rules {
                if cancel.is_cancelled() {
                    return;
                }
                let span = today.yesterday().ok().and_then(|d| window(rule, d));
                let Some(span) = span else {
                    continue;
                };
                let Some(home) = home(&shared, &roots, camera.as_str(), &rule.id, span).await
                else {
                    continue;
                };
                for back in (1..=LOOK_BACK_DAYS).rev() {
                    if cancel.is_cancelled() {
                        return;
                    }
                    let Ok(day) = today.checked_sub(jiff::Span::new().days(back)) else {
                        continue;
                    };
                    // Its video made: nothing left to do for that day (its
                    // pictures were deleted after it).
                    if period_made(&roots, camera.as_str(), rule, day, today)
                        || period_expired(rule, day, today)
                    {
                        continue;
                    }
                    // The pictures of that day.
                    let key = (camera.clone(), format!("{}/{day}", rule.id));
                    if day_over(rule, day)
                        && !home
                            .join(PICTURES)
                            .join(day.to_string())
                            .join(DONE)
                            .is_file()
                        && failed.get(&key).copied().unwrap_or(0) < ATTEMPTS
                    {
                        // Stopped at once on shutdown (FFmpeg is killed with
                        // its future), not at the end of a whole day.
                        let take = async {
                            match daily::ONE_AT_A_TIME.acquire().await {
                                Ok(_permit) => {
                                    take_day(&shared, camera, rule, day, &home, false, &mut |_| {})
                                        .await
                                }
                                Err(e) => Err(e.to_string()),
                            }
                        };
                        let taken = tokio::select! {
                            () = cancel.cancelled() => return,
                            t = take => t,
                        };
                        if let Err(e) = taken {
                            warn!(camera = %camera, rule = %rule.id, day = %day, error = %e, "time-lapse pictures not taken");
                            let used = failed.entry(key).or_default();
                            *used = attempts_after(&e, *used, ATTEMPTS);
                        }
                    }
                    // The video of the period ending that day.
                    let name = period_name(rule.period, day);
                    let ends = period_days(rule.period, &name).is_some_and(|(_, last)| last == day);
                    let key = (camera.clone(), rule_job(&rule.id, &name));
                    if !ends
                        || !day_over(rule, day)
                        || video_exists(&roots, camera.as_str(), &rule.id, &name)
                        || failed.get(&key).copied().unwrap_or(0) >= ATTEMPTS
                    {
                        continue;
                    }
                    let made = tokio::select! {
                        () = cancel.cancelled() => return,
                        m = make(&shared, camera, rule, &name, false) => m,
                    };
                    if let Err(e) = made {
                        if e != STOPPED {
                            warn!(camera = %camera, rule = %rule.id, video = %name, error = %e, "time-lapse not made");
                        }
                        let used = failed.entry(key).or_default();
                        *used = attempts_after(&e, *used, ATTEMPTS);
                    }
                }
            }
        }
        // Failures are forgotten once out of the days looked at.
        if let Ok(oldest) = today.checked_sub(jiff::Span::new().days(LOOK_BACK_DAYS + 1)) {
            failed.retain(|(_, key), _| {
                key.rsplit('/')
                    .next()
                    .and_then(period_end)
                    .is_none_or(|end| end >= oldest)
            });
        }
        let rules: HashMap<(String, String), TimelapseRule> = work
            .into_iter()
            .flat_map(|(c, rules)| {
                rules
                    .into_iter()
                    .map(move |r| ((c.to_string(), r.id.clone()), r))
            })
            .collect();
        let _ = tokio::task::spawn_blocking(move || purge(&roots, &rules, today)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(style: TimelapseStyle) -> TimelapseRule {
        TimelapseRule {
            id: "nuit".into(),
            name: "Nuit".into(),
            style,
            ..TimelapseRule::default()
        }
    }

    #[test]
    fn a_period_made_is_not_taken_again() {
        let root = tempfile::tempdir().expect("tmp");
        let roots = vec![("nas".to_owned(), root.path().to_owned())];
        let day: jiff::civil::Date = "2026-12-08".parse().expect("day");
        let today: jiff::civil::Date = "2026-12-11".parse().expect("day");
        let daily = rule(TimelapseStyle::Interval);
        assert!(!period_made(&roots, "sonnette", &daily, day, today));
        let dir = root.path().join(DIR).join(rule_dir("sonnette", "nuit"));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("2026-12-08.mp4"), b"x").expect("video");
        assert!(period_made(&roots, "sonnette", &daily, day, today));
        // Another day, or the video of a period not over yet: still to do.
        let next: jiff::civil::Date = "2026-12-09".parse().expect("day");
        assert!(!period_made(&roots, "sonnette", &daily, next, today));
        let weekly = TimelapseRule {
            period: TimelapsePeriod::Week,
            ..rule(TimelapseStyle::Interval)
        };
        let name = period_name(TimelapsePeriod::Week, next);
        std::fs::write(dir.join(format!("{name}.mp4")), b"x").expect("video");
        assert!(!period_made(&roots, "sonnette", &weekly, next, today));
    }

    #[test]
    fn a_period_older_than_kept_is_not_made() {
        let today: jiff::civil::Date = "2026-12-11".parse().expect("day");
        let day = |d: &str| d.parse::<jiff::civil::Date>().expect("day");
        let kept = |keep_days, period| TimelapseRule {
            keep_days,
            period,
            ..rule(TimelapseStyle::Interval)
        };
        // Kept 2 days: the video of the 8th would be deleted at once.
        let two = kept(2, TimelapsePeriod::Day);
        assert!(period_expired(&two, day("2026-12-08"), today));
        assert!(!period_expired(&two, day("2026-12-09"), today));
        assert!(!period_expired(&two, day("2026-12-10"), today));
        // Kept 30 days: nothing looked back at is too old.
        let thirty = kept(30, TimelapsePeriod::Day);
        assert!(!period_expired(&thirty, day("2026-12-08"), today));
        // A week ending the 6th, kept 1 day: too old; this week: not over.
        let week = kept(1, TimelapsePeriod::Week);
        assert!(period_expired(&week, day("2026-12-04"), today));
        assert!(!period_expired(&week, day("2026-12-09"), today));
        // Its pictures are deleted by the purge, not kept 400 days.
        let root = tempfile::tempdir().expect("tmp");
        let roots = vec![("nas".to_owned(), root.path().to_owned())];
        let dir = root.path().join(DIR).join(rule_dir("jardin", "nuit"));
        for d in ["2026-12-08", "2026-12-10"] {
            std::fs::create_dir_all(dir.join(PICTURES).join(d)).expect("dir");
        }
        let rules = HashMap::from([(("jardin".to_owned(), "nuit".to_owned()), two)]);
        purge(&roots, &rules, today);
        assert!(!dir.join(PICTURES).join("2026-12-08").exists());
        assert!(dir.join(PICTURES).join("2026-12-10").exists());
    }

    #[test]
    fn takes_the_moments_of_each_style() {
        let w = (1_000_000, 2_000_000);
        assert_eq!(ranges(&rule(TimelapseStyle::Interval), w, &[]), [w]);
        // Events padded, joined when they touch, cut to the hours kept; an
        // event still going on counts from its start.
        let events = [
            (900_000, Some(1_100_000)),
            (1_500_000, Some(1_600_000)),
            (1_600_500, Some(1_700_000)),
            (1_900_000, None),
            (2_500_000, Some(2_600_000)),
        ];
        assert_eq!(
            ranges(&rule(TimelapseStyle::Action), w, &events),
            [
                (1_000_000, 1_101_000),
                (1_499_000, 1_701_000),
                (1_899_000, 1_901_000)
            ]
        );
        assert!(ranges(&rule(TimelapseStyle::Action), w, &[]).is_empty());
    }

    #[test]
    fn measures_the_gaps() {
        let dir = tempfile::tempdir().expect("tmp");
        // A day taken before the share was written: not known.
        std::fs::write(dir.path().join(DONE), b"").expect("write");
        assert_eq!(day_cover(dir.path()), None);
        std::fs::write(dir.path().join(DONE), b"1800000 3600000\n").expect("write");
        assert_eq!(day_cover(dir.path()), Some((1_800_000, 3_600_000)));
        // Half of the first day, all of the second; a day without hours
        // (no event for « only the action ») weighs nothing.
        assert_eq!(
            cover_percent(&[(1_800_000, 3_600_000), (3_600_000, 3_600_000), (0, 0)]),
            Some(75)
        );
        assert_eq!(cover_percent(&[(0, 0)]), None);
        assert_eq!(cover_percent(&[]), None);
        assert_eq!(length_ms(&[(0, 10), (20, 25)]), 15);
    }

    #[test]
    fn cuts_the_segments() {
        let seg = |n: &str, s: i64, e: i64| (PathBuf::from(n), s, e);
        let segments = [
            seg("a.mp4", 0, 60_000),
            seg("b.mp4", 60_000, 120_000),
            seg("c.mp4", 120_000, 180_000),
        ];
        // 60 s in the first hours, 30 s in the second (no recording after 180 s).
        assert_eq!(
            covered_ms(&[(30_000, 90_000), (150_000, 200_000)], &segments),
            90_000
        );
        let got = entries(&[(30_000, 90_000), (150_000, 200_000)], &segments);
        assert_eq!(
            got,
            [
                Entry {
                    file: "a.mp4".into(),
                    inpoint: Some(30.0),
                    outpoint: None
                },
                Entry {
                    file: "b.mp4".into(),
                    inpoint: None,
                    outpoint: Some(30.0)
                },
                Entry {
                    file: "c.mp4".into(),
                    inpoint: Some(30.0),
                    outpoint: None
                },
            ]
        );
        assert_eq!(
            concat_list(&got[..1]),
            "ffconcat version 1.0\nfile 'a.mp4'\ninpoint 30.000\n"
        );
    }

    #[test]
    fn builds_the_filters_and_the_hours() {
        let r = TimelapseRule {
            every_s: 120,
            height: 480,
            ..rule(TimelapseStyle::Interval)
        };
        assert_eq!(
            picture_filters(&r, "drawbox=x=0"),
            "select='isnan(prev_selected_t)+gte(t-prev_selected_t,120)',drawbox=x=0,scale=-2:'min(480,ih)'"
        );
        let noon = TimelapseRule {
            height: 0,
            ..rule(TimelapseStyle::SameTime)
        };
        assert_eq!(
            picture_filters(&noon, ""),
            "scale=trunc(iw/2)*2:trunc(ih/2)*2"
        );
        // 21:00 → 07:00: ten hours, the next morning.
        let night = TimelapseRule {
            from_min: 21 * 60,
            to_min: 7 * 60,
            ..rule(TimelapseStyle::Interval)
        };
        let (from, to) = window(&night, jiff::civil::date(2026, 6, 10)).expect("window");
        assert_eq!(to - from, 10 * 3_600_000);
    }

    #[test]
    fn removes_what_is_past_its_time() {
        let root = tempfile::tempdir().expect("tmp");
        let roots = vec![("nas".to_owned(), root.path().to_owned())];
        let dir = root.path().join(DIR).join(rule_dir("jardin", "nuit"));
        let gone = root.path().join(DIR).join(rule_dir("jardin", "vieux"));
        let today = jiff::civil::date(2026, 12, 9);
        for (d, files) in [
            (
                &dir,
                &[
                    "2026-W48.mp4",
                    "2026-W45.mp4",
                    "2026-W45.cover",
                    "notes.txt",
                ][..],
            ),
            (&gone, &["2026-11-30.mp4", "2026-12-08.mp4"][..]),
        ] {
            std::fs::create_dir_all(d).expect("dir");
            for f in files {
                std::fs::write(d.join(f), b"x").expect("write");
            }
        }
        for day in ["2026-11-30", "2026-12-07", "2026-12-08"] {
            let p = dir.join(PICTURES).join(day);
            std::fs::create_dir_all(&p).expect("dir");
            std::fs::write(p.join("000001.jpg"), b"x").expect("write");
        }
        std::fs::create_dir_all(gone.join(PICTURES).join("2026-12-08")).expect("dir");
        let r = TimelapseRule {
            period: TimelapsePeriod::Week,
            keep_days: 14,
            ..rule(TimelapseStyle::Interval)
        };
        // Week 49 (30/11 → 06/12) made; week 50 going on.
        std::fs::write(dir.join("2026-W49.mp4"), b"x").expect("write");
        let rules = HashMap::from([(("jardin".to_owned(), "nuit".to_owned()), r)]);
        purge(&roots, &rules, today);
        // Week 45 ended on 08/11, more than 14 days ago; week 48 on 29/11.
        assert!(!dir.join("2026-W45.mp4").exists());
        assert!(!dir.join("2026-W45.cover").exists());
        assert!(dir.join("2026-W48.mp4").exists());
        assert!(dir.join("notes.txt").exists());
        // Pictures of week 49 gone with its video made; week 50 kept.
        assert!(!dir.join(PICTURES).join("2026-11-30").exists());
        assert!(dir.join(PICTURES).join("2026-12-07").exists());
        assert!(dir.join(PICTURES).join("2026-12-08").exists());
        // A rule no longer set: its pictures go, its videos after 30 days.
        assert!(!gone.join(PICTURES).join("2026-12-08").exists());
        assert!(gone.join("2026-11-30.mp4").exists());
        assert!(gone.join("2026-12-08.mp4").exists());
    }

    /// Pictures taken from two hours of recordings, one every 10 min, then
    /// made into a video (skipped without FFmpeg).
    #[tokio::test]
    async fn takes_pictures_then_makes_the_video() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut segments = Vec::new();
        for i in 0..2_i64 {
            let seg = dir.path().join(format!("seg{i}.mp4"));
            // An hour at 1 picture per second, a key frame every 10 s.
            let made = std::process::Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi"])
                .args(["-i", "testsrc=size=320x240:rate=1", "-t", "3600"])
                .args(["-c:v", "libx264", "-g", "10", "-pix_fmt", "yuv420p"])
                .arg(&seg)
                .status();
            if !made.is_ok_and(|s| s.success()) {
                eprintln!("FFmpeg with libx264 missing: skipped");
                return;
            }
            segments.push((seg, i * 3_600_000, (i + 1) * 3_600_000));
        }
        // From 00:30 to 01:30: one hour over the two segments.
        let list = concat_list(&entries(&[(1_800_000, 5_400_000)], &segments));
        let list_path = dir.path().join("list.txt");
        std::fs::write(&list_path, list).expect("list");
        let pics = dir.path().join("pics");
        std::fs::create_dir_all(&pics).expect("dir");
        let r = TimelapseRule {
            every_s: 600,
            height: 120,
            ..rule(TimelapseStyle::Interval)
        };
        let mut shares = Vec::new();
        take_pictures(
            "ffmpeg",
            &list_path,
            &pics,
            &picture_filters(&r, ""),
            false,
            3600.0,
            &mut |s| shares.push(s),
        )
        .await
        .expect("pictures");
        // Where FFmpeg is, as it goes: up to (nearly) all of the hour.
        assert!(shares.windows(2).all(|w| w[0] <= w[1]), "{shares:?}");
        assert!(shares.last().is_some_and(|s| *s > 0.8), "{shares:?}");
        let taken = pictures_of(&pics);
        assert!((6..=7).contains(&taken.len()), "{} pictures", taken.len());
        // Same time: one picture only.
        let one = dir.path().join("one");
        std::fs::create_dir_all(&one).expect("dir");
        let noon = rule(TimelapseStyle::SameTime);
        take_pictures(
            "ffmpeg",
            &list_path,
            &one,
            &picture_filters(&noon, ""),
            true,
            3600.0,
            &mut |_| {},
        )
        .await
        .expect("picture");
        assert_eq!(pictures_of(&one).len(), 1);
        // The video, at 5 pictures a second.
        let vlist: String = std::iter::once("ffconcat version 1.0\n".to_owned())
            .chain(
                taken
                    .iter()
                    .map(|p| format!("file {}\n", super::super::clips::quote(p))),
            )
            .collect();
        let vlist_path = dir.path().join("video.txt");
        std::fs::write(&vlist_path, vlist).expect("list");
        let out = dir.path().join("out.mp4");
        make_video("ffmpeg", &vlist_path, &out, 5)
            .await
            .expect("video");
        let probe = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-count_frames"])
            .args(["-show_entries", "stream=nb_read_frames,height"])
            .args(["-of", "default=noprint_wrappers=1"])
            .arg(&out)
            .output();
        let Some(probe) = probe.ok().filter(|p| p.status.success()) else {
            eprintln!("ffprobe missing: pictures not counted");
            return;
        };
        let text = String::from_utf8_lossy(&probe.stdout);
        assert!(text.contains("height=120"), "{text}");
        assert!(
            text.contains(&format!("nb_read_frames={}", taken.len())),
            "{text}"
        );
    }
}
