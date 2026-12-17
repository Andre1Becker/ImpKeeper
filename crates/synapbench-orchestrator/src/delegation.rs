//! Fixture-only delegation admission. This is not a worker or authority boundary.

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use std::time::{Duration, Instant};

use synapbench_core::clock::Clock;
use synapbench_storage::{Database, DelegationFence, DelegationState, StorageError};
use thiserror::Error;

const MAX_CHILDREN: usize = 4;
const MAX_DEPTH: u8 = 2;
const MAX_EXPENSIVE: usize = 2;
const MAX_REFS: usize = 16;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AssignmentId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub tokens: u64,
    pub micros_eur: u64,
    pub seconds: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub tokens: u64,
    pub micros_eur: u64,
}

#[derive(Debug)]
pub struct Assignment {
    pub specialist: String,
    pub objective: String,
    pub scope: String,
    pub model_policy: String,
    pub tool_policy: String,
    pub inputs: Vec<String>,
    pub dependencies: Vec<String>,
    pub criteria: Vec<String>,
    pub required: bool,
    pub expensive: bool,
    pub budget: Budget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub assignment: AssignmentId,
    pub criterion: String,
    pub reference: String,
}

#[derive(Debug)]
pub enum Claim {
    Succeeded {
        usage: Usage,
        evidence: Vec<Receipt>,
    },
    Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Resolution {
    Verified(Vec<Receipt>),
    RequiredFailed,
    OptionalFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    Invalid,
    Depth,
    Budget,
    Deadline,
    Children,
    Expensive,
    IdExhausted,
}

pub struct DurableAssignment<'a> {
    pub fence: DelegationFence<'a>,
    pub slot: &'a str,
    pub assignment: &'a Assignment,
}

#[derive(Debug, Error)]
pub enum DurableError {
    #[error("delegation admission rejected: {0:?}")]
    Admission(Rejection),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl From<Rejection> for DurableError {
    fn from(error: Rejection) -> Self {
        Self::Admission(error)
    }
}

pub struct DelegationPool<'clock> {
    now: &'clock (dyn Fn() -> Instant + Sync),
    expensive: AtomicUsize,
}

impl<'clock> DelegationPool<'clock> {
    /// The host must supply a monotonic time source (for example `Instant::now`).
    pub fn new(now: &'clock (dyn Fn() -> Instant + Sync)) -> Self {
        Self {
            now,
            expensive: AtomicUsize::new(0),
        }
    }

    pub fn root(&self, allowance: Budget) -> Result<Scope<'_, 'clock>, Rejection> {
        let deadline = deadline((self.now)(), allowance.seconds)?;
        Ok(Scope::new(self, 0, deadline, allowance))
    }
}

pub struct Scope<'pool, 'clock> {
    pool: &'pool DelegationPool<'clock>,
    depth: u8,
    deadline: Instant,
    capacity: Mutex<Capacity>,
}

struct Capacity {
    children: usize,
    tokens: u64,
    micros_eur: u64,
}

impl<'pool, 'clock> Scope<'pool, 'clock> {
    fn new(
        pool: &'pool DelegationPool<'clock>,
        depth: u8,
        deadline: Instant,
        budget: Budget,
    ) -> Self {
        Self {
            pool,
            depth,
            deadline,
            capacity: Mutex::new(Capacity {
                children: 0,
                tokens: budget.tokens,
                micros_eur: budget.micros_eur,
            }),
        }
    }

    /// Run a synchronous, trusted fixture callback. It may borrow the child scope
    /// for nested work; the scope cannot be used after the callback returns.
    pub fn run(
        &self,
        assignment: &Assignment,
        worker: impl FnOnce(AssignmentId, &Assignment, &Scope<'_, 'clock>) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> bool,
    ) -> Result<Resolution, Rejection> {
        self.run_inner(
            assignment,
            |until| self.check_deadline(until),
            worker,
            verify,
        )
    }

    /// Run a root fixture under a durable parent fence; nested fixture dispatch is not exposed.
    pub fn run_durable(
        &self,
        db: &mut Database,
        request: DurableAssignment<'_>,
        clock: &dyn Clock,
        worker: impl FnOnce(AssignmentId, &Assignment) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> bool,
    ) -> Result<Resolution, DurableError> {
        if self.depth != 0 {
            return Err(Rejection::Depth.into());
        }
        let resolution = self.run_inner::<DurableError>(
            request.assignment,
            |until| {
                db.start_delegation(
                    request.fence,
                    request.slot,
                    request.assignment.required,
                    clock,
                )?;
                self.check_deadline(until)?;
                db.check_delegation_fence(request.fence, clock)?;
                self.check_deadline(until)?;
                Ok(())
            },
            |id, assignment, _| worker(id, assignment),
            verify,
        )?;
        let state = match &resolution {
            Resolution::Verified(_) => DelegationState::Verified,
            Resolution::RequiredFailed => DelegationState::RequiredFailed,
            Resolution::OptionalFailed => DelegationState::OptionalFailed,
        };
        db.settle_delegation(request.fence, request.slot, state, clock)?;
        Ok(resolution)
    }

    fn run_inner<E: From<Rejection>>(
        &self,
        assignment: &Assignment,
        prepare: impl FnOnce(Instant) -> Result<(), E>,
        worker: impl FnOnce(AssignmentId, &Assignment, &Scope<'_, 'clock>) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> bool,
    ) -> Result<Resolution, E> {
        validate(assignment)?;
        if self.depth >= MAX_DEPTH {
            return Err(Rejection::Depth.into());
        }
        let child_deadline = deadline((self.pool.now)(), assignment.budget.seconds)?;
        if child_deadline > self.deadline {
            return Err(Rejection::Deadline.into());
        }
        // Once admitted, the reservation is charged even if a durable slot
        // conflicts or the last clock check catches expiry before dispatch.
        let (id, _admission) = self.admit(assignment)?;
        let child = Scope::new(self.pool, self.depth + 1, child_deadline, assignment.budget);
        prepare(child_deadline)?;
        let claim = worker(id, assignment, &child);
        let failure = if assignment.required {
            Resolution::RequiredFailed
        } else {
            Resolution::OptionalFailed
        };
        let Claim::Succeeded { usage, evidence } = claim else {
            return Ok(failure);
        };
        if (self.pool.now)() >= child_deadline
            || !child.covers(usage)
            || !matches_criteria(id, assignment, &evidence)
        {
            return Ok(failure);
        }
        for receipt in &evidence {
            if (self.pool.now)() >= child_deadline || !verify(id, assignment, receipt) {
                return Ok(failure);
            }
        }
        if (self.pool.now)() >= child_deadline {
            return Ok(failure);
        }
        Ok(Resolution::Verified(evidence))
    }

    fn check_deadline(&self, deadline: Instant) -> Result<(), Rejection> {
        if (self.pool.now)() >= deadline {
            return Err(Rejection::Deadline);
        }
        Ok(())
    }

    fn covers(&self, usage: Usage) -> bool {
        let capacity = self.capacity.lock().expect("delegation capacity");
        usage.tokens <= capacity.tokens && usage.micros_eur <= capacity.micros_eur
    }

    fn admit(&self, assignment: &Assignment) -> Result<(AssignmentId, Admission<'_>), Rejection> {
        let mut capacity = self.capacity.lock().expect("delegation capacity");
        if capacity.children >= MAX_CHILDREN {
            return Err(Rejection::Children);
        }
        if assignment.budget.tokens > capacity.tokens
            || assignment.budget.micros_eur > capacity.micros_eur
        {
            return Err(Rejection::Budget);
        }
        let id = NEXT_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map(AssignmentId)
            .map_err(|_| Rejection::IdExhausted)?;
        if assignment.expensive {
            self.pool
                .expensive
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n < MAX_EXPENSIVE).then_some(n + 1)
                })
                .map_err(|_| Rejection::Expensive)?;
        }
        capacity.children += 1;
        capacity.tokens -= assignment.budget.tokens;
        capacity.micros_eur -= assignment.budget.micros_eur;
        Ok((
            id,
            Admission {
                capacity: &self.capacity,
                expensive: assignment.expensive.then_some(&self.pool.expensive),
            },
        ))
    }
}

struct Admission<'a> {
    capacity: &'a Mutex<Capacity>,
    expensive: Option<&'a AtomicUsize>,
}

impl Drop for Admission<'_> {
    fn drop(&mut self) {
        let mut capacity = self.capacity.lock().expect("delegation capacity");
        if let Some(expensive) = self.expensive {
            expensive.fetch_sub(1, Ordering::Relaxed);
        }
        capacity.children -= 1;
    }
}

fn deadline(now: Instant, seconds: u32) -> Result<Instant, Rejection> {
    if seconds == 0 {
        return Err(Rejection::Invalid);
    }
    now.checked_add(Duration::from_secs(u64::from(seconds)))
        .ok_or(Rejection::Deadline)
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn validate(assignment: &Assignment) -> Result<(), Rejection> {
    let fields = [
        &assignment.specialist,
        &assignment.objective,
        &assignment.scope,
        &assignment.model_policy,
        &assignment.tool_policy,
    ];
    if !fields.into_iter().all(|field| token(field)) || assignment.criteria.is_empty() {
        return Err(Rejection::Invalid);
    }
    for list in [
        &assignment.inputs,
        &assignment.dependencies,
        &assignment.criteria,
    ] {
        let mut seen = HashSet::new();
        if list.len() > MAX_REFS || !list.iter().all(|value| token(value) && seen.insert(value)) {
            return Err(Rejection::Invalid);
        }
    }
    Ok(())
}

fn matches_criteria(id: AssignmentId, assignment: &Assignment, evidence: &[Receipt]) -> bool {
    let mut seen = HashSet::new();
    evidence.len() == assignment.criteria.len()
        && evidence.iter().all(|receipt| {
            receipt.assignment == id
                && token(&receipt.reference)
                && assignment.criteria.contains(&receipt.criterion)
                && seen.insert(&receipt.criterion)
        })
}
