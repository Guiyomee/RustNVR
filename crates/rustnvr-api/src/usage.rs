//! Resource use over time (`GET /usage?period=1h|24h|7d`), for the
//! statistics tab of the settings: the whole server (processor, memory,
//! graphics chip, machine) and each camera (its FFmpeg processes and
//! recording thread, bit rate, object recognition).
//!
//! The sampler of `state.rs` hands a [`Sample`] every 2 s; each minute,
//! their mean and peak go to the database (`usage_minutes`), kept 7 days.
//! The reception of the RTSP streams runs on the shared runtime and cannot
//! be told apart: it stays in the server figures (« RustNVR (commun) » in
//! the interface).

use crate::routes::ApiError;
use crate::state::ApiState;
use axum::Json;
use axum::extract::{Query, State};
use rustnvr_core::CameraId;
use rustnvr_storage::{MeanPeak, UsageMinute};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the minutes are kept.
pub(crate) const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

const MINUTE_MS: i64 = 60_000;

/// Clock ticks per second of `/proc/<pid>/stat`.
const USER_HZ: f64 = 100.0;

/// What the sampler measured at one moment.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sample {
    /// RustNVR and its FFmpeg: processor (% of one core), memory.
    pub service_cpu: Option<f64>,
    pub service_mem: Option<f64>,
    /// Graphics chip busy share (the busiest card), percent.
    pub gpu: Option<f64>,
    /// Whole machine: processor (% of all cores), memory in use.
    pub host_cpu: Option<f64>,
    pub host_mem: Option<f64>,
    /// Interface of the default route: received and sent, kbit/s.
    pub net_rx: Option<f64>,
    pub net_tx: Option<f64>,
    /// Bit rate received per camera, kbit/s.
    pub kbps: HashMap<CameraId, f64>,
}

/// Running sums of one measure over the current minute.
#[derive(Clone, Copy, Debug, Default)]
struct Acc {
    sum: f64,
    count: u32,
    peak: f64,
}

impl Acc {
    fn push(&mut self, v: f64) {
        if !v.is_finite() {
            return;
        }
        self.sum += v;
        self.peak = if self.count == 0 { v } else { self.peak.max(v) };
        self.count += 1;
    }

    fn get(&self) -> Option<MeanPeak> {
        (self.count > 0).then(|| MeanPeak {
            mean: self.sum / f64::from(self.count),
            peak: self.peak,
        })
    }
}

/// The measures of one scope over the current minute.
#[derive(Clone, Debug, Default)]
struct ScopeAcc {
    cpu: Acc,
    mem: Acc,
    kbps: Acc,
    gpu: Acc,
    host_cpu: Acc,
    host_mem: Acc,
    net_rx: Acc,
    net_tx: Acc,
}

/// Measures the cameras' processes and threads, and adds samples up by
/// minute.
#[derive(Default)]
pub(crate) struct UsageSampler {
    /// Processor ticks of each process (`false`) or thread (`true`) at the
    /// last sample.
    ticks: HashMap<(bool, u32), u64>,
    at: Option<Instant>,
    /// Analyses counted at the start of the minute, per camera.
    ai_start: HashMap<CameraId, (u64, Duration)>,
    minute_ms: Option<i64>,
    scopes: BTreeMap<String, ScopeAcc>,
}

impl UsageSampler {
    /// Adds `sample` (taken at `now_ms`, wall clock) and the cameras'
    /// processes; returns the rows of the minute that just ended, if one
    /// did.
    pub(crate) fn push(&mut self, sample: &Sample, now_ms: i64) -> Option<Vec<UsageMinute>> {
        let minute = now_ms - now_ms.rem_euclid(MINUTE_MS);
        let usage = rustnvr_core::usage::snapshot();
        let finished = match self.minute_ms {
            Some(m) if m != minute => Some(self.take(m, &usage.ai)),
            None => {
                self.ai_start = usage.ai.clone();
                None
            }
            _ => None,
        };
        self.minute_ms = Some(minute);
        let (cpu, mem) = self.cameras(&usage);
        let server = self.scopes.entry(String::new()).or_default();
        if let Some(v) = sample.service_cpu {
            server.cpu.push(v);
        }
        if let Some(v) = sample.service_mem {
            server.mem.push(v);
        }
        if let Some(v) = sample.gpu {
            server.gpu.push(v);
        }
        if let Some(v) = sample.host_cpu {
            server.host_cpu.push(v);
        }
        if let Some(v) = sample.host_mem {
            server.host_mem.push(v);
        }
        if let Some(v) = sample.net_rx {
            server.net_rx.push(v);
        }
        if let Some(v) = sample.net_tx {
            server.net_tx.push(v);
        }
        if !sample.kbps.is_empty() {
            server.kbps.push(sample.kbps.values().sum());
        }
        let cameras: std::collections::BTreeSet<&CameraId> = sample
            .kbps
            .keys()
            .chain(cpu.keys())
            .chain(mem.keys())
            .collect();
        for camera in cameras {
            let acc = self.scopes.entry(camera.to_string()).or_default();
            if let Some(v) = sample.kbps.get(camera) {
                acc.kbps.push(*v);
            }
            acc.cpu.push(cpu.get(camera).copied().unwrap_or(0.0));
            acc.mem.push(mem.get(camera).copied().unwrap_or(0.0));
        }
        finished
    }

    /// Processor (% of one core) and memory of each camera's processes and
    /// threads since the last call.
    fn cameras(
        &mut self,
        usage: &rustnvr_core::usage::Snapshot,
    ) -> (HashMap<CameraId, f64>, HashMap<CameraId, f64>) {
        let now = Instant::now();
        let secs = self
            .at
            .map(|at| now.duration_since(at).as_secs_f64())
            .filter(|s| *s > 0.0);
        self.at = Some(now);
        let mut ticks = HashMap::new();
        let mut cpu: HashMap<CameraId, f64> = HashMap::new();
        let mut mem: HashMap<CameraId, f64> = HashMap::new();
        let entries = usage
            .processes
            .iter()
            .map(|(id, c)| (false, *id, c))
            .chain(usage.threads.iter().map(|(id, c)| (true, *id, c)));
        for (thread, id, camera) in entries {
            let dir = if thread {
                format!("/proc/self/task/{id}")
            } else {
                format!("/proc/{id}")
            };
            let Some(t) = read_ticks(&dir) else { continue };
            ticks.insert((thread, id), t);
            if let (Some(secs), Some(before)) = (secs, self.ticks.get(&(thread, id))) {
                let used = t.saturating_sub(*before) as f64 / USER_HZ;
                *cpu.entry(camera.clone()).or_default() += 100.0 * used / secs;
            } else {
                cpu.entry(camera.clone()).or_default();
            }
            // A thread shares the memory of RustNVR: only processes count.
            if !thread && let Some(rss) = read_rss(&dir) {
                *mem.entry(camera.clone()).or_default() += rss as f64;
            }
        }
        self.ticks = ticks;
        (cpu, mem)
    }

    /// The rows of minute `minute_ms`, and a fresh start.
    fn take(
        &mut self,
        minute_ms: i64,
        ai: &HashMap<CameraId, (u64, Duration)>,
    ) -> Vec<UsageMinute> {
        let mut rows: Vec<UsageMinute> = std::mem::take(&mut self.scopes)
            .into_iter()
            .map(|(scope, a)| UsageMinute {
                minute_ms,
                scope,
                cpu: a.cpu.get(),
                mem: a.mem.get(),
                kbps: a.kbps.get(),
                gpu: a.gpu.get(),
                host_cpu: a.host_cpu.get(),
                host_mem: a.host_mem.get(),
                net_rx: a.net_rx.get(),
                net_tx: a.net_tx.get(),
                ai_count: 0,
                ai_ms: 0.0,
            })
            .collect();
        let mut total = (0u32, 0.0f64);
        for (camera, (count, took)) in ai {
            let (count0, took0) = self.ai_start.get(camera).copied().unwrap_or_default();
            let n = u32::try_from(count.saturating_sub(count0)).unwrap_or(u32::MAX);
            let ms = took.saturating_sub(took0).as_secs_f64() * 1000.0;
            if n == 0 {
                continue;
            }
            total.0 += n;
            total.1 += ms;
            let scope = camera.to_string();
            match rows.iter_mut().find(|r| r.scope == scope) {
                Some(r) => {
                    r.ai_count = n;
                    r.ai_ms = ms;
                }
                None => rows.push(UsageMinute {
                    minute_ms,
                    scope,
                    ai_count: n,
                    ai_ms: ms,
                    ..UsageMinute::default()
                }),
            }
        }
        if let Some(server) = rows.iter_mut().find(|r| r.scope.is_empty()) {
            server.ai_count = total.0;
            server.ai_ms = total.1;
        }
        self.ai_start = ai.clone();
        rows
    }
}

/// utime + stime of `/proc/<pid>` or `/proc/self/task/<tid>`.
fn read_ticks(dir: &str) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("{dir}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some(utime + stime)
}

/// Resident memory of `/proc/<pid>`, bytes.
fn read_rss(dir: &str) -> Option<u64> {
    let status = std::fs::read_to_string(format!("{dir}/status")).ok()?;
    let kib: u64 = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kib * 1024)
}

/// Query of `GET /usage`.
#[derive(Deserialize)]
pub(crate) struct UsageQuery {
    /// `1h`, `24h` (default) or `7d`.
    period: Option<String>,
}

/// One point of a series: mean and peak of each measure over `step_ms`.
#[derive(Serialize, Debug, Default, PartialEq)]
pub(crate) struct UsagePoint {
    /// Start of the step (ms since the Unix epoch).
    t: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mem: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kbps: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gpu: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_cpu: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_mem: Option<[f64; 2]>,
    /// Interface of the default route: received, sent (kbit/s).
    #[serde(skip_serializing_if = "Option::is_none")]
    net_rx: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    net_tx: Option<[f64; 2]>,
    /// Analyses of the object recognition, and their total time (ms).
    ai_count: u32,
    ai_ms: f64,
}

/// The points of one scope.
#[derive(Serialize, Debug, PartialEq)]
pub(crate) struct UsageSeries {
    /// `null`: the whole server; otherwise a camera id.
    camera: Option<String>,
    points: Vec<UsagePoint>,
}

/// Body of `GET /usage`.
#[derive(Serialize, Debug)]
pub(crate) struct UsageBody {
    period: &'static str,
    /// Length of one point.
    step_ms: i64,
    from_ms: i64,
    to_ms: i64,
    /// Processor cores of the machine (100 % of `host_cpu` is all of them).
    cores: usize,
    /// RAM of the machine.
    memory_total_bytes: Option<u64>,
    /// The whole server first, then the cameras.
    series: Vec<UsageSeries>,
}

/// `GET /usage`.
pub(crate) async fn usage(
    State(state): State<Arc<ApiState>>,
    principal: Option<axum::Extension<crate::auth::Principal>>,
    Query(q): Query<UsageQuery>,
) -> Result<Json<UsageBody>, ApiError> {
    let (period, span, step) = match q.period.as_deref().unwrap_or("24h") {
        "1h" => ("1h", 3_600_000, MINUTE_MS),
        "24h" => ("24h", 86_400_000, 5 * MINUTE_MS),
        "7d" => ("7d", 7 * 86_400_000, 30 * MINUTE_MS),
        other => {
            return Err(ApiError::bad_request(format!(
                "period {other:?} : 1h, 24h ou 7d"
            )));
        }
    };
    let db = state
        .database
        .get()
        .ok_or_else(|| ApiError::unavailable("base de données indisponible"))?;
    let to_ms = crate::state::unix_ms(std::time::SystemTime::now());
    let from_ms = to_ms - span;
    let from_ms = from_ms - from_ms.rem_euclid(step);
    let rows = db
        .usage_since(from_ms)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let mut series = group(rows, step);
    // A viewer limited to some cameras sees only theirs.
    series.retain(|s| {
        s.camera
            .as_ref()
            .is_none_or(|c| crate::auth::sees(principal.as_ref(), c))
    });
    let memory_total_bytes = state.live().memory.map(|m| m.total_bytes);
    Ok(Json(UsageBody {
        period,
        step_ms: step,
        from_ms,
        to_ms,
        cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
        memory_total_bytes,
        series,
    }))
}

/// Gathers the minutes into points of `step` per scope: mean of the means,
/// highest peak, analyses added up.
fn group(rows: Vec<UsageMinute>, step: i64) -> Vec<UsageSeries> {
    #[derive(Default)]
    struct Bucket {
        sums: [(f64, f64, u32); 8],
        ai_count: u32,
        ai_ms: f64,
    }
    let mut scopes: BTreeMap<String, BTreeMap<i64, Bucket>> = BTreeMap::new();
    for r in rows {
        let t = r.minute_ms - r.minute_ms.rem_euclid(step);
        let b = scopes
            .entry(r.scope.clone())
            .or_default()
            .entry(t)
            .or_default();
        let measures = [
            r.cpu, r.mem, r.kbps, r.gpu, r.host_cpu, r.host_mem, r.net_rx, r.net_tx,
        ];
        for (slot, m) in b.sums.iter_mut().zip(measures) {
            if let Some(m) = m {
                slot.0 += m.mean;
                slot.1 = if slot.2 == 0 {
                    m.peak
                } else {
                    slot.1.max(m.peak)
                };
                slot.2 += 1;
            }
        }
        b.ai_count += r.ai_count;
        b.ai_ms += r.ai_ms;
    }
    scopes
        .into_iter()
        .map(|(scope, buckets)| UsageSeries {
            camera: (!scope.is_empty()).then_some(scope),
            points: buckets
                .into_iter()
                .map(|(t, b)| {
                    let v = |i: usize| {
                        let (sum, peak, n) = b.sums[i];
                        (n > 0).then(|| [sum / f64::from(n), peak])
                    };
                    UsagePoint {
                        t,
                        cpu: v(0),
                        mem: v(1),
                        kbps: v(2),
                        gpu: v(3),
                        host_cpu: v(4),
                        host_mem: v(5),
                        net_rx: v(6),
                        net_tx: v(7),
                        ai_count: b.ai_count,
                        ai_ms: b.ai_ms,
                    }
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam(id: &str) -> CameraId {
        CameraId::new(id).expect("id")
    }

    #[test]
    fn a_minute_gives_mean_and_peak() {
        let mut s = UsageSampler::default();
        let sample = |cpu: f64, kbps: f64| Sample {
            service_cpu: Some(cpu),
            host_cpu: Some(cpu / 4.0),
            net_rx: Some(kbps * 2.0),
            net_tx: Some(kbps / 10.0),
            kbps: HashMap::from([(cam("usage-garage"), kbps)]),
            ..Sample::default()
        };
        assert!(s.push(&sample(10.0, 1000.0), 60_000).is_none());
        assert!(s.push(&sample(30.0, 3000.0), 62_000).is_none());
        let rows = s.push(&sample(5.0, 500.0), 120_000).expect("minute ended");
        let server = rows.iter().find(|r| r.scope.is_empty()).expect("server");
        assert_eq!(server.minute_ms, 60_000);
        assert_eq!(
            server.cpu,
            Some(MeanPeak {
                mean: 20.0,
                peak: 30.0
            })
        );
        assert_eq!(
            server.kbps,
            Some(MeanPeak {
                mean: 2000.0,
                peak: 3000.0
            })
        );
        assert_eq!(
            server.net_rx,
            Some(MeanPeak {
                mean: 4000.0,
                peak: 6000.0
            })
        );
        assert_eq!(
            server.net_tx,
            Some(MeanPeak {
                mean: 200.0,
                peak: 300.0
            })
        );
        assert_eq!(server.mem, None);
        let garage = rows
            .iter()
            .find(|r| r.scope == "usage-garage")
            .expect("camera");
        assert_eq!(
            garage.kbps,
            Some(MeanPeak {
                mean: 2000.0,
                peak: 3000.0
            })
        );
        // No process registered: nothing used.
        assert_eq!(
            garage.cpu,
            Some(MeanPeak {
                mean: 0.0,
                peak: 0.0
            })
        );
    }

    #[test]
    fn minutes_are_grouped_into_steps() {
        let mp = |mean, peak| Some(MeanPeak { mean, peak });
        let row = |minute_ms, scope: &str, cpu| UsageMinute {
            minute_ms,
            scope: scope.into(),
            cpu,
            net_rx: cpu,
            ai_count: 1,
            ai_ms: 100.0,
            ..UsageMinute::default()
        };
        let series = group(
            vec![
                row(0, "", mp(10.0, 20.0)),
                row(60_000, "", mp(30.0, 50.0)),
                row(300_000, "", mp(5.0, 6.0)),
                row(0, "garage", None),
            ],
            300_000,
        );
        assert_eq!(series.len(), 2);
        assert_eq!(series[0].camera, None);
        assert_eq!(series[0].points.len(), 2);
        assert_eq!(series[0].points[0].cpu, Some([20.0, 50.0]));
        assert_eq!(series[0].points[0].net_rx, Some([20.0, 50.0]));
        assert_eq!(series[0].points[0].net_tx, None);
        assert_eq!(series[0].points[0].ai_count, 2);
        assert_eq!(series[1].camera.as_deref(), Some("garage"));
        assert_eq!(series[1].points[0].cpu, None);
    }
}
