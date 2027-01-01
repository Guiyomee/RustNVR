//! The time window of a scheduled job (local time).

use jiff::{ToSpan as _, ZonedDateTime as Zoned};
pub use rustnvr_core::config::BackupSchedule;

/// Hours looked at to find a window (a little over a week).
const HORIZON_HOURS: u32 = 24 * 8;

fn weekday(t: &Zoned) -> u8 {
    u8::try_from(t.weekday().to_monday_one_offset()).unwrap_or(1)
}

/// Whether `now` is in the window of `s`.
pub fn in_window(s: &BackupSchedule, now: &Zoned) -> bool {
    let hour = u8::try_from(now.hour()).unwrap_or(0);
    let today = weekday(now);
    let yesterday = if today == 1 { 7 } else { today - 1 };
    if s.start_hour == s.end_hour {
        s.days.contains(&today)
    } else if s.start_hour < s.end_hour {
        s.days.contains(&today) && hour >= s.start_hour && hour < s.end_hour
    } else {
        (hour >= s.start_hour && s.days.contains(&today))
            || (hour < s.end_hour && s.days.contains(&yesterday))
    }
}

fn hour_of(now: &Zoned) -> Option<Zoned> {
    now.with()
        .minute(0)
        .second(0)
        .subsec_nanosecond(0)
        .build()
        .ok()
}

/// When the next window starts after `now`.
pub fn next_window_start(s: &BackupSchedule, now: &Zoned) -> Option<Zoned> {
    let mut t = hour_of(now)?;
    for _ in 0..HORIZON_HOURS {
        let previous = t.clone();
        t = t.checked_add(1.hour()).ok()?;
        if in_window(s, &t) && !in_window(s, &previous) {
            return Some(t);
        }
    }
    None
}

/// When the window `now` is in started (`None`: not in a window).
pub fn window_start(s: &BackupSchedule, now: &Zoned) -> Option<Zoned> {
    if !in_window(s, now) {
        return None;
    }
    let mut t = hour_of(now)?;
    for _ in 0..HORIZON_HOURS {
        let previous = t.checked_sub(1.hour()).ok()?;
        if !in_window(s, &previous) {
            break;
        }
        t = previous;
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: i8, hour: i8) -> jiff::ZonedDateTime {
        // 2026-12-28 is a Monday.
        jiff::civil::date(2026, 12, 28 + day - 1)
            .at(hour, 30, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .expect("zoned")
    }

    #[test]
    fn window_same_day() {
        let s = BackupSchedule {
            days: vec![1, 3],
            start_hour: 1,
            end_hour: 6,
        };
        assert!(in_window(&s, &at(1, 1)));
        assert!(in_window(&s, &at(3, 5)));
        assert!(!in_window(&s, &at(1, 6)));
        assert!(!in_window(&s, &at(2, 3)));
    }

    #[test]
    fn window_across_midnight() {
        let all = BackupSchedule {
            days: (1..=7).collect(),
            start_hour: 22,
            end_hour: 6,
        };
        assert!(in_window(&all, &at(1, 23)));
        assert!(in_window(&all, &at(2, 3)));
        assert!(!in_window(&all, &at(2, 12)));
        // Monday night only: Tuesday 3 h is in, Monday 3 h is not.
        let monday = BackupSchedule {
            days: vec![1],
            start_hour: 22,
            end_hour: 6,
        };
        assert!(in_window(&monday, &at(2, 3)));
        assert!(!in_window(&monday, &at(1, 3)));
        // Same start and end: the whole day.
        let day = BackupSchedule {
            days: vec![1],
            start_hour: 0,
            end_hour: 0,
        };
        assert!(in_window(&day, &at(1, 0)) && in_window(&day, &at(1, 23)));
        assert!(!in_window(&day, &at(2, 0)));
    }

    #[test]
    fn next_start() {
        let s = BackupSchedule {
            days: vec![3],
            start_hour: 2,
            end_hour: 4,
        };
        let next = next_window_start(&s, &at(1, 12)).expect("next");
        assert_eq!((next.day(), next.hour(), next.minute()), (30, 2, 0));
        let none = BackupSchedule {
            days: vec![],
            start_hour: 2,
            end_hour: 4,
        };
        assert!(next_window_start(&none, &at(1, 12)).is_none());
    }
}
