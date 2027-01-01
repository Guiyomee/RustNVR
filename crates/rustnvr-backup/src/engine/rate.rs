//! The highest upload rate of a job: a token bucket.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A token bucket of one second of rate: bursts are short, the average is
/// the rate.
#[derive(Debug)]
pub struct RateLimit {
    bytes_per_sec: Option<u64>,
    /// Tokens (may go below zero: a debt to wait for) and when counted.
    bucket: Mutex<(f64, Instant)>,
}

impl RateLimit {
    /// At most `bytes_per_sec` (`None`: no limit).
    pub fn new(bytes_per_sec: Option<u64>) -> Self {
        let full = bytes_per_sec.map_or(0.0, |r| r as f64);
        Self {
            bytes_per_sec: bytes_per_sec.filter(|r| *r > 0),
            bucket: Mutex::new((full, Instant::now())),
        }
    }

    /// Takes `n` bytes; returns how long to wait before sending them.
    pub fn wait_for(&self, n: u64) -> Duration {
        let Some(rate) = self.bytes_per_sec else {
            return Duration::ZERO;
        };
        let rate = rate as f64;
        let mut b = self.bucket.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let refill = now.duration_since(b.1).as_secs_f64() * rate;
        b.0 = (b.0 + refill).min(rate) - n as f64;
        b.1 = now;
        if b.0 >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(-b.0 / rate)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_waits() {
        let r = RateLimit::new(Some(1_000));
        assert!(r.wait_for(1_000) < Duration::from_millis(50));
        let w = r.wait_for(1_000);
        assert!(
            w > Duration::from_millis(900) && w < Duration::from_millis(1_050),
            "{w:?}"
        );
        let none = RateLimit::new(None);
        assert_eq!(none.wait_for(u64::MAX / 2), Duration::ZERO);
    }
}
