//! Daily time-lapses of the cameras: `<root>/.timelapse/<camera>/<day>.mp4`
//! on a storage destination (`<day>` is `YYYY-MM-DD`, the local day). The
//! application makes them every night (`timelapse` of the camera's
//! detection settings); here they are listed and served.
//!
//! The folder starts with a dot, and the names are not those of segments:
//! the scans of the recordings (retention, index) leave them alone.

use crate::routes::{ApiError, control};
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rustnvr_core::timelapse::TimelapsePeriod;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt as _;
use tower_http::services::ServeFile;

/// Folder of the time-lapses, at the root of a destination.
pub const DIR: &str = ".timelapse";
/// Folder of the time-lapse rules of a camera, in its time-lapse folder:
/// `<root>/.timelapse/<camera>/rules/<rule>/<period>.mp4`.
pub const RULES_DIR: &str = "rules";
/// Extension of the file next to a video of a rule holding the share of its
/// hours that had recordings, in percent (`<period>.cover`).
pub const COVER: &str = "cover";

/// Name of the video of `period` holding `day`: `2026-12-08`, `2026-W50`,
/// `2026-12`, `2026-Q4`, `2026-H2` or `2026`.
pub fn period_name(period: TimelapsePeriod, day: jiff::civil::Date) -> String {
    match period {
        TimelapsePeriod::Day => day.to_string(),
        TimelapsePeriod::Week => {
            let w = day.iso_week_date();
            format!("{:04}-W{:02}", w.year(), w.week())
        }
        TimelapsePeriod::Month => format!("{:04}-{:02}", day.year(), day.month()),
        TimelapsePeriod::Quarter => format!("{:04}-Q{}", day.year(), (day.month() - 1) / 3 + 1),
        TimelapsePeriod::HalfYear => format!("{:04}-H{}", day.year(), (day.month() - 1) / 6 + 1),
        TimelapsePeriod::Year => format!("{:04}", day.year()),
    }
}

/// First and last days of the period named `name` (`None`: not a name of
/// that period).
pub fn period_days(
    period: TimelapsePeriod,
    name: &str,
) -> Option<(jiff::civil::Date, jiff::civil::Date)> {
    let num = |s: &str| -> Option<i16> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let (first, last) = match period {
        TimelapsePeriod::Day => {
            if !valid_day(name) {
                return None;
            }
            let d: jiff::civil::Date = name.parse().ok()?;
            (d, d)
        }
        TimelapsePeriod::Week => {
            let (y, w) = name.split_once("-W")?;
            if y.len() != 4 || w.len() != 2 {
                return None;
            }
            let monday = jiff::civil::ISOWeekDate::new(
                num(y)?,
                i8::try_from(num(w)?).ok()?,
                jiff::civil::Weekday::Monday,
            )
            .ok()?
            .date();
            (monday, monday.checked_add(jiff::Span::new().days(6)).ok()?)
        }
        TimelapsePeriod::Month => {
            let (y, m) = name.split_once('-')?;
            if y.len() != 4 || m.len() != 2 {
                return None;
            }
            let first = jiff::civil::Date::new(num(y)?, i8::try_from(num(m)?).ok()?, 1).ok()?;
            (first, first.last_of_month())
        }
        TimelapsePeriod::Quarter | TimelapsePeriod::HalfYear => {
            let (mark, months) = if period == TimelapsePeriod::Quarter {
                ("-Q", 3)
            } else {
                ("-H", 6)
            };
            let (y, n) = name.split_once(mark)?;
            if y.len() != 4 || n.len() != 1 {
                return None;
            }
            let n = i8::try_from(num(n)?).ok()?;
            if !(1..=12 / months).contains(&n) {
                return None;
            }
            let first = jiff::civil::Date::new(num(y)?, (n - 1) * months + 1, 1).ok()?;
            let last = first
                .checked_add(jiff::Span::new().months(months))
                .ok()?
                .yesterday()
                .ok()?;
            (first, last)
        }
        TimelapsePeriod::Year => {
            if name.len() != 4 {
                return None;
            }
            let y = num(name)?;
            (
                jiff::civil::Date::new(y, 1, 1).ok()?,
                jiff::civil::Date::new(y, 12, 31).ok()?,
            )
        }
    };
    (period_name(period, first) == name).then_some((first, last))
}

/// Whether `name` names a period of some kind (the only video names of a
/// rule joined to a path).
pub fn valid_period_name(name: &str) -> bool {
    TimelapsePeriod::ALL
        .into_iter()
        .any(|p| period_days(p, name).is_some())
}

/// Key of a video of a rule among the jobs of a camera (those of the daily
/// time-lapse are bare days).
pub fn rule_job(rule: &str, name: &str) -> String {
    format!("{rule}/{name}")
}

/// Whether `day` is a `YYYY-MM-DD` date (the only names joined to a path).
pub fn valid_day(day: &str) -> bool {
    let b = day.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

/// Where a time-lapse being made is (kept in memory by the API state).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    /// Waiting for another one to be made first (one at a time).
    Waiting,
    /// Being made: how far, 0 to 100.
    Making(u8),
    /// It could not be made: why (French).
    Failed(String),
}

/// A time-lapse of a camera: ready, or on its way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TimelapseDto {
    /// Local day, `YYYY-MM-DD`.
    pub day: String,
    /// `ready`, `waiting`, `making` or `failed`.
    pub state: &'static str,
    /// Size of the video (0 while it is not ready).
    pub bytes: u64,
    /// Destination holding it (empty while it is not ready).
    pub destination: String,
    /// How far it is made, 0 to 100 (`making` only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    /// Why it could not be made (`failed` only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Share of the hours that had recordings, in percent (videos of a
    /// rule made by 2026.12.02 or later; a camera recording only on motion leaves
    /// gaps).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<u8>,
}

/// The videos with the time-lapses on their way: one of a day being made
/// again takes the place of its video. Newest first.
fn with_jobs(mut ready: Vec<TimelapseDto>, jobs: Vec<(String, Job)>) -> Vec<TimelapseDto> {
    for (day, job) in jobs {
        ready.retain(|t| t.day != day);
        let (state, percent, error) = match job {
            Job::Waiting => ("waiting", None, None),
            Job::Making(p) => ("making", Some(p.min(100)), None),
            Job::Failed(e) => ("failed", None, Some(e)),
        };
        ready.push(TimelapseDto {
            day,
            state,
            bytes: 0,
            destination: String::new(),
            percent,
            error,
            coverage: None,
        });
    }
    ready.sort_by(|a, b| b.day.cmp(&a.day));
    ready
}

/// The time-lapses of `camera` on every destination, newest first. Blocking.
fn list(roots: &[(String, PathBuf)], camera: &str) -> Vec<TimelapseDto> {
    list_in(roots, &PathBuf::from(camera), valid_day)
}

/// The videos of the folder `sub` (under the time-lapse folder) on every
/// destination whose name passes `valid`, newest first. Blocking.
fn list_in(
    roots: &[(String, PathBuf)],
    sub: &std::path::Path,
    valid: fn(&str) -> bool,
) -> Vec<TimelapseDto> {
    let mut out: Vec<(TimelapseDto, std::time::SystemTime)> = Vec::new();
    for (destination, root) in roots {
        let Ok(entries) = std::fs::read_dir(root.join(DIR).join(sub)) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name();
            let Some(day) = name.to_str().and_then(|n| n.strip_suffix(".mp4")) else {
                continue;
            };
            let Ok(meta) = e.metadata() else { continue };
            if valid(day) && meta.is_file() && meta.len() > 0 {
                let coverage = std::fs::read_to_string(
                    root.join(DIR).join(sub).join(format!("{day}.{COVER}")),
                )
                .ok()
                .and_then(|t| t.trim().parse::<u8>().ok())
                .map(|c| c.min(100));
                let dto = TimelapseDto {
                    day: day.to_owned(),
                    state: "ready",
                    bytes: meta.len(),
                    destination: destination.clone(),
                    percent: None,
                    error: None,
                    coverage,
                };
                out.push((dto, meta.modified().unwrap_or(std::time::UNIX_EPOCH)));
            }
        }
    }
    // The same name on two destinations (made again after the camera
    // changed of destination): the newest.
    out.sort_by(|a, b| b.0.day.cmp(&a.0.day).then(b.1.cmp(&a.1)));
    out.dedup_by(|a, b| a.0.day == b.0.day);
    out.into_iter().map(|(dto, _)| dto).collect()
}

fn roots(state: &ApiState) -> Vec<(String, PathBuf)> {
    state
        .local_destinations()
        .into_iter()
        .filter(|d| d.remote.is_none())
        .map(|d| (d.id, d.root))
        .collect()
}

fn known_camera(state: &ApiState, camera: &str) -> Result<(), ApiError> {
    if state.cameras().iter().any(|c| c.id.as_str() == camera) {
        Ok(())
    } else {
        Err(ApiError::not_found(format!("no camera {camera:?}")))
    }
}

/// `GET /cameras/{id}/timelapses`: the videos, and those on their way.
pub(crate) async fn timelapses(
    State(state): State<Arc<ApiState>>,
    Path(camera): Path<String>,
) -> Result<Json<Vec<TimelapseDto>>, ApiError> {
    Ok(Json(list_for(&state, camera).await?))
}

/// The time-lapses of `camera`, and those on their way (the caller checks
/// the account sees the camera).
pub(crate) async fn list_for(
    state: &ApiState,
    camera: String,
) -> Result<Vec<TimelapseDto>, ApiError> {
    known_camera(state, &camera)?;
    let roots = roots(state);
    let jobs: Vec<(String, Job)> = state
        .timelapse_jobs(&camera)
        .into_iter()
        .filter(|(d, _)| !d.contains('/'))
        .collect();
    let found = tokio::task::spawn_blocking(move || list(&roots, &camera))
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    Ok(with_jobs(found, jobs))
}

/// `GET /cameras/{id}/timelapses/{day}`: the video (Range requests served).
pub(crate) async fn timelapse(
    State(state): State<Arc<ApiState>>,
    Path((camera, day)): Path<(String, String)>,
    req: Request,
) -> Result<Response, ApiError> {
    known_camera(&state, &camera)?;
    let day = day.strip_suffix(".mp4").unwrap_or(&day).to_owned();
    if !valid_day(&day) {
        return Err(ApiError::bad_request(
            "jour attendu sous la forme AAAA-MM-JJ",
        ));
    }
    let path = roots(&state)
        .into_iter()
        .map(|(_, root)| root.join(DIR).join(&camera).join(format!("{day}.mp4")))
        .find(|p| p.is_file())
        .ok_or_else(|| ApiError::not_found(format!("pas de time-lapse le {day}")))?;
    // Serving a file never fails (`Infallible`): a missing file is a 404.
    let Ok(response) = ServeFile::new(&path).oneshot(req).await;
    Ok(response.into_response())
}

/// `POST /cameras/{id}/timelapses/{day}` (administrators): makes the
/// time-lapse of that day now, in the background.
pub(crate) async fn make_timelapse(
    State(state): State<Arc<ApiState>>,
    Path((camera, day)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    start_timelapse(&state, camera, day).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Makes the time-lapse of `camera` for `day` now, in the background (the
/// caller checks the account sees the camera).
pub(crate) async fn start_timelapse(
    state: &ApiState,
    camera: String,
    day: String,
) -> Result<(), ApiError> {
    known_camera(state, &camera)?;
    if !valid_day(&day) {
        return Err(ApiError::bad_request(
            "jour attendu sous la forme AAAA-MM-JJ",
        ));
    }
    control(state)?.make_timelapse(camera, day).await?;
    Ok(())
}

/// `DELETE /cameras/{id}/timelapses/{day}` (administrators): stops the
/// time-lapse of that day if it is on its way, else removes its video (on
/// every destination) and forgets a failure.
pub(crate) async fn delete_timelapse(
    State(state): State<Arc<ApiState>>,
    Path((camera, day)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    known_camera(&state, &camera)?;
    if !valid_day(&day) {
        return Err(ApiError::bad_request(
            "jour attendu sous la forme AAAA-MM-JJ",
        ));
    }
    if control(&state)?
        .stop_timelapse(camera.clone(), day.clone())
        .await
    {
        tracing::info!(camera = %camera, day = %day, "time-lapse stopped");
        return Ok(StatusCode::NO_CONTENT);
    }
    let failed = state
        .timelapse_jobs(&camera)
        .iter()
        .any(|(d, j)| *d == day && matches!(j, Job::Failed(_)));
    state.set_timelapse_job(&camera, &day, None);
    let paths: Vec<PathBuf> = roots(&state)
        .into_iter()
        .map(|(_, root)| root.join(DIR).join(&camera).join(format!("{day}.mp4")))
        .collect();
    let removed = tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .filter(|p| std::fs::remove_file(p).is_ok())
            .count()
    })
    .await
    .map_err(|e| ApiError::unavailable(e.to_string()))?;
    if removed == 0 && !failed {
        return Err(ApiError::not_found(format!("pas de time-lapse le {day}")));
    }
    tracing::info!(camera = %camera, day = %day, files = removed, "time-lapse removed");
    Ok(StatusCode::NO_CONTENT)
}

/// Folder of the videos of `rule` of `camera`, under the time-lapse folder.
pub fn rule_dir(camera: &str, rule: &str) -> PathBuf {
    PathBuf::from(camera).join(RULES_DIR).join(rule)
}

fn known_rule(rule: &str) -> Result<(), ApiError> {
    if rustnvr_core::timelapse::valid_rule_id(rule) {
        Ok(())
    } else {
        Err(ApiError::bad_request("time-lapse inconnu"))
    }
}

fn checked_name(name: &str) -> Result<String, ApiError> {
    let name = name.strip_suffix(".mp4").unwrap_or(name);
    if valid_period_name(name) {
        Ok(name.to_owned())
    } else {
        Err(ApiError::bad_request(
            "période attendue : AAAA-MM-JJ, AAAA-Wss, AAAA-MM, AAAA-Qn, AAAA-Hn ou AAAA",
        ))
    }
}

/// `GET /cameras/{id}/timelapse-rules/{rule}`: the videos of a rule, and
/// those on their way, newest first.
pub(crate) async fn rule_videos(
    State(state): State<Arc<ApiState>>,
    Path((camera, rule)): Path<(String, String)>,
) -> Result<Json<Vec<TimelapseDto>>, ApiError> {
    known_camera(&state, &camera)?;
    known_rule(&rule)?;
    let roots = roots(&state);
    let prefix = format!("{rule}/");
    let jobs: Vec<(String, Job)> = state
        .timelapse_jobs(&camera)
        .into_iter()
        .filter_map(|(d, j)| d.strip_prefix(&prefix).map(|n| (n.to_owned(), j)))
        .collect();
    let sub = rule_dir(&camera, &rule);
    let found = tokio::task::spawn_blocking(move || list_in(&roots, &sub, valid_period_name))
        .await
        .map_err(|e| ApiError::unavailable(e.to_string()))?;
    Ok(Json(with_jobs(found, jobs)))
}

/// `GET /cameras/{id}/timelapse-rules/{rule}/{name}`: a video of a rule
/// (Range requests served); `latest` is the newest one.
pub(crate) async fn rule_video(
    State(state): State<Arc<ApiState>>,
    Path((camera, rule, name)): Path<(String, String, String)>,
    req: Request,
) -> Result<Response, ApiError> {
    known_camera(&state, &camera)?;
    known_rule(&rule)?;
    let roots = roots(&state);
    let sub = rule_dir(&camera, &rule);
    let path = if name.strip_suffix(".mp4").unwrap_or(&name) == "latest" {
        let found = {
            let (roots, sub) = (roots.clone(), sub.clone());
            tokio::task::spawn_blocking(move || list_in(&roots, &sub, valid_period_name))
                .await
                .map_err(|e| ApiError::unavailable(e.to_string()))?
        };
        // The newest by the date of its file: names of different periods
        // (after a change of the rule) do not sort together.
        let newest = found
            .iter()
            .filter_map(|v| {
                let p = roots
                    .iter()
                    .find(|(d, _)| *d == v.destination)?
                    .1
                    .join(DIR)
                    .join(&sub)
                    .join(format!("{}.mp4", v.day));
                let at = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
                Some((at, p))
            })
            .max_by_key(|(at, _)| *at)
            .map(|(_, p)| p);
        newest.ok_or_else(|| ApiError::not_found("aucune vidéo pour ce time-lapse"))?
    } else {
        let name = checked_name(&name)?;
        roots
            .into_iter()
            .map(|(_, root)| root.join(DIR).join(&sub).join(format!("{name}.mp4")))
            .find(|p| p.is_file())
            .ok_or_else(|| ApiError::not_found(format!("pas de vidéo {name}")))?
    };
    let Ok(response) = ServeFile::new(&path).oneshot(req).await;
    Ok(response.into_response())
}

/// `POST /cameras/{id}/timelapse-once/{name}` (administrators): makes the
/// video `name` once with the settings sent (a `TimelapseRule`; its `id`,
/// `name` and `keep_days` are not used), in the background. It is listed and
/// served as the rule `rustnvr_core::timelapse::ON_DEMAND_ID`.
pub(crate) async fn make_once_video(
    State(state): State<Arc<ApiState>>,
    Path((camera, name)): Path<(String, String)>,
    Json(rule): Json<rustnvr_core::timelapse::TimelapseRule>,
) -> Result<StatusCode, ApiError> {
    known_camera(&state, &camera)?;
    let name = checked_name(&name)?;
    control(&state)?
        .make_timelapse_once(camera, rule, name)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

/// `POST /cameras/{id}/timelapse-rules/{rule}/{name}` (administrators):
/// makes that video now, in the background, with the days of its period
/// up to yesterday.
pub(crate) async fn make_rule_video(
    State(state): State<Arc<ApiState>>,
    Path((camera, rule, name)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    known_camera(&state, &camera)?;
    known_rule(&rule)?;
    let name = checked_name(&name)?;
    control(&state)?
        .make_timelapse_rule(camera, rule, name)
        .await?;
    Ok(StatusCode::ACCEPTED)
}

/// `DELETE /cameras/{id}/timelapse-rules/{rule}/{name}` (administrators):
/// stops that video if it is on its way, else removes it (on every
/// destination) and forgets a failure.
pub(crate) async fn delete_rule_video(
    State(state): State<Arc<ApiState>>,
    Path((camera, rule, name)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    known_camera(&state, &camera)?;
    known_rule(&rule)?;
    let name = checked_name(&name)?;
    let key = rule_job(&rule, &name);
    if control(&state)?
        .stop_timelapse(camera.clone(), key.clone())
        .await
    {
        tracing::info!(camera = %camera, rule = %rule, video = %name, "time-lapse stopped");
        return Ok(StatusCode::NO_CONTENT);
    }
    let failed = state
        .timelapse_jobs(&camera)
        .iter()
        .any(|(d, j)| *d == key && matches!(j, Job::Failed(_)));
    state.set_timelapse_job(&camera, &key, None);
    let sub = rule_dir(&camera, &rule);
    let dirs: Vec<PathBuf> = roots(&state)
        .into_iter()
        .map(|(_, root)| root.join(DIR).join(&sub))
        .collect();
    let file = name.clone();
    let removed = tokio::task::spawn_blocking(move || {
        dirs.iter()
            .filter(|d| {
                let _ = std::fs::remove_file(d.join(format!("{file}.{COVER}")));
                std::fs::remove_file(d.join(format!("{file}.mp4"))).is_ok()
            })
            .count()
    })
    .await
    .map_err(|e| ApiError::unavailable(e.to_string()))?;
    if removed == 0 && !failed {
        return Err(ApiError::not_found(format!("pas de vidéo {name}")));
    }
    tracing::info!(camera = %camera, rule = %rule, video = %name, "time-lapse removed");
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustnvr_core::timelapse::TimelapsePeriod as P;

    #[test]
    fn lists_the_newest_of_two_copies() {
        let (a, b) = (
            tempfile::tempdir().expect("dir"),
            tempfile::tempdir().expect("dir"),
        );
        let roots = [
            ("local".to_owned(), a.path().to_path_buf()),
            ("nas".to_owned(), b.path().to_path_buf()),
        ];
        let sub = PathBuf::from("cam");
        let put = |root: &std::path::Path, name: &str, age_s: u64| {
            let dir = root.join(DIR).join("cam");
            std::fs::create_dir_all(&dir).expect("dir");
            let f = std::fs::File::create(dir.join(name)).expect("file");
            std::io::Write::write_all(&mut &f, b"x").expect("write");
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age_s))
                .expect("time");
        };
        put(a.path(), "2026-12-08.mp4", 3600);
        put(b.path(), "2026-12-08.mp4", 0);
        put(a.path(), "2026-12-07.mp4", 0);
        let got: Vec<(String, String)> = list_in(&roots, &sub, valid_period_name)
            .into_iter()
            .map(|t| (t.day, t.destination))
            .collect();
        assert_eq!(
            got,
            [
                ("2026-12-08".to_owned(), "nas".to_owned()),
                ("2026-12-07".to_owned(), "local".to_owned())
            ]
        );
    }

    #[test]
    fn names_the_periods() {
        let d = jiff::civil::date(2026, 12, 8);
        assert_eq!(period_name(P::Day, d), "2026-12-08");
        assert_eq!(period_name(P::Week, d), "2026-W50");
        assert_eq!(period_name(P::Month, d), "2026-12");
        assert_eq!(period_name(P::Quarter, d), "2026-Q4");
        assert_eq!(period_name(P::HalfYear, d), "2026-H2");
        assert_eq!(period_name(P::Year, d), "2026");
        assert_eq!(
            period_name(P::Quarter, jiff::civil::date(2026, 4, 1)),
            "2026-Q2"
        );
        assert_eq!(
            period_name(P::HalfYear, jiff::civil::date(2026, 6, 30)),
            "2026-H1"
        );
        // 1 January 2027 is a Friday: week 53 of 2026.
        assert_eq!(
            period_name(P::Week, jiff::civil::date(2027, 1, 1)),
            "2026-W53"
        );
        assert_eq!(
            period_days(P::Week, "2026-W50"),
            Some((
                jiff::civil::date(2026, 12, 7),
                jiff::civil::date(2026, 12, 13)
            ))
        );
        assert_eq!(
            period_days(P::Month, "2026-02"),
            Some((
                jiff::civil::date(2026, 2, 1),
                jiff::civil::date(2026, 2, 28)
            ))
        );
        assert_eq!(
            period_days(P::Year, "2026"),
            Some((
                jiff::civil::date(2026, 1, 1),
                jiff::civil::date(2026, 12, 31)
            ))
        );
        assert_eq!(
            period_days(P::Quarter, "2026-Q1"),
            Some((
                jiff::civil::date(2026, 1, 1),
                jiff::civil::date(2026, 3, 31)
            ))
        );
        assert_eq!(
            period_days(P::HalfYear, "2026-H2"),
            Some((
                jiff::civil::date(2026, 7, 1),
                jiff::civil::date(2026, 12, 31)
            ))
        );
        assert_eq!(period_days(P::Day, "2026-12-08").map(|p| p.0), Some(d));
        for bad in [
            "2026-W5",
            "2026-W54",
            "2026-Q0",
            "2026-Q5",
            "2026-H3",
            "2026-Q12",
            "2026-13",
            "26",
            "../x",
            "2026-W50.mp4",
            "+026",
        ] {
            assert!(!valid_period_name(bad), "{bad}");
        }
        for good in [
            "2026-12-08",
            "2026-W50",
            "2026-12",
            "2026-Q4",
            "2026-H1",
            "2026",
        ] {
            assert!(valid_period_name(good), "{good}");
        }
    }

    #[test]
    fn checks_days_and_lists_videos() {
        assert!(valid_day("2026-11-18"));
        for bad in [
            "2026-11-1",
            "2026/11/18",
            "../../etc/x",
            "2026-11-18.mp4",
            "abcd-ef-gh",
        ] {
            assert!(!valid_day(bad), "{bad}");
        }
        let nas = tempfile::tempdir().expect("tmp");
        let local = tempfile::tempdir().expect("tmp");
        let put = |root: &std::path::Path, name: &str, bytes: &[u8]| {
            let dir = root.join(DIR).join("garage");
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(dir.join(name), bytes).expect("write");
        };
        put(nas.path(), "2026-11-17.mp4", b"abc");
        put(nas.path(), "2026-11-18.mp4", b"abcd");
        put(local.path(), "2026-11-18.mp4", b"x");
        put(nas.path(), "2026-11-19.mp4.part", b"partial");
        put(nas.path(), "notes.txt", b"other");
        put(nas.path(), "2026-11-16.mp4", b"");
        // The same day on both: the newest file wins, here the one on the
        // NAS (dates set, as both are written within the same clock tick
        // or not).
        let age = |root: &std::path::Path, secs: u64| {
            std::fs::File::options()
                .write(true)
                .open(root.join(DIR).join("garage").join("2026-11-18.mp4"))
                .expect("open")
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .expect("date");
        };
        age(nas.path(), 2_000_000_000);
        age(local.path(), 1_000_000_000);
        let roots = vec![
            ("nas".to_owned(), nas.path().to_owned()),
            ("local".to_owned(), local.path().to_owned()),
        ];
        let found = list(&roots, "garage");
        let days: Vec<(&str, u64, &str)> = found
            .iter()
            .map(|t| (t.day.as_str(), t.bytes, t.destination.as_str()))
            .collect();
        // Newest first, once per day, unfinished and empty files left out.
        assert_eq!(days, [("2026-11-18", 4, "nas"), ("2026-11-17", 3, "nas")]);
        assert!(list(&roots, "jardin").is_empty());

        // With those on their way: a day made again takes the place of its
        // video; a failure says why.
        let all = with_jobs(
            found,
            vec![
                ("2026-11-18".to_owned(), Job::Making(42)),
                ("2026-11-19".to_owned(), Job::Waiting),
                (
                    "2026-11-10".to_owned(),
                    Job::Failed("aucun enregistrement".into()),
                ),
            ],
        );
        let states: Vec<(&str, &str, Option<u8>)> = all
            .iter()
            .map(|t| (t.day.as_str(), t.state, t.percent))
            .collect();
        assert_eq!(
            states,
            [
                ("2026-11-19", "waiting", None),
                ("2026-11-18", "making", Some(42)),
                ("2026-11-17", "ready", None),
                ("2026-11-10", "failed", None),
            ]
        );
        assert_eq!(all[3].error.as_deref(), Some("aucun enregistrement"));
    }
}
