//! Fixture-only delegation admission and host-metered worker limits. This is not an authority boundary.

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use std::time::{Duration, Instant};

use serde_json::json;
use synapbench_core::MAX_DELEGATION_RECEIPTS;
use synapbench_core::clock::Clock;
use synapbench_security::approvals::ApprovalScope;
use synapbench_security::policy::RiskTier;
use synapbench_storage::{Database, DelegationFence, DelegationState, StorageError};
use thiserror::Error;

use crate::{AuthorityStores, TaskAuthorityRefs, evaluate_authority};

const MAX_CHILDREN: usize = 4;
const MAX_DEPTH: u8 = 2;
const MAX_EXPENSIVE: usize = 2;
const MAX_REFS: usize = 16;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Canonical tool and operation labels bound into a delegation approval scope.
pub const DELEGATION_TOOL: &str = "delegation";
pub const DELEGATION_OPERATION: &str = "dispatch";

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remaining {
    pub tokens: u64,
    pub micros_eur: u64,
    pub seconds: u32,
}

#[derive(Debug, Clone)]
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
    pub risk: RiskTier,
    pub budget: Budget,
}

/// Live WP02 authority context for a durable root delegation dispatch. A
/// trusted host supplies the stores and the explicit authority references for
/// the parent task. References without stores fail closed (`authority_missing`);
/// an explicit reference set with no ids requires no WP02 authority.
pub struct DelegationAuthority<'a> {
    pub stores: Option<AuthorityStores<'a>>,
    pub refs: TaskAuthorityRefs,
}

/// Canonical approval scope bound to the exact root delegation dispatch
/// (project, task, canonical tool/operation, slot target, assignment parameters,
/// credential scope and declared risk).
pub fn delegation_approval_scope(
    fence: &DelegationFence<'_>,
    slot: &str,
    assignment: &Assignment,
    credential_id: Option<&str>,
) -> ApprovalScope {
    ApprovalScope {
        project_id: fence.project_id().to_string(),
        task_id: fence.task_id().to_string(),
        tool: DELEGATION_TOOL.to_string(),
        operation: DELEGATION_OPERATION.to_string(),
        target: slot.to_string(),
        parameters: json!({
            "specialist": assignment.specialist,
            "objective": assignment.objective,
            "scope": assignment.scope,
            "model_policy": assignment.model_policy,
            "tool_policy": assignment.tool_policy,
            "inputs": assignment.inputs,
            "dependencies": assignment.dependencies,
            "criteria": assignment.criteria,
            "required": assignment.required,
            "expensive": assignment.expensive,
            "budget": {
                "tokens": assignment.budget.tokens,
                "micros_eur": assignment.budget.micros_eur,
                "seconds": assignment.budget.seconds,
            },
        }),
        credential_scope: credential_id.into_iter().map(str::to_string).collect(),
        risk: assignment.risk,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub assignment: AssignmentId,
    pub criterion: String,
    pub reference: String,
}

#[derive(Debug)]
pub enum Claim {
    Succeeded { evidence: Vec<Receipt> },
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
    NestingUnsupported,
}

pub struct DurableAssignment<'a> {
    pub fence: DelegationFence<'a>,
    pub slot: &'a str,
    pub assignment: &'a Assignment,
    pub authority: &'a DelegationAuthority<'a>,
}

#[derive(Debug, Error)]
pub enum DurableError {
    #[error("delegation admission rejected: {0:?}")]
    Admission(Rejection),
    #[error("delegation authority denied: {0}")]
    Authority(&'static str),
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
    spent: Usage,
    violation: Option<Rejection>,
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
                spent: Usage {
                    tokens: 0,
                    micros_eur: 0,
                },
                violation: None,
            }),
        }
    }

    /// Run a synchronous, trusted fixture callback. It may borrow the worker
    /// handle for nested work; the scope cannot be used after the callback returns.
    pub fn run(
        &self,
        assignment: &Assignment,
        worker: impl FnOnce(AssignmentId, &Assignment, &Worker<'_, '_, 'clock>) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> bool,
    ) -> Result<Resolution, Rejection> {
        self.run_inner(
            true,
            assignment,
            |until| self.check_deadline(until),
            worker,
            verify,
        )
    }

    /// Host entry point: report an authority denial only after blocking the current parent.
    pub fn dispatch_durable(
        &self,
        db: &mut Database,
        request: DurableAssignment<'_>,
        clock: &dyn Clock,
        redactor: &dyn synapbench_core::redaction::PayloadRedactor,
        worker: impl FnOnce(
            AssignmentId,
            &Assignment,
            &Worker<'_, '_, 'clock>,
            &mut DurableWorker<'_, 'pool, 'clock>,
        ) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> Option<NonZeroU32>,
    ) -> Result<Resolution, DurableError> {
        let fence = request.fence;
        let result = self.run_durable(db, request, clock, worker, verify);
        if let Err(DurableError::Authority(reason)) = &result {
            db.block_delegation_parent(fence, reason, clock, redactor)?;
        }
        result
    }

    /// Run a root fixture under a durable parent fence; the callback receives a
    /// `DurableWorker` context for nested durable slots under the same fence.
    pub fn run_durable(
        &self,
        db: &mut Database,
        request: DurableAssignment<'_>,
        clock: &dyn Clock,
        worker: impl FnOnce(
            AssignmentId,
            &Assignment,
            &Worker<'_, '_, 'clock>,
            &mut DurableWorker<'_, 'pool, 'clock>,
        ) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> Option<NonZeroU32>,
    ) -> Result<Resolution, DurableError> {
        if self.depth != 0 {
            return Err(Rejection::Depth.into());
        }
        self.run_durable_inner(
            None,
            db,
            request.fence,
            request.slot,
            request.assignment,
            request.authority,
            clock,
            worker,
            verify,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_durable_inner(
        &self,
        parent_slot: Option<&str>,
        db: &mut Database,
        fence: DelegationFence<'_>,
        slot: &str,
        assignment: &Assignment,
        authority: &DelegationAuthority<'_>,
        clock: &dyn Clock,
        worker: impl FnOnce(
            AssignmentId,
            &Assignment,
            &Worker<'_, '_, 'clock>,
            &mut DurableWorker<'_, 'pool, 'clock>,
        ) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> Option<NonZeroU32>,
    ) -> Result<Resolution, DurableError> {
        validate(assignment)?;
        if self.depth >= MAX_DEPTH {
            return Err(Rejection::Depth.into());
        }
        // A durable emergency stop refuses admission before authority,
        // deadline, admission debit or slot reservation and never blocks the
        // parent through the authority-denial path.
        if let Some(label) = db.emergency_start_block(fence.project_id(), fence.task_id())? {
            return Err(DurableError::Storage(StorageError::Emergency(label)));
        }
        // Fail closed on live WP02 authority before any parent budget is
        // debited, a slot is reserved or the worker is called.
        check_delegation_authority(db, authority, &fence, slot, assignment, clock)?;
        let child_deadline = deadline((self.pool.now)(), assignment.budget.seconds)?;
        if child_deadline > self.deadline {
            return Err(Rejection::Deadline.into());
        }
        // Once admitted, the reservation is charged even if a durable slot
        // conflicts or the last clock check catches expiry before dispatch.
        let (id, _admission) = self.admit(assignment)?;
        let child_depth = self.depth + 1;
        let child = Scope::new(self.pool, child_depth, child_deadline, assignment.budget);
        match parent_slot {
            None => db.start_delegation(fence, slot, assignment.required, clock)?,
            Some(parent) => {
                db.start_nested_delegation(fence, parent, slot, assignment.required, clock)?
            }
        }
        self.check_deadline(child_deadline)?;
        db.check_delegation_fence(fence, clock)?;
        self.check_deadline(child_deadline)?;
        let handle = Worker {
            scope: &child,
            nesting: false,
        };
        let claim = {
            let mut durable = DurableWorker {
                db,
                scope: &child,
                fence,
                clock,
                slot,
            };
            worker(id, assignment, &handle, &mut durable)
        };
        if let Claim::Succeeded { evidence } = claim
            && child.violation().is_none()
            && (self.pool.now)() < child_deadline
            && matches_criteria(id, assignment, &evidence)
            && db.delegation_children_ready(fence.project_id(), fence.task_id(), slot)?
        {
            let host_ids = assignment
                .criteria
                .iter()
                .map(|criterion| {
                    if (self.pool.now)() >= child_deadline {
                        return None;
                    }
                    let receipt = evidence.iter().find(|r| r.criterion == *criterion)?;
                    verify(id, assignment, receipt)
                })
                .collect::<Option<Vec<_>>>();
            if let Some(host_ids) = host_ids
                && (self.pool.now)() < child_deadline
            {
                db.settle_verified_delegation(fence, slot, &host_ids, clock)?;
                return Ok(Resolution::Verified(evidence));
            }
        }
        let (state, failure) = if assignment.required {
            (DelegationState::RequiredFailed, Resolution::RequiredFailed)
        } else {
            (DelegationState::OptionalFailed, Resolution::OptionalFailed)
        };
        db.settle_delegation(fence, slot, state, clock)?;
        Ok(failure)
    }

    fn run_inner<E: From<Rejection>>(
        &self,
        nesting: bool,
        assignment: &Assignment,
        prepare: impl FnOnce(Instant) -> Result<(), E>,
        worker: impl FnOnce(AssignmentId, &Assignment, &Worker<'_, '_, 'clock>) -> Claim,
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
        let handle = Worker {
            scope: &child,
            nesting,
        };
        let claim = worker(id, assignment, &handle);
        let failure = if assignment.required {
            Resolution::RequiredFailed
        } else {
            Resolution::OptionalFailed
        };
        let Claim::Succeeded { evidence } = claim else {
            return Ok(failure);
        };
        if child.violation().is_some()
            || (self.pool.now)() >= child_deadline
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

    fn violation(&self) -> Option<Rejection> {
        self.capacity.lock().expect("delegation capacity").violation
    }

    fn fail(&self, rejection: Rejection) -> Rejection {
        let mut capacity = self.capacity.lock().expect("delegation capacity");
        if let Some(existing) = capacity.violation {
            return existing;
        }
        capacity.violation = Some(rejection);
        rejection
    }

    fn charge(&self, usage: Usage) -> Result<(), Rejection> {
        if let Some(violation) = self.violation() {
            return Err(violation);
        }
        if (self.pool.now)() >= self.deadline {
            return Err(self.fail(Rejection::Deadline));
        }
        let mut capacity = self.capacity.lock().expect("delegation capacity");
        if let Some(violation) = capacity.violation {
            return Err(violation);
        }
        if usage.tokens > capacity.tokens || usage.micros_eur > capacity.micros_eur {
            capacity.violation = Some(Rejection::Budget);
            return Err(Rejection::Budget);
        }
        capacity.tokens -= usage.tokens;
        capacity.micros_eur -= usage.micros_eur;
        capacity.spent.tokens += usage.tokens;
        capacity.spent.micros_eur += usage.micros_eur;
        Ok(())
    }

    fn check_child_deadline(&self) -> Result<(), Rejection> {
        if let Some(violation) = self.violation() {
            return Err(violation);
        }
        if (self.pool.now)() >= self.deadline {
            return Err(self.fail(Rejection::Deadline));
        }
        Ok(())
    }

    fn remaining(&self) -> Remaining {
        let (tokens, micros_eur) = {
            let capacity = self.capacity.lock().expect("delegation capacity");
            (capacity.tokens, capacity.micros_eur)
        };
        let now = (self.pool.now)();
        let seconds = if now >= self.deadline {
            0
        } else {
            self.deadline
                .duration_since(now)
                .as_secs()
                .min(u64::from(u32::MAX)) as u32
        };
        Remaining {
            tokens,
            micros_eur,
            seconds,
        }
    }

    fn spent(&self) -> Usage {
        self.capacity.lock().expect("delegation capacity").spent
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

/// Host-side context for nested durable dispatch inside a durable worker
/// callback. It shares the parent task fence and allowance; the nested slot
/// must be new and is bound to the current parent slot.
pub struct DurableWorker<'a, 'pool, 'clock> {
    db: &'a mut Database,
    scope: &'a Scope<'pool, 'clock>,
    fence: DelegationFence<'a>,
    clock: &'a dyn Clock,
    slot: &'a str,
}

impl<'a, 'pool, 'clock> DurableWorker<'a, 'pool, 'clock> {
    /// Reserve and run one nested durable slot under the current parent slot
    /// and fence. A recorded parent meter violation is returned first.
    pub fn run(
        &mut self,
        slot: &str,
        assignment: &Assignment,
        authority: &DelegationAuthority<'_>,
        worker: impl FnOnce(
            AssignmentId,
            &Assignment,
            &Worker<'_, '_, 'clock>,
            &mut DurableWorker<'_, 'pool, 'clock>,
        ) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> Option<NonZeroU32>,
    ) -> Result<Resolution, DurableError> {
        if let Some(violation) = self.scope.violation() {
            return Err(violation.into());
        }
        self.scope.run_durable_inner(
            Some(self.slot),
            self.db,
            self.fence,
            slot,
            assignment,
            authority,
            self.clock,
            worker,
            verify,
        )
    }
}

/// Host-owned meter and nested-dispatch handle passed to one fixture worker.
/// It debits the assignment allowance and checks the injected monotonic
/// deadline, but cannot raise either limit. The first refused charge or
/// expired deadline check is sticky and makes the assignment fail.
pub struct Worker<'a, 'pool, 'clock> {
    scope: &'a Scope<'pool, 'clock>,
    nesting: bool,
}

impl<'a, 'pool, 'clock> Worker<'a, 'pool, 'clock> {
    pub fn charge(&self, usage: Usage) -> Result<(), Rejection> {
        self.scope.charge(usage)
    }

    pub fn check_deadline(&self) -> Result<(), Rejection> {
        self.scope.check_child_deadline()
    }

    pub fn remaining(&self) -> Remaining {
        self.scope.remaining()
    }

    pub fn spent(&self) -> Usage {
        self.scope.spent()
    }

    pub fn violation(&self) -> Option<Rejection> {
        self.scope.violation()
    }

    pub fn run(
        &self,
        assignment: &Assignment,
        worker: impl FnOnce(AssignmentId, &Assignment, &Worker<'_, '_, 'clock>) -> Claim,
        verify: impl Fn(AssignmentId, &Assignment, &Receipt) -> bool,
    ) -> Result<Resolution, Rejection> {
        if let Some(violation) = self.scope.violation() {
            return Err(violation);
        }
        if !self.nesting {
            return Err(Rejection::NestingUnsupported);
        }
        self.scope.run(assignment, worker, verify)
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

/// Revalidate live WP02 authority for one durable root delegation dispatch.
/// The shared read-only evaluator checks grants, approvals (including steering
/// invalidations and grant-referenced approvals) and the credential probe in
/// fixed order. Listed approvals must additionally match the exact canonical
/// delegation scope; a mismatch fails `approval_denied`. The check never
/// consumes one-time approvals, revokes grants or changes task state.
fn check_delegation_authority(
    db: &Database,
    authority: &DelegationAuthority<'_>,
    fence: &DelegationFence<'_>,
    slot: &str,
    assignment: &Assignment,
    clock: &dyn Clock,
) -> Result<(), DurableError> {
    let refs = &authority.refs;
    let has_refs =
        !refs.approval_ids.is_empty() || !refs.grant_ids.is_empty() || refs.credential_id.is_some();
    let Some(stores) = authority.stores.as_ref() else {
        return if has_refs {
            Err(DurableError::Authority("authority_missing"))
        } else {
            Ok(())
        };
    };
    if let Some(label) = evaluate_authority(
        db,
        stores,
        fence.project_id(),
        fence.task_id(),
        refs,
        clock.now_unix_seconds(),
    )? {
        return Err(DurableError::Authority(label));
    }
    let expected =
        delegation_approval_scope(fence, slot, assignment, refs.credential_id.as_deref());
    for approval_id in &refs.approval_ids {
        let Some(approval) = stores.approvals.get(approval_id) else {
            return Err(DurableError::Authority("approval_missing"));
        };
        if approval.scope != expected {
            return Err(DurableError::Authority("approval_denied"));
        }
    }
    Ok(())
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
    for (list, limit) in [
        (&assignment.inputs, MAX_REFS),
        (&assignment.dependencies, MAX_REFS),
        (&assignment.criteria, MAX_DELEGATION_RECEIPTS),
    ] {
        let mut seen = HashSet::new();
        if list.len() > limit || !list.iter().all(|value| token(value) && seen.insert(value)) {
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
