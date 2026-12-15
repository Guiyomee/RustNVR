//! Time-lapse rules of a camera (`timelapses` of its detection settings):
//! besides the daily time-lapse, up to [`MAX_RULES`] videos made from the
//! recordings, each in a style of its own — pictures at a set interval
//! between two hours, one picture at the same time each day, or only the
//! moments with an event, or the whole day — gathered into a video per day,
//! week, month, quarter, half-year or year. The application makes them
//! (`rustnvr-app`, `timelapse_rules`).

use serde::{Deserialize, Serialize};

/// Most rules per camera.
pub const MAX_RULES: usize = 4;
/// Heights offered for the videos (0: the camera's own).
pub const HEIGHTS: [u32; 5] = [360, 480, 720, 1080, 0];
/// Longest interval between two pictures: a day.
pub const MAX_EVERY_S: u32 = 86_400;
/// Longest a video is kept: ten years.
pub const MAX_KEEP_DAYS: u32 = 3_650;
/// Pictures per second of the videos, at most.
pub const MAX_FPS: u32 = 60;
/// Id of the time-lapses made once on demand, with settings of their own
/// (not a rule of the camera; kept 30 days).
pub const ON_DEMAND_ID: &str = "demande";

/// What a rule takes from the recordings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelapseStyle {
    /// One picture every `every_s` seconds between `from_min` and `to_min`.
    #[default]
    Interval,
    /// One picture a day at `at_min` (seasons, building works).
    SameTime,
    /// The moments with a detection event, between `from_min` and
    /// `to_min`, one picture every `every_s` seconds.
    Action,
    /// The whole day, midnight to midnight, one picture every `every_s`
    /// seconds (like the daily time-lapse, with settings of its own).
    FullDay,
}

/// What one video of a rule covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelapsePeriod {
    /// A day (named `YYYY-MM-DD`).
    #[default]
    Day,
    /// A week, Monday to Sunday (`YYYY-Www`, ISO week).
    Week,
    /// A month (`YYYY-MM`).
    Month,
    /// Three months from January, April, July or October (`YYYY-Qn`).
    Quarter,
    /// Six months from January or July (`YYYY-Hn`).
    HalfYear,
    /// A year (`YYYY`).
    Year,
}

impl TimelapsePeriod {
    /// Every period, shortest first.
    pub const ALL: [Self; 6] = [
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::HalfYear,
        Self::Year,
    ];
}

/// A time-lapse of a camera, made every night from its recordings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimelapseRule {
    /// Name of its folder and of its address: `[a-z0-9_-]`, 1 to 32.
    pub id: String,
    /// Name shown in the interface.
    pub name: String,
    /// What it takes from the recordings.
    #[serde(default)]
    pub style: TimelapseStyle,
    /// Start of the hours kept, minutes after midnight (`Interval`,
    /// `Action`; not used by `FullDay`). Equal to `to_min`: the whole day;
    /// after it: the hours
    /// run past midnight (21:00 → 07:00 belongs to the day it starts).
    #[serde(default)]
    pub from_min: u16,
    /// End of the hours kept, minutes after midnight.
    #[serde(default)]
    pub to_min: u16,
    /// One picture every this many seconds (`Interval`, `Action`,
    /// `FullDay`). Only the
    /// key frames are decoded: pictures are never closer than the camera's
    /// key frames (often 2 to 4 s).
    #[serde(default = "default_every_s")]
    pub every_s: u32,
    /// Time of the picture, minutes after midnight (`SameTime`).
    #[serde(default = "default_at_min")]
    pub at_min: u16,
    /// What one video covers.
    #[serde(default)]
    pub period: TimelapsePeriod,
    /// Videos are kept this many days after their period ends.
    #[serde(default = "default_keep_days")]
    pub keep_days: u32,
    /// Height of the pictures, one of [`HEIGHTS`].
    #[serde(default = "default_height")]
    pub height: u32,
    /// Pictures per second of the video.
    #[serde(default = "default_fps")]
    pub fps: u32,
}

fn default_every_s() -> u32 {
    60
}
fn default_at_min() -> u16 {
    12 * 60
}
fn default_keep_days() -> u32 {
    30
}
fn default_height() -> u32 {
    720
}
fn default_fps() -> u32 {
    30
}

impl Default for TimelapseRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            style: TimelapseStyle::Interval,
            from_min: 0,
            to_min: 0,
            every_s: default_every_s(),
            at_min: default_at_min(),
            period: TimelapsePeriod::Day,
            keep_days: default_keep_days(),
            height: default_height(),
            fps: default_fps(),
        }
    }
}

/// Whether `id` can name a rule (folder and address).
pub fn valid_rule_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

impl TimelapseRule {
    /// The hours kept, minutes after the start of the day: `(start, end)`,
    /// `end` past 1440 when they run past midnight, a whole day when the two
    /// hours are equal.
    pub fn window_min(&self) -> (u32, u32) {
        let (from, to) = (u32::from(self.from_min), u32::from(self.to_min));
        match self.style {
            TimelapseStyle::SameTime => {
                let at = u32::from(self.at_min);
                (at, at + 15)
            }
            TimelapseStyle::FullDay => (0, 1440),
            _ if to > from => (from, to),
            _ => (from, to + 1440),
        }
    }

    /// Pictures a day, about (every picture found: a camera recording only
    /// on motion gives fewer; `Action` gives as many as it has events).
    pub fn pictures_a_day(&self) -> u32 {
        match self.style {
            TimelapseStyle::SameTime => 1,
            _ => {
                let (from, to) = self.window_min();
                ((to - from) * 60 / self.every_s.max(1)).max(1)
            }
        }
    }

    /// Every problem of the rule (French; empty when valid).
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        let n = &self.name;
        if !valid_rule_id(&self.id) {
            p.push(format!(
                "time-lapse {n:?} : identifiant de 1 à 32 caractères a-z, 0-9, - ou _"
            ));
        }
        if self.name.trim().is_empty() || self.name.len() > 64 {
            p.push("chaque time-lapse doit avoir un nom (64 caractères au plus)".to_owned());
        }
        if [self.from_min, self.to_min, self.at_min]
            .iter()
            .any(|m| *m >= 1440)
        {
            p.push(format!("time-lapse {n:?} : heure invalide"));
        }
        if !(1..=MAX_EVERY_S).contains(&self.every_s) {
            p.push(format!(
                "time-lapse {n:?} : une image toutes les 1 s à 24 h"
            ));
        }
        if self.style == TimelapseStyle::SameTime && self.period == TimelapsePeriod::Day {
            p.push(format!(
                "time-lapse {n:?} : une image par jour se rassemble par semaine, mois ou année"
            ));
        }
        if !(1..=MAX_KEEP_DAYS).contains(&self.keep_days) {
            p.push(format!(
                "time-lapse {n:?} : gardé de 1 à {MAX_KEEP_DAYS} jours"
            ));
        }
        if !HEIGHTS.contains(&self.height) {
            p.push(format!(
                "time-lapse {n:?} : hauteur 360, 480, 720, 1080 ou 0 (celle de la caméra)"
            ));
        }
        if !(1..=MAX_FPS).contains(&self.fps) {
            p.push(format!(
                "time-lapse {n:?} : de 1 à {MAX_FPS} images par seconde"
            ));
        }
        p
    }
}

/// Every problem of the rules of a camera.
pub fn problems(rules: &[TimelapseRule]) -> Vec<String> {
    let mut p: Vec<String> = rules.iter().flat_map(TimelapseRule::problems).collect();
    if rules.len() > MAX_RULES {
        p.push(format!("{MAX_RULES} time-lapses au maximum par caméra"));
    }
    let mut ids: Vec<&str> = rules.iter().map(|r| r.id.as_str()).collect();
    ids.sort_unstable();
    if ids.windows(2).any(|w| w[0] == w[1]) {
        p.push("deux time-lapses portent le même identifiant".to_owned());
    }
    if ids.contains(&ON_DEMAND_ID) {
        p.push(format!(
            "l'identifiant {ON_DEMAND_ID:?} est réservé aux time-lapses à la demande"
        ));
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(style: TimelapseStyle, from: u16, to: u16, every: u32) -> TimelapseRule {
        TimelapseRule {
            id: "nuit".into(),
            name: "Nuit".into(),
            style,
            from_min: from,
            to_min: to,
            every_s: every,
            ..TimelapseRule::default()
        }
    }

    #[test]
    fn windows_and_pictures() {
        // 08:00 → 18:00, one picture every 2 minutes.
        let day = rule(TimelapseStyle::Interval, 480, 1080, 120);
        assert_eq!(day.window_min(), (480, 1080));
        assert_eq!(day.pictures_a_day(), 300);
        // 21:00 → 07:00: past midnight.
        let night = rule(TimelapseStyle::Interval, 1260, 420, 60);
        assert_eq!(night.window_min(), (1260, 1860));
        assert_eq!(night.pictures_a_day(), 600);
        // Equal hours: the whole day.
        assert_eq!(
            rule(TimelapseStyle::Action, 0, 0, 60).window_min(),
            (0, 1440)
        );
        let noon = TimelapseRule {
            style: TimelapseStyle::SameTime,
            at_min: 720,
            ..rule(TimelapseStyle::SameTime, 0, 0, 60)
        };
        assert_eq!(noon.window_min(), (720, 735));
        assert_eq!(noon.pictures_a_day(), 1);
        // The whole day, whatever the hours left from another style.
        let full = rule(TimelapseStyle::FullDay, 480, 1080, 60);
        assert_eq!(full.window_min(), (0, 1440));
        assert_eq!(full.pictures_a_day(), 1440);
    }

    #[test]
    fn checks_the_rules() {
        let good = rule(TimelapseStyle::Interval, 1260, 420, 120);
        assert!(problems(std::slice::from_ref(&good)).is_empty());
        for bad in [
            TimelapseRule {
                id: "Nuit!".into(),
                ..good.clone()
            },
            TimelapseRule {
                name: " ".into(),
                ..good.clone()
            },
            TimelapseRule {
                to_min: 1440,
                ..good.clone()
            },
            TimelapseRule {
                every_s: 0,
                ..good.clone()
            },
            TimelapseRule {
                style: TimelapseStyle::SameTime,
                period: TimelapsePeriod::Day,
                ..good.clone()
            },
            TimelapseRule {
                keep_days: 0,
                ..good.clone()
            },
            TimelapseRule {
                height: 600,
                ..good.clone()
            },
            TimelapseRule {
                fps: 0,
                ..good.clone()
            },
        ] {
            assert_eq!(problems(std::slice::from_ref(&bad)).len(), 1, "{bad:?}");
        }
        assert!(
            !problems(&[good.clone(), good.clone()]).is_empty(),
            "same id"
        );
        let reserved = TimelapseRule {
            id: ON_DEMAND_ID.into(),
            ..good.clone()
        };
        assert!(!problems(&[reserved]).is_empty(), "reserved id");
        let many: Vec<TimelapseRule> = (0..5)
            .map(|i| TimelapseRule {
                id: format!("r{i}"),
                ..good.clone()
            })
            .collect();
        assert!(!problems(&many).is_empty());
        // Read with its defaults.
        let read: TimelapseRule = toml::from_str(
            "id = 'a'
name = 'A'
style = 'action'",
        )
        .expect("toml");
        assert_eq!(read.every_s, 60);
        assert_eq!(read.keep_days, 30);
        assert_eq!(read.period, TimelapsePeriod::Day);
        let read: TimelapseRule = toml::from_str(
            "id = 'b'
name = 'B'
style = 'full_day'
period = 'half_year'",
        )
        .expect("toml");
        assert_eq!(read.style, TimelapseStyle::FullDay);
        assert_eq!(read.period, TimelapsePeriod::HalfYear);
    }
}
