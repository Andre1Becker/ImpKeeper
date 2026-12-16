use std::sync::Mutex;

use synapbench_core::clock::Clock;
use synapbench_core::ids::RandomSource;

/// Bounded exponential backoff with deterministic jitter driven by an
/// injected randomness source. No wall-clock sleep is performed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffPolicy {
    pub base_ms: u64,
    pub max_ms: u64,
    pub max_attempts: u32,
    pub jitter_divisor: u64,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            base_ms: 1_000,
            max_ms: 60_000,
            max_attempts: 5,
            jitter_divisor: 4,
        }
    }
}

impl BackoffPolicy {
    pub fn delay_ms(&self, attempt: u32, random: &mut dyn RandomSource) -> Option<u64> {
        if attempt >= self.max_attempts {
            return None;
        }
        let exponential = self
            .base_ms
            .saturating_mul(1u64.checked_shl(attempt).unwrap_or(u64::MAX));
        let capped = exponential.min(self.max_ms);
        let jitter_span = capped.checked_div(self.jitter_divisor).unwrap_or(0);
        let jitter = if jitter_span > 0 {
            let mut bytes = [0u8; 8];
            if random.fill(&mut bytes).is_err() {
                0
            } else {
                u64::from_le_bytes(bytes) % (jitter_span + 1)
            }
        } else {
            0
        };
        Some(capped.saturating_add(jitter).min(self.max_ms))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakerState {
    Closed,
    Open { until: i64 },
    HalfOpen,
}

/// Temporary circuit breaker for transient provider failures. Persistent
/// faults (auth, invalid request, quota) are not counted as transient.
pub struct CircuitBreaker {
    state: Mutex<BreakerState>,
    failure_threshold: u32,
    consecutive_failures: Mutex<u32>,
    open_duration_s: i64,
    clock: std::sync::Arc<dyn Clock>,
}

impl CircuitBreaker {
    pub fn new(
        failure_threshold: u32,
        open_duration_s: i64,
        clock: std::sync::Arc<dyn Clock>,
    ) -> Self {
        Self {
            state: Mutex::new(BreakerState::Closed),
            failure_threshold: failure_threshold.max(1),
            consecutive_failures: Mutex::new(0),
            open_duration_s,
            clock,
        }
    }

    pub fn state(&self) -> BreakerState {
        let now = self.clock.now_unix_seconds();
        let mut state = self.state.lock().expect("breaker lock");
        if let BreakerState::Open { until } = *state
            && now >= until
        {
            *state = BreakerState::HalfOpen;
        }
        *state
    }

    pub fn allow(&self) -> bool {
        matches!(self.state(), BreakerState::Closed | BreakerState::HalfOpen)
    }

    pub fn record_success(&self) {
        *self.consecutive_failures.lock().expect("breaker counter") = 0;
        *self.state.lock().expect("breaker lock") = BreakerState::Closed;
    }

    pub fn record_failure(&self, transient: bool) {
        if !transient {
            return;
        }
        let mut failures = self.consecutive_failures.lock().expect("breaker counter");
        *failures += 1;
        if *failures >= self.failure_threshold {
            let until = self
                .clock
                .now_unix_seconds()
                .saturating_add(self.open_duration_s);
            *self.state.lock().expect("breaker lock") = BreakerState::Open { until };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use synapbench_core::clock::FixedClock;
    use synapbench_core::ids::DeterministicRandom;

    #[test]
    fn backoff_is_bounded_deterministic_and_stops_at_max_attempts() {
        let policy = BackoffPolicy::default();
        let mut a = DeterministicRandom::new(99);
        let mut b = DeterministicRandom::new(99);
        let mut delays = Vec::new();
        for attempt in 0..policy.max_attempts {
            let delay_a = policy.delay_ms(attempt, &mut a).unwrap();
            let delay_b = policy.delay_ms(attempt, &mut b).unwrap();
            assert_eq!(delay_a, delay_b);
            assert!(delay_a <= policy.max_ms);
            delays.push(delay_a);
        }
        assert_eq!(delays.len(), 5);
        assert!(
            policy
                .delay_ms(policy.max_attempts, &mut DeterministicRandom::new(1))
                .is_none()
        );
        assert!(delays.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn circuit_breaker_opens_after_threshold_and_recovers_with_fake_clock() {
        let clock = Arc::new(FixedClock::new(1_000));
        let breaker = CircuitBreaker::new(3, 30, clock.clone());
        assert!(breaker.allow());
        breaker.record_failure(true);
        breaker.record_failure(true);
        assert!(breaker.allow());
        // Persistent faults do not trip the breaker.
        breaker.record_failure(false);
        breaker.record_failure(false);
        breaker.record_failure(false);
        breaker.record_failure(true);
        assert_eq!(breaker.state(), BreakerState::Open { until: 1_030 });
        assert!(!breaker.allow());

        clock.advance(29);
        assert!(!breaker.allow());
        clock.advance(1);
        assert_eq!(breaker.state(), BreakerState::HalfOpen);
        assert!(breaker.allow());
        breaker.record_success();
        assert_eq!(breaker.state(), BreakerState::Closed);
        assert!(breaker.allow());
    }
}
