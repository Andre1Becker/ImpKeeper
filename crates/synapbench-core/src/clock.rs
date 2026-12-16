use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Injected wall-clock source. Production code uses [`SystemClock`]; tests use
/// [`FixedClock`] or another deterministic implementation so timers, DST
/// transitions and quotas never depend on sleeping or the real clock.
pub trait Clock: Send + Sync {
    /// Seconds since the Unix epoch (UTC).
    fn now_unix_seconds(&self) -> i64;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix_seconds(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}

/// Deterministic clock for fixtures and tests.
#[derive(Debug)]
pub struct FixedClock {
    now: AtomicI64,
}

impl FixedClock {
    pub fn new(unix_seconds: i64) -> Self {
        Self {
            now: AtomicI64::new(unix_seconds),
        }
    }

    pub fn advance(&self, seconds: i64) {
        self.now.fetch_add(seconds, Ordering::SeqCst);
    }

    pub fn set(&self, unix_seconds: i64) {
        self.now.store(unix_seconds, Ordering::SeqCst);
    }
}

impl Clock for FixedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;
    use jiff::tz::TimeZone;

    #[test]
    fn fixed_clock_is_deterministic_and_injectable() {
        let clock = FixedClock::new(1_767_225_600);
        assert_eq!(clock.now_unix_seconds(), 1_767_225_600);
        clock.advance(60);
        assert_eq!(clock.now_unix_seconds(), 1_767_225_660);
        clock.set(0);
        assert_eq!(clock.now_unix_seconds(), 0);
    }

    fn berlin_offset(clock: &FixedClock) -> i32 {
        let zone = TimeZone::get("Europe/Berlin").expect("bundled tzdb");
        let timestamp =
            Timestamp::from_second(clock.now_unix_seconds()).expect("valid unix timestamp");
        timestamp.to_zoned_datetime(zone).offset().seconds()
    }

    #[test]
    fn dst_transitions_are_deterministic_with_injected_time() {
        // Europe/Berlin: 2026-03-29 02:00 CET -> 03:00 CEST (UTC+1 -> UTC+2)
        // and 2026-10-25 03:00 CEST -> 02:00 CET (UTC+2 -> UTC+1).
        let clock = FixedClock::new(1_774_742_400); // 2026-03-29T00:00:00Z
        let offset_before = berlin_offset(&clock);
        assert_eq!(offset_before, 3600);
        clock.advance(3 * 3600);
        let offset_after = berlin_offset(&clock);
        assert_eq!(offset_after, 7200);

        clock.set(1_792_886_400); // 2026-10-25T00:00:00Z
        let offset_before = berlin_offset(&clock);
        assert_eq!(offset_before, 7200);
        clock.advance(3 * 3600);
        let offset_after = berlin_offset(&clock);
        assert_eq!(offset_after, 3600);
    }
}
