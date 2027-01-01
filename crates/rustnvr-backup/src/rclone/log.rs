//! What `rclone rcd` writes (retries, limits of the service, statistics),
//! kept in memory for the « Activité » tab.

use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Mutex;

/// Lines kept.
pub const KEPT: usize = 200;
/// Longest line kept (characters).
const LONGEST: usize = 300;
/// A line holding one of these may carry a secret: not shown.
const SECRET_WORDS: [&str; 6] = [
    "token",
    "password",
    "secret",
    "bearer",
    "authorization",
    "pass=",
];

/// A line of rclone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LogLine {
    /// Increasing number.
    pub seq: u64,
    /// When RustNVR read it.
    pub at_ms: i64,
    /// `ERROR`, `NOTICE`, `INFO`… as rclone says.
    pub level: String,
    /// What rclone says (without its date).
    pub text: String,
}

/// The last lines of rclone. Numbers start at the creation time (ms): a
/// restarted RustNVR gives higher ones.
pub struct Log {
    state: Mutex<(u64, VecDeque<LogLine>)>,
}

impl Default for Log {
    fn default() -> Self {
        let start = u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or(0);
        Self {
            state: Mutex::new((start, VecDeque::new())),
        }
    }
}

/// `2027/01/01 14:05:00 NOTICE: text` → (`NOTICE`, `text`), masked when it
/// may hold a secret, shortened; `None` for an empty line.
pub(crate) fn clean(line: &str) -> Option<(String, String)> {
    let mut rest = line.trim();
    // The date and the time.
    for _ in 0..2 {
        let (head, tail) = rest.split_once(' ').unwrap_or((rest, ""));
        if head
            .chars()
            .all(|c| c.is_ascii_digit() || "/:.".contains(c))
            && !head.is_empty()
        {
            rest = tail.trim_start();
        }
    }
    let (level, text) = match rest.split_once(':') {
        Some((l, t))
            if !l.trim().is_empty() && l.trim().chars().all(|c| c.is_ascii_uppercase()) =>
        {
            (l.trim().to_owned(), t.trim())
        }
        _ => (String::new(), rest),
    };
    if text.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    let text = if SECRET_WORDS.iter().any(|w| lower.contains(w)) {
        "(message masqué : il peut contenir un secret)".to_owned()
    } else if text.chars().count() > LONGEST {
        let mut t: String = text.chars().take(LONGEST).collect();
        t.push('…');
        t
    } else {
        text.to_owned()
    };
    Some((level, text))
}

impl Log {
    fn lock(&self) -> std::sync::MutexGuard<'_, (u64, VecDeque<LogLine>)> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Adds a raw line of rclone.
    pub fn push(&self, raw: &str) {
        let Some((level, text)) = clean(raw) else {
            return;
        };
        let mut s = self.lock();
        s.0 += 1;
        let line = LogLine {
            seq: s.0,
            at_ms: jiff::Timestamp::now().as_millisecond(),
            level,
            text,
        };
        s.1.push_back(line);
        while s.1.len() > KEPT {
            s.1.pop_front();
        }
    }

    /// Lines after `since` (all of them when `since` is beyond the last:
    /// RustNVR restarted), and the number of the last.
    pub fn since(&self, since: u64) -> (Vec<LogLine>, u64) {
        let s = self.lock();
        let since = if since > s.0 { 0 } else { since };
        (s.1.iter().filter(|l| l.seq > since).cloned().collect(), s.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_the_lines_of_rclone() {
        assert_eq!(
            clean("2027/01/01 14:05:00 NOTICE: gdrive: rate limit exceeded, sleeping 8s"),
            Some((
                "NOTICE".into(),
                "gdrive: rate limit exceeded, sleeping 8s".into()
            ))
        );
        assert_eq!(
            clean("2027/01/01 14:05:00 INFO  :    12 MiB / 40 MiB, 30%, 2.4 MiB/s, ETA 11s"),
            Some((
                "INFO".into(),
                "12 MiB / 40 MiB, 30%, 2.4 MiB/s, ETA 11s".into()
            ))
        );
        assert_eq!(clean("   "), None);
        let masked = clean("2027/01/01 14:05:00 ERROR : refresh token expired: abc").expect("test");
        assert!(!masked.1.contains("abc"));
        assert_eq!(
            clean(&"x".repeat(400)).expect("test").1.chars().count(),
            LONGEST + 1
        );
    }

    #[test]
    fn keeps_the_last_lines() {
        let log = Log::default();
        for i in 0..KEPT + 5 {
            log.push(&format!("NOTICE: ligne {i}"));
        }
        let (all, last) = log.since(0);
        assert_eq!(all.len(), KEPT);
        assert_eq!(all[0].seq + KEPT as u64 - 1, last);
        assert_eq!(log.since(last - 1).0.len(), 1);
        assert_eq!(log.since(last + 3).0.len(), KEPT);
    }
}
