use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum RandomError {
    #[error("failed to read system randomness: {0}")]
    Io(#[from] std::io::Error),
}

/// Injected identifier source. Tests use [`DeterministicIds`]; production uses
/// system identifiers with a caller-selected prefix.
pub trait IdGenerator: Send {
    fn next_id(&mut self, prefix: &str) -> String;
}

#[derive(Debug, Default)]
pub struct DeterministicIds {
    counter: u64,
}

impl DeterministicIds {
    pub fn new() -> Self {
        Self::default()
    }
}

impl IdGenerator for DeterministicIds {
    fn next_id(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}-{:06}", self.counter)
    }
}

/// Injected randomness source for keys, jitter and nonces.
pub trait RandomSource: Send {
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), RandomError>;
}

/// Deterministic xorshift64 generator for fixtures. Never use for production
/// secrets or keys.
#[derive(Debug, Clone)]
pub struct DeterministicRandom {
    state: u64,
}

impl DeterministicRandom {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }
}

impl RandomSource for DeterministicRandom {
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), RandomError> {
        for chunk in buf.chunks_mut(8) {
            let mut x = self.state;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.state = x;
            let bytes = x.wrapping_mul(0x2545_F491_4F6C_DD1D).to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
        Ok(())
    }
}

/// Linux system randomness backed by `/dev/urandom`.
#[derive(Debug, Default)]
pub struct SystemRandom;

static URANDOM_COUNTER: AtomicU64 = AtomicU64::new(0);

impl RandomSource for SystemRandom {
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), RandomError> {
        let mut file = File::open("/dev/urandom")?;
        file.read_exact(buf)?;
        // Keep the counter referenced so future platform fallbacks can mix it.
        let _ = URANDOM_COUNTER.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_ids_and_random_are_reproducible() {
        let mut ids = DeterministicIds::new();
        assert_eq!(ids.next_id("task"), "task-000001");
        assert_eq!(ids.next_id("task"), "task-000002");

        let mut a = DeterministicRandom::new(42);
        let mut b = DeterministicRandom::new(42);
        let mut buf_a = [0u8; 32];
        let mut buf_b = [0u8; 32];
        a.fill(&mut buf_a).expect("deterministic fill");
        b.fill(&mut buf_b).expect("deterministic fill");
        assert_eq!(buf_a, buf_b);
        assert_ne!(buf_a, [0u8; 32]);
    }
}
