//! Process-wide bounded worker pool shared across tool dispatches and
//! workflows. A lease is required before a supervised worker process starts;
//! queued jobs observe cancellation, an injected-clock deadline and pool close
//! without spawning. Leases always release, including on panic unwind.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use impkeeper_core::clock::Clock;
use serde::Serialize;

use crate::{ProcessSpec, WorkerOutcome, WorkerProcessRun, deadline_expired, run_process_worker};

pub const POOL_CONTRACT_VERSION: u32 = 2;
pub const MAX_POOL_WORKERS: usize = 4;
pub const MAX_POOL_QUEUE: usize = 16;
const POOL_POLL_INTERVAL: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolLimits {
    pub max_workers: usize,
    pub max_queue: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolError {
    InvalidLimits,
}

impl PoolError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidLimits => "invalid_limits",
        }
    }
}

impl std::fmt::Display for PoolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.code())
    }
}

impl std::error::Error for PoolError {}

/// Fixed outcome labels of one pooled dispatch attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolOutcome {
    /// Worker completed with a bounded payload.
    Ready,
    /// Worker failed to start, exited non-zero or broke the handshake.
    Unavailable,
    /// Worker exceeded its CPU or address-space limit.
    ResourceLimitExceeded,
    /// Worker timed out after acquiring a lease.
    TimedOut,
    /// Worker was cancelled after acquiring a lease.
    Cancelled,
    /// Deadline expired (or a deadline lacked a trusted clock) before a lease;
    /// no worker spawned.
    QueueTimeout,
    /// Cancellation was observed before a lease; no worker spawned.
    QueueCancelled,
    /// Queue capacity was reached; no worker spawned.
    Saturated,
    /// Pool was closed; no worker spawned.
    Closed,
    /// Tool label failed validation; no worker spawned.
    InvalidJob,
}

/// One pooled job. Model or tool text never supplies limits or paths; the
/// trusted caller supplies the label and the sandboxed `ProcessSpec`.
pub struct PoolJob<'a> {
    pub tool: String,
    pub spec: ProcessSpec,
    pub deadline: Option<i64>,
    pub clock: Option<&'a dyn Clock>,
    pub cancelled: Box<dyn Fn() -> bool + Send + 'a>,
    /// Fixture hook invoked once when the job has to wait in the queue.
    pub on_queued: Option<Box<dyn FnMut() + Send + 'a>>,
}

impl<'a> PoolJob<'a> {
    pub fn new(
        tool: impl Into<String>,
        spec: ProcessSpec,
        clock: Option<&'a dyn Clock>,
        deadline: Option<i64>,
    ) -> Self {
        Self {
            tool: tool.into(),
            spec,
            deadline,
            clock,
            cancelled: Box::new(|| false),
            on_queued: None,
        }
    }

    pub fn with_cancel(mut self, cancelled: impl Fn() -> bool + Send + 'a) -> Self {
        self.cancelled = Box::new(cancelled);
        self
    }

    pub fn with_on_queued(mut self, hook: impl FnMut() + Send + 'a) -> Self {
        self.on_queued = Some(Box::new(hook));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PooledRun {
    pub outcome: PoolOutcome,
    pub tool: String,
    /// True when the job entered the queue before acquiring a lease.
    pub queued: bool,
    /// True when a lease was granted and a worker execution was attempted.
    pub spawned: bool,
    pub worker_started: bool,
    pub worker_stopped: bool,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PoolSnapshot {
    pub contract_version: u32,
    pub max_workers: usize,
    pub max_queue: usize,
    pub closed: bool,
    pub active: usize,
    pub queued: usize,
    pub peak_in_flight: usize,
    pub peak_queued: usize,
    pub spawned: u64,
    pub completed: u64,
    pub unavailable: u64,
    pub resource_limit_exceeded: u64,
    pub timed_out: u64,
    pub cancelled: u64,
    pub queue_timeout: u64,
    pub queue_cancelled: u64,
    pub saturated: u64,
    pub closed_rejected: u64,
    pub invalid_jobs: u64,
    pub per_tool: BTreeMap<String, u64>,
}

impl PoolSnapshot {
    pub fn events(&self) -> Vec<&'static str> {
        let mut events = Vec::new();
        if self.saturated > 0 {
            events.push("pool_saturated");
        }
        if self.closed_rejected > 0 {
            events.push("pool_closed");
        }
        if self.queue_timeout > 0 {
            events.push("pool_queue_timeout");
        }
        if self.queue_cancelled > 0 {
            events.push("pool_queue_cancelled");
        }
        if self.completed > 0 {
            events.push("worker_completed");
        }
        if self.cancelled > 0 {
            events.push("worker_cancelled");
        }
        if self.timed_out > 0 {
            events.push("worker_timed_out");
        }
        if self.unavailable > 0 {
            events.push("worker_unavailable");
        }
        if self.resource_limit_exceeded > 0 {
            events.push("worker_resource_limit_exceeded");
        }
        if self.invalid_jobs > 0 {
            events.push("pool_invalid_job");
        }
        events
    }
}

#[derive(Default)]
struct PoolState {
    closed: bool,
    active: usize,
    queued: usize,
    next_ticket: u64,
    live_tickets: BTreeSet<u64>,
    peak_in_flight: usize,
    peak_queued: usize,
    spawned: u64,
    completed: u64,
    unavailable: u64,
    resource_limit_exceeded: u64,
    timed_out: u64,
    cancelled: u64,
    queue_timeout: u64,
    queue_cancelled: u64,
    saturated: u64,
    closed_rejected: u64,
    invalid_jobs: u64,
    per_tool: BTreeMap<String, u64>,
}

pub struct WorkerPool {
    limits: PoolLimits,
    state: Mutex<PoolState>,
    available: Condvar,
}

struct Lease<'a> {
    pool: &'a WorkerPool,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut state = self.pool.lock_state();
        state.active = state.active.saturating_sub(1);
        self.pool.available.notify_all();
    }
}

/// RAII queue slot: decrements `queued` and advances the FIFO head when the
/// job leaves the queue, including on panic unwind while a caller-supplied
/// cancellation or clock closure is evaluated outside the pool lock.
struct QueueSlot<'a> {
    pool: &'a WorkerPool,
    armed: bool,
    ticket: u64,
}

impl<'a> QueueSlot<'a> {
    fn new(pool: &'a WorkerPool) -> Self {
        Self {
            pool,
            armed: false,
            ticket: 0,
        }
    }

    fn arm(&mut self, ticket: u64) {
        self.armed = true;
        self.ticket = ticket;
    }

    fn disarm(&mut self, state: &mut PoolState) -> bool {
        if !self.armed {
            return false;
        }
        self.armed = false;
        state.queued = state.queued.saturating_sub(1);
        state.live_tickets.remove(&self.ticket);
        true
    }
}

impl Drop for QueueSlot<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut state = self.pool.lock_state();
            self.armed = false;
            state.queued = state.queued.saturating_sub(1);
            state.live_tickets.remove(&self.ticket);
            self.pool.available.notify_all();
        }
    }
}

enum Admission {
    Granted,
    QueueTimeout,
    QueueCancelled,
    Saturated,
    Closed,
}

fn valid_tool_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 64
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
}

impl WorkerPool {
    pub fn new(limits: PoolLimits) -> Result<Self, PoolError> {
        if limits.max_workers == 0
            || limits.max_workers > MAX_POOL_WORKERS
            || limits.max_queue > MAX_POOL_QUEUE
        {
            return Err(PoolError::InvalidLimits);
        }
        Ok(Self {
            limits,
            state: Mutex::new(PoolState::default()),
            available: Condvar::new(),
        })
    }

    pub fn limits(&self) -> PoolLimits {
        self.limits
    }

    fn lock_state(&self) -> MutexGuard<'_, PoolState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Refuse new submissions and wake queued waiters. Jobs already holding a
    /// lease run to their own completion, timeout or cancellation.
    pub fn close(&self) {
        let mut state = self.lock_state();
        state.closed = true;
        self.available.notify_all();
    }

    pub fn snapshot(&self) -> PoolSnapshot {
        let state = self.lock_state();
        PoolSnapshot {
            contract_version: POOL_CONTRACT_VERSION,
            max_workers: self.limits.max_workers,
            max_queue: self.limits.max_queue,
            closed: state.closed,
            active: state.active,
            queued: state.queued,
            peak_in_flight: state.peak_in_flight,
            peak_queued: state.peak_queued,
            spawned: state.spawned,
            completed: state.completed,
            unavailable: state.unavailable,
            resource_limit_exceeded: state.resource_limit_exceeded,
            timed_out: state.timed_out,
            cancelled: state.cancelled,
            queue_timeout: state.queue_timeout,
            queue_cancelled: state.queue_cancelled,
            saturated: state.saturated,
            closed_rejected: state.closed_rejected,
            invalid_jobs: state.invalid_jobs,
            per_tool: state.per_tool.clone(),
        }
    }

    fn acquire(
        &self,
        tool: &str,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &(dyn Fn() -> bool + Send),
        mut on_queued: Option<Box<dyn FnMut() + Send + '_>>,
    ) -> (Admission, bool) {
        let mut slot = QueueSlot::new(self);
        loop {
            {
                let mut state = self.lock_state();
                if state.closed {
                    let was_queued = slot.disarm(&mut state);
                    state.closed_rejected += 1;
                    self.available.notify_all();
                    return (Admission::Closed, was_queued);
                }
            }
            // Caller-supplied closures never run while the pool lock is held
            // and are skipped entirely once the pool is closed.
            let cancellation = cancelled();
            let expired = !cancellation && deadline_expired(deadline, clock);
            {
                let mut state = self.lock_state();
                if state.closed {
                    let was_queued = slot.disarm(&mut state);
                    state.closed_rejected += 1;
                    self.available.notify_all();
                    return (Admission::Closed, was_queued);
                }
                if cancellation {
                    let was_queued = slot.disarm(&mut state);
                    state.queue_cancelled += 1;
                    self.available.notify_all();
                    return (Admission::QueueCancelled, was_queued);
                }
                if expired {
                    let was_queued = slot.disarm(&mut state);
                    state.queue_timeout += 1;
                    self.available.notify_all();
                    return (Admission::QueueTimeout, was_queued);
                }
                let eligible = if slot.armed {
                    state.live_tickets.first() == Some(&slot.ticket)
                } else {
                    state.queued == 0
                };
                if state.active < self.limits.max_workers && eligible {
                    let was_queued = slot.disarm(&mut state);
                    state.active += 1;
                    state.peak_in_flight = state.peak_in_flight.max(state.active);
                    state.spawned += 1;
                    *state.per_tool.entry(tool.to_string()).or_insert(0) += 1;
                    self.available.notify_all();
                    return (Admission::Granted, was_queued);
                }
                if !slot.armed {
                    if state.queued >= self.limits.max_queue {
                        state.saturated += 1;
                        return (Admission::Saturated, false);
                    }
                    let ticket = state.next_ticket;
                    state.next_ticket += 1;
                    state.queued += 1;
                    state.peak_queued = state.peak_queued.max(state.queued);
                    state.live_tickets.insert(ticket);
                    slot.arm(ticket);
                    let hook = on_queued.take();
                    drop(state);
                    if let Some(hook) = hook {
                        let _ = catch_unwind(AssertUnwindSafe(hook));
                    }
                    continue;
                }
                let (next, _) = self
                    .available
                    .wait_timeout(state, POOL_POLL_INTERVAL)
                    .unwrap_or_else(|poison| poison.into_inner());
                drop(next);
            }
        }
    }

    /// Submit one job. Admission outcomes never spawn a worker; a granted
    /// lease is held until the supervised worker is stopped and reaped.
    pub fn run(&self, job: PoolJob<'_>) -> PooledRun {
        let PoolJob {
            tool,
            spec,
            deadline,
            clock,
            cancelled,
            on_queued,
        } = job;
        if !valid_tool_label(&tool) {
            self.lock_state().invalid_jobs += 1;
            return PooledRun {
                outcome: PoolOutcome::InvalidJob,
                tool,
                queued: false,
                spawned: false,
                worker_started: false,
                worker_stopped: false,
                bytes: None,
            };
        }
        let admission = catch_unwind(AssertUnwindSafe(|| {
            self.acquire(&tool, deadline, clock, cancelled.as_ref(), on_queued)
        }));
        let (admission, queued) = match admission {
            Ok(value) => value,
            Err(_) => {
                return PooledRun {
                    outcome: PoolOutcome::Unavailable,
                    tool,
                    queued: false,
                    spawned: false,
                    worker_started: false,
                    worker_stopped: false,
                    bytes: None,
                };
            }
        };
        match admission {
            Admission::Granted => {
                let lease = Lease { pool: self };
                let run = catch_unwind(AssertUnwindSafe(|| {
                    run_process_worker(deadline, clock, &cancelled, spec)
                }))
                .unwrap_or(WorkerProcessRun {
                    outcome: WorkerOutcome::Unavailable,
                    bytes: None,
                    worker_started: false,
                    worker_stopped: false,
                });
                let outcome = match run.outcome {
                    WorkerOutcome::Ready => PoolOutcome::Ready,
                    WorkerOutcome::Unavailable => PoolOutcome::Unavailable,
                    WorkerOutcome::ResourceLimitExceeded => PoolOutcome::ResourceLimitExceeded,
                    WorkerOutcome::TimedOut => PoolOutcome::TimedOut,
                    WorkerOutcome::Cancelled => PoolOutcome::Cancelled,
                };
                {
                    let mut state = self.lock_state();
                    match outcome {
                        PoolOutcome::Ready => state.completed += 1,
                        PoolOutcome::Unavailable => state.unavailable += 1,
                        PoolOutcome::ResourceLimitExceeded => state.resource_limit_exceeded += 1,
                        PoolOutcome::TimedOut => state.timed_out += 1,
                        PoolOutcome::Cancelled => state.cancelled += 1,
                        _ => {}
                    }
                }
                drop(lease);
                PooledRun {
                    outcome,
                    tool,
                    queued,
                    spawned: true,
                    worker_started: run.worker_started,
                    worker_stopped: run.worker_stopped,
                    bytes: run.bytes,
                }
            }
            Admission::QueueTimeout => PooledRun {
                outcome: PoolOutcome::QueueTimeout,
                tool,
                queued,
                spawned: false,
                worker_started: false,
                worker_stopped: false,
                bytes: None,
            },
            Admission::QueueCancelled => PooledRun {
                outcome: PoolOutcome::QueueCancelled,
                tool,
                queued,
                spawned: false,
                worker_started: false,
                worker_stopped: false,
                bytes: None,
            },
            Admission::Saturated => PooledRun {
                outcome: PoolOutcome::Saturated,
                tool,
                queued,
                spawned: false,
                worker_started: false,
                worker_stopped: false,
                bytes: None,
            },
            Admission::Closed => PooledRun {
                outcome: PoolOutcome::Closed,
                tool,
                queued,
                spawned: false,
                worker_started: false,
                worker_stopped: false,
                bytes: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn limits(max_workers: usize, max_queue: usize) -> PoolLimits {
        PoolLimits {
            max_workers,
            max_queue,
        }
    }

    fn missing_worker_spec() -> ProcessSpec {
        ProcessSpec {
            limits: None,
            program: PathBuf::from("/nonexistent/impkeeper-worker"),
            args: Vec::new(),
            current_dir: None,
            on_spawned: None,
            on_started: None,
        }
    }

    #[test]
    fn limits_are_validated() {
        assert_eq!(
            WorkerPool::new(limits(0, 0)).err(),
            Some(PoolError::InvalidLimits)
        );
        assert_eq!(
            WorkerPool::new(limits(MAX_POOL_WORKERS + 1, 0)).err(),
            Some(PoolError::InvalidLimits)
        );
        assert_eq!(
            WorkerPool::new(limits(1, MAX_POOL_QUEUE + 1)).err(),
            Some(PoolError::InvalidLimits)
        );
        let pool = WorkerPool::new(limits(1, 0)).expect("zero queue is allowed");
        assert_eq!(pool.limits(), limits(1, 0));
        assert_eq!(pool.snapshot().contract_version, POOL_CONTRACT_VERSION);
    }

    #[test]
    fn invalid_tool_label_is_rejected_without_spawn() {
        let pool = WorkerPool::new(limits(1, 1)).expect("valid limits");
        let run = pool.run(PoolJob::new("bad label", missing_worker_spec(), None, None));
        assert_eq!(run.outcome, PoolOutcome::InvalidJob);
        assert!(!run.queued);
        assert!(!run.worker_started);
        let snapshot = pool.snapshot();
        assert_eq!(snapshot.invalid_jobs, 1);
        assert_eq!(snapshot.spawned, 0);
        assert_eq!(snapshot.peak_in_flight, 0);
        assert_eq!(snapshot.events(), vec!["pool_invalid_job"]);
    }

    #[test]
    fn missing_worker_returns_lease_and_counts_attempt() {
        let pool = WorkerPool::new(limits(1, 1)).expect("valid limits");
        let run = pool.run(PoolJob::new(
            "report_read",
            missing_worker_spec(),
            None,
            None,
        ));
        assert_eq!(run.outcome, PoolOutcome::Unavailable);
        assert!(!run.queued);
        assert!(!run.worker_started);
        let snapshot = pool.snapshot();
        assert_eq!(snapshot.active, 0);
        assert_eq!(snapshot.queued, 0);
        assert_eq!(snapshot.spawned, 1);
        assert_eq!(snapshot.unavailable, 1);
        assert_eq!(snapshot.peak_in_flight, 1);
        assert_eq!(snapshot.per_tool.get("report_read"), Some(&1));
        // The slot was released: a second job is admitted again.
        let second = pool.run(PoolJob::new(
            "browser_navigate",
            missing_worker_spec(),
            None,
            None,
        ));
        assert_eq!(second.outcome, PoolOutcome::Unavailable);
        assert_eq!(pool.snapshot().spawned, 2);
    }

    #[test]
    fn closed_pool_and_admission_rejections_spawn_nothing() {
        let pool = WorkerPool::new(limits(1, 1)).expect("valid limits");
        let clock = impkeeper_core::clock::FixedClock::new(10);
        let expired = pool.run(PoolJob::new(
            "file_read",
            missing_worker_spec(),
            Some(&clock),
            Some(10),
        ));
        assert_eq!(expired.outcome, PoolOutcome::QueueTimeout);
        assert!(!expired.queued);
        let clockless = pool.run(PoolJob::new(
            "file_read",
            missing_worker_spec(),
            None,
            Some(10),
        ));
        assert_eq!(clockless.outcome, PoolOutcome::QueueTimeout);
        let cancelled = pool.run(
            PoolJob::new("file_read", missing_worker_spec(), Some(&clock), None)
                .with_cancel(|| true),
        );
        assert_eq!(cancelled.outcome, PoolOutcome::QueueCancelled);
        pool.close();
        let closed = pool.run(PoolJob::new("file_read", missing_worker_spec(), None, None));
        assert_eq!(closed.outcome, PoolOutcome::Closed);
        // Closed takes precedence over cancellation and deadline for new and
        // queued admissions.
        let closed_after_cancel = pool.run(
            PoolJob::new("file_read", missing_worker_spec(), Some(&clock), Some(10))
                .with_cancel(|| true),
        );
        assert_eq!(closed_after_cancel.outcome, PoolOutcome::Closed);
        let snapshot = pool.snapshot();
        assert_eq!(snapshot.spawned, 0);
        assert_eq!(snapshot.active, 0);
        assert_eq!(snapshot.queue_timeout, 2);
        assert_eq!(snapshot.queue_cancelled, 1);
        assert_eq!(snapshot.closed_rejected, 2);
        assert!(snapshot.closed);
    }

    struct PanickingClock;

    impl Clock for PanickingClock {
        fn now_unix_seconds(&self) -> i64 {
            panic!("fixture clock panic");
        }
    }

    #[test]
    fn panicking_admission_closures_are_contained_and_release_queue_capacity() {
        let pool = WorkerPool::new(limits(1, 1)).expect("valid limits");
        let cancelled = pool.run(
            PoolJob::new("file_read", missing_worker_spec(), None, None)
                .with_cancel(|| panic!("fixture cancel panic")),
        );
        assert_eq!(cancelled.outcome, PoolOutcome::Unavailable);
        assert!(!cancelled.queued);
        assert!(!cancelled.worker_started);
        assert!(!cancelled.worker_stopped);
        let panicking_clock = PanickingClock;
        let clocked = pool.run(PoolJob::new(
            "file_read",
            missing_worker_spec(),
            Some(&panicking_clock),
            Some(10),
        ));
        assert_eq!(clocked.outcome, PoolOutcome::Unavailable);
        assert!(!clocked.queued);
        let snapshot = pool.snapshot();
        assert_eq!(snapshot.active, 0);
        assert_eq!(snapshot.queued, 0);
        assert_eq!(snapshot.spawned, 0);
        assert_eq!(snapshot.peak_queued, 0);
        // The pool still admits a normal job after contained closure panics.
        let normal = pool.run(PoolJob::new("file_read", missing_worker_spec(), None, None));
        assert_eq!(normal.outcome, PoolOutcome::Unavailable);
        assert_eq!(pool.snapshot().spawned, 1);
    }
}
