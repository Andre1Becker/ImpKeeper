//! Headless service loop: a long-running single-project worker over the
//! durable WP05 queue.
//!
//! Each tick performs a read-only queue discovery (the claimable queue head,
//! crashed-worker candidates and due auto waiting candidates in insertion order),
//! resolves the durable goal of the selected task from its latest retained
//! checkpoint, and runs at most one invocation of the accepted single-task
//! runner. A due `waiting_for_quota` candidate wakes through the accepted WP06
//! revalidated quota-wait resume with the host-supplied `RunnerFailover` route
//! candidates and requirements. A task waiting for approval is requeued once
//! the shared approval store holds a usable grant of its exact scope. No product-API server, live HTTPS route or
//! credential unlock is reachable from here; failover is reachable only
//! through the explicit host-supplied `RunnerFailover` forwarded from
//! `ServeRequest`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_providers::contract::{ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate};
use impkeeper_runtime::ToolJob;
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_storage::{StorageError, Task};
use serde::Serialize;

use crate::runner::{
    FAILOVER_CANDIDATE_CONTEXT_TOKENS, FAILOVER_CANDIDATE_QUALITY_TIER, READ_NEXT_STEP,
    RUNNER_CONTRACT_VERSION, RUNNER_LOOPBACK_ACCOUNT, RunnerError, RunnerFailover, RunnerOutcome,
    RunnerProviderAuth, RunnerRequest, RunnerRoute, approval_scope, canonical_project_root,
    refuse_undisclosed, run_next_task_with_approvals, validate_request,
};
use crate::{
    Orchestrator, OrchestratorError, QuotaResumeDraft, TaskAuthorityRefs, TaskRevalidation,
    WaitingResume,
};

/// Maximum accepted poll interval of the service loop in milliseconds.
pub const MAX_POLL_INTERVAL_MILLIS: u64 = 60_000;
/// Maximum accepted stop-file path length in bytes.
pub const MAX_STOP_FILE_CHARS: usize = 1024;
/// Seconds the service loop leaves a task alone after refusing its wake, so a
/// refused wait never stops the service, spins the loop or hides later work.
pub const REFUSED_WAKE_RETRY_SECONDS: i64 = 5;

const DEFAULT_PLACEHOLDER_TASK: &str = "seed-task";
const DEFAULT_PLACEHOLDER_GOAL: &str = "seed-goal";

/// Optional fresh task submission of one service invocation. Both fields are
/// required and submitted only when the queue has no candidate.
#[derive(Debug, Clone)]
pub struct ServeSeed<'a> {
    pub task_id: &'a str,
    pub goal: &'a str,
}

/// Bounded trusted inputs of one headless service loop invocation.
#[derive(Debug, Clone)]
pub struct ServeRequest<'a> {
    pub project_id: &'a str,
    pub project_root: &'a Path,
    pub report: &'a str,
    pub owner: &'a str,
    pub lease_seconds: u32,
    pub tool_deadline_seconds: Option<u32>,
    pub approve_read: bool,
    pub route: RunnerRoute<'a>,
    /// Provider credential and consent boundary forwarded unchanged to every
    /// tick's runner invocation.
    pub provider_auth: RunnerProviderAuth,
    /// Optional failover configuration forwarded unchanged to every tick.
    pub failover: Option<RunnerFailover<'a>>,
    /// Optional host-shared approval store forwarded unchanged to every tick's
    /// runner invocation; `None` keeps the accepted per-invocation store.
    pub approvals: Option<&'a ApprovalStore>,
    pub seed: Option<ServeSeed<'a>>,
    pub poll_interval_millis: u64,
    pub max_ticks: Option<u32>,
    pub stop_file: Option<&'a Path>,
    /// Trusted facts applied to a due waiting-task wake-up; `None` refuses
    /// every wake with `revalidation_missing` instead of guessing.
    pub waiting_revalidation: Option<TaskRevalidation>,
}

/// Fixed-key serializable result of one service tick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServeTick {
    pub contract_version: u32,
    pub tick: u32,
    pub kind: &'static str,
    pub task_id: Option<String>,
    pub reason: Option<String>,
    pub runner: Option<RunnerOutcome>,
}

/// Fixed-key serializable summary of one finished service loop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServeSummary {
    pub contract_version: u32,
    pub stop_reason: &'static str,
    pub ticks: u32,
    pub completed: u32,
    pub waiting: u32,
    pub failed: u32,
    pub no_eligible_task: u32,
    pub idle: u32,
    pub busy: u32,
    pub skipped: u32,
    pub last_task_id: Option<String>,
    pub last_reason: Option<String>,
}

impl ServeSummary {
    fn new() -> Self {
        Self {
            contract_version: RUNNER_CONTRACT_VERSION,
            stop_reason: "tick_limit",
            ticks: 0,
            completed: 0,
            waiting: 0,
            failed: 0,
            no_eligible_task: 0,
            idle: 0,
            busy: 0,
            skipped: 0,
            last_task_id: None,
            last_reason: None,
        }
    }

    fn record(&mut self, tick: &ServeTick) {
        self.ticks += 1;
        self.last_task_id = tick.task_id.clone();
        self.last_reason = tick.reason.clone();
        match tick.kind {
            "idle" => self.idle += 1,
            "busy" => self.busy += 1,
            "skipped" => self.skipped += 1,
            "ran" => {
                if let Some(outcome) = tick.runner.as_ref().map(|runner| runner.outcome) {
                    match outcome {
                        "completed" => self.completed += 1,
                        "waiting" => self.waiting += 1,
                        "failed" => self.failed += 1,
                        "no_eligible_task" => self.no_eligible_task += 1,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

enum Discovery {
    Runnable(Task),
    WaitingDue(Task),
    /// Waiting for an approval that the owner has since granted.
    Approved(Task),
    Busy {
        task_id: String,
    },
    /// A non-fatal global halt state that keeps the loop polling (for example
    /// an active persistent emergency stop); it never claims, wakes or writes.
    Halted {
        reason: &'static str,
    },
    Skipped {
        task_id: String,
        reason: &'static str,
    },
    Seed,
    Idle,
}

fn runner_request<'a>(
    request: &'a ServeRequest<'_>,
    task_id: &'a str,
    goal: &'a str,
) -> RunnerRequest<'a> {
    RunnerRequest {
        project_id: request.project_id,
        task_id,
        goal,
        project_root: request.project_root,
        report: request.report,
        owner: request.owner,
        lease_seconds: request.lease_seconds,
        tool_deadline_seconds: request.tool_deadline_seconds,
        approve_read: request.approve_read,
        route: request.route.clone(),
        provider_auth: request.provider_auth.clone(),
        failover: request.failover.clone(),
    }
}

/// Validates every bounded service input without creating, claiming or
/// writing anything.
pub fn validate_serve_request(request: &ServeRequest<'_>) -> Result<(), RunnerError> {
    if request.poll_interval_millis > MAX_POLL_INTERVAL_MILLIS {
        return Err(RunnerError::InvalidInput("poll_interval_millis"));
    }
    if request.max_ticks == Some(0) {
        return Err(RunnerError::InvalidInput("max_ticks"));
    }
    if let Some(stop_file) = request.stop_file {
        let text = stop_file
            .to_str()
            .ok_or(RunnerError::InvalidInput("stop_file"))?;
        if text.is_empty() || text.len() > MAX_STOP_FILE_CHARS || text.chars().any(char::is_control)
        {
            return Err(RunnerError::InvalidInput("stop_file"));
        }
    }
    let (task_id, goal) = match &request.seed {
        Some(seed) if seed.task_id.is_empty() || seed.goal.is_empty() => {
            return Err(RunnerError::InvalidInput("seed"));
        }
        Some(seed) => (seed.task_id, seed.goal),
        None => (DEFAULT_PLACEHOLDER_TASK, DEFAULT_PLACEHOLDER_GOAL),
    };
    validate_request(&runner_request(request, task_id, goal))
}

/// Tasks whose refused wake the service loop leaves alone for now, by task id
/// with the clock second the deferral ends. Expired entries are dropped before
/// every tick and a task that ran is forgotten, so the memory holds only the
/// refusals of the last [`REFUSED_WAKE_RETRY_SECONDS`].
#[derive(Default)]
struct RefusedWakes(HashMap<String, i64>);

impl RefusedWakes {
    /// Drops the deferrals that are over at `now`.
    fn expire(&mut self, now: i64) {
        self.0.retain(|_, until| *until > now);
    }

    fn defers(&self, task_id: &str) -> bool {
        self.0.contains_key(task_id)
    }

    /// Notes the result of the tick that read the clock as `now`.
    fn observe(&mut self, tick: &ServeTick, now: i64) {
        let Some(task_id) = tick.task_id.as_ref() else {
            return;
        };
        match tick.kind {
            "skipped" => {
                let until = now.saturating_add(REFUSED_WAKE_RETRY_SECONDS);
                self.0.insert(task_id.clone(), until);
            }
            "ran" => {
                self.0.remove(task_id);
            }
            _ => {}
        }
    }
}

/// Whether an approval wait is the runner's own wait for its report read and
/// the shared approval store holds a usable grant of exactly that scope. Other
/// approval waits (an extension workflow) keep their own resume path. A grant
/// that cannot be checked counts as absent: the task stays waiting and the
/// loop keeps serving.
fn waits_for_granted_read(
    orch: &Orchestrator,
    request: &ServeRequest<'_>,
    task_id: &str,
) -> Result<bool, RunnerError> {
    let Some(store) = request.approvals else {
        return Ok(false);
    };
    let checkpoint = orch
        .database()
        .latest_checkpoint_version(request.project_id, task_id)?;
    if checkpoint
        .as_ref()
        .and_then(|checkpoint| checkpoint.state.get("next_step"))
        .and_then(|step| step.as_str())
        != Some(READ_NEXT_STEP)
    {
        return Ok(false);
    }
    let runner = runner_request(request, task_id, DEFAULT_PLACEHOLDER_GOAL);
    let Ok(project_root) = canonical_project_root(&runner) else {
        return Ok(false);
    };
    Ok(store
        .is_granted(&approval_scope(&runner, &project_root))
        .unwrap_or(false))
}

/// Read-only queue discovery: the earliest task that is the claimable queue
/// head, a crashed-worker task, a due auto waiting task or an approval wait
/// with a granted approval decides the tick.
/// A task whose refused wake is still deferred is not due yet.
fn discover(
    orch: &Orchestrator,
    request: &ServeRequest<'_>,
    now: i64,
    deferred: &RefusedWakes,
) -> Result<Discovery, RunnerError> {
    let head = match orch.database().peek_claimable_task(request.project_id, now) {
        Ok(head) => head,
        // The durable global emergency stop is a non-fatal halt state: the
        // loop keeps polling so the product API stays reachable to release it.
        Err(StorageError::Emergency("emergency_stop_active")) => {
            return Ok(Discovery::Halted {
                reason: "emergency_stop_active",
            });
        }
        // Likewise while setup is not activated: queued tasks wait (Q300).
        Err(StorageError::SetupIncomplete) => {
            return Ok(Discovery::Halted {
                reason: "setup.incomplete",
            });
        }
        Err(err) => return Err(err.into()),
    };
    let head_id = head.as_ref().map(|task| task.task_id.clone());
    let mut busy: Option<String> = None;
    for task in orch.database().list_tasks(request.project_id)? {
        let is_head = head_id.as_deref() == Some(task.task_id.as_str());
        let crashed = matches!(
            task.status,
            TaskStatus::Planning | TaskStatus::Running | TaskStatus::Verifying
        );
        let waiting_due = matches!(
            task.status,
            TaskStatus::Waiting | TaskStatus::WaitingForQuota
        ) && task.resume_policy == ResumePolicy::Auto
            && task.next_eligible_at.is_none_or(|due| due <= now)
            && !deferred.defers(&task.task_id);
        if waiting_due {
            return Ok(Discovery::WaitingDue(task));
        }
        if task.status == TaskStatus::Waiting
            && task.wait_reason.as_deref() == Some(WaitReason::Approval.as_str())
            && !deferred.defers(&task.task_id)
            && waits_for_granted_read(orch, request, &task.task_id)?
        {
            return Ok(Discovery::Approved(task));
        }
        if !is_head && !crashed {
            continue;
        }
        if is_head {
            if task.status == TaskStatus::Retrying {
                // A due retrying claimable head is never runnable. An earlier
                // actively leased crashed candidate still decides the tick as
                // busy instead of being overridden by the later head.
                return Ok(match busy {
                    Some(task_id) => Discovery::Busy { task_id },
                    None => Discovery::Skipped {
                        task_id: task.task_id,
                        reason: "retrying_head",
                    },
                });
            }
            if task.status == TaskStatus::Queued {
                return Ok(Discovery::Runnable(task));
            }
            // A concurrent product-API control write between the peek and the
            // task list moved the head out of the claimable state; the next
            // tick re-reads the queue head instead of running a stale one.
            continue;
        }
        let lease = orch
            .database()
            .get_lease(request.project_id, &task.task_id)?;
        let expired = lease.as_ref().is_none_or(|lease| lease.expires_at <= now);
        if expired {
            return Ok(Discovery::Runnable(task));
        }
        if busy.is_none() {
            busy = Some(task.task_id);
        }
    }
    if let Some(task_id) = busy {
        return Ok(Discovery::Busy { task_id });
    }
    if let Some(seed) = &request.seed {
        match orch.database().get_task(request.project_id, seed.task_id) {
            Err(StorageError::TaskNotFound { .. }) => return Ok(Discovery::Seed),
            Ok(_) => {}
            Err(err) => return Err(RunnerError::Storage(err)),
        }
    }
    Ok(Discovery::Idle)
}

/// Durable goal of the runnable candidate: the `goal` string of its latest
/// retained checkpoint, or the seed goal when the candidate is the seed task
/// and carries no retained goal yet.
fn candidate_goal(
    orch: &Orchestrator,
    request: &ServeRequest<'_>,
    task_id: &str,
) -> Result<Option<String>, RunnerError> {
    let checkpoint = orch
        .database()
        .latest_checkpoint_version(request.project_id, task_id)?;
    let retained = checkpoint
        .as_ref()
        .and_then(|checkpoint| checkpoint.state.get("goal"))
        .and_then(|goal| goal.as_str())
        .filter(|goal| !goal.is_empty())
        .map(str::to_string);
    if retained.is_some() {
        return Ok(retained);
    }
    if let Some(seed) = &request.seed
        && seed.task_id == task_id
    {
        return Ok(Some(seed.goal.to_string()));
    }
    Ok(None)
}

fn tick(
    tick_index: u32,
    kind: &'static str,
    task_id: Option<String>,
    reason: Option<String>,
    runner: Option<RunnerOutcome>,
) -> ServeTick {
    ServeTick {
        contract_version: RUNNER_CONTRACT_VERSION,
        tick: tick_index,
        kind,
        task_id,
        reason,
        runner,
    }
}

fn error_tick(tick_index: u32, task_id: Option<String>, label: &'static str) -> ServeTick {
    tick(tick_index, "error", task_id, Some(label.to_string()), None)
}

/// Result of one revalidated quota-wait wake attempt.
enum QuotaWake {
    Requeued,
    Refused(&'static str),
    Error(&'static str),
}

/// Primary route candidate used only for the read-only wake evaluation of a
/// due `waiting_for_quota` task: the runner retries the saved continuation on
/// the primary route, so its durable quota/breaker/fault overlay and consent
/// must be able to requeue the task even when no paid fallback is authorized.
/// Values mirror the CLI failover candidate shape; durable state is overlaid
/// inside the resume gate, never trusted from here.
fn primary_retry_candidate(request: &ServeRequest<'_>) -> Option<RouteCandidate> {
    let failover = request.failover.as_ref()?;
    let (account_id, consented) = match &request.provider_auth {
        RunnerProviderAuth::LoopbackFixture => (RUNNER_LOOPBACK_ACCOUNT.to_string(), true),
        RunnerProviderAuth::Broker {
            gate, account_id, ..
        }
        | RunnerProviderAuth::BrokerHttps {
            gate, account_id, ..
        } => (
            account_id.clone(),
            gate.is_model_enabled(
                ProviderKind::OpenAiCompatible,
                account_id,
                request.route.model_id,
                request.route.model_version,
            ),
        ),
        RunnerProviderAuth::BrokerLoopbackTls { .. } => return None,
    };
    Some(RouteCandidate {
        provider: failover.source_provider,
        account_id,
        model: request.route.model_id.to_string(),
        model_version: request.route.model_version.to_string(),
        effort: None,
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: matches!(
            request.provider_auth,
            RunnerProviderAuth::BrokerHttps { .. }
        ),
        consented,
        manual_selected: false,
        supports_tools: true,
        supports_structured: false,
        context_tokens: FAILOVER_CANDIDATE_CONTEXT_TOKENS,
        quality_tier: FAILOVER_CANDIDATE_QUALITY_TIER,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::unknown(),
        cost_micros: 0,
        fallback_billed: false,
        disclosure_refused: false,
    })
}

/// Revalidated wake of a due `waiting_for_quota` task through the accepted
/// WP06 quota-wait resume with the request's host-supplied failover route
/// candidates and requirements. Checks the per-task emergency-stop halt gate
/// first (mirroring the accepted waiting wake-up, so a halted task is never
/// auto-resumed and its halt is never cleared), reloads the task right before
/// the resume call so its expected version is fresh, and never claims,
/// dispatches or writes on refusal.
fn wake_quota_wait(
    orch: &mut Orchestrator,
    request: &ServeRequest<'_>,
    task: &Task,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> QuotaWake {
    match orch
        .database()
        .emergency_stop_task_gate(request.project_id, &task.task_id)
    {
        Ok(Some(label)) => return QuotaWake::Refused(label),
        Ok(None) => {}
        Err(err) => return QuotaWake::Error(OrchestratorError::Storage(err).label()),
    }
    let Some(failover) = request.failover.as_ref() else {
        return QuotaWake::Refused("quota_revalidation_missing");
    };
    // Evaluate the primary retry candidate together with the failover
    // candidates, without duplicating a host that already lists it.
    let mut candidates: Vec<RouteCandidate> = Vec::with_capacity(failover.candidates.len() + 1);
    if let Some(primary) = primary_retry_candidate(request)
        && !failover.candidates.iter().any(|candidate| {
            candidate.provider == primary.provider
                && candidate.account_id == primary.account_id
                && candidate.model == primary.model
                && candidate.model_version == primary.model_version
        })
    {
        candidates.push(primary);
    }
    candidates.extend_from_slice(failover.candidates);
    refuse_undisclosed(&request.provider_auth, &mut candidates);
    let current = match orch.database().get_task(request.project_id, &task.task_id) {
        Ok(current) => current,
        Err(err) => return QuotaWake::Error(OrchestratorError::Storage(err).label()),
    };
    let refs = TaskAuthorityRefs::default();
    match orch.resume_quota_wait_with_billing_policy(
        QuotaResumeDraft {
            project_id: request.project_id,
            task_id: &task.task_id,
            expected_task_version: current.version,
            authority: None,
            authority_refs: &refs,
            candidates: &candidates,
            requirements: failover.requirements,
        },
        failover.require_paid_fallback_opt_in,
        clock,
        redactor,
    ) {
        Ok(_queued) => QuotaWake::Requeued,
        Err(OrchestratorError::Failover(label)) => QuotaWake::Refused(label),
        Err(OrchestratorError::Storage(StorageError::Quota(label))) => QuotaWake::Refused(label),
        Err(OrchestratorError::Storage(StorageError::MissingCheckpoint { .. })) => {
            QuotaWake::Refused("missing_checkpoint")
        }
        Err(err) => QuotaWake::Error(err.label()),
    }
}

/// Result of requeueing an approval wait whose approval was granted.
enum ApprovalWake {
    Requeued,
    Refused(&'static str),
    Error(&'static str),
}

/// Requeues an approval wait through the guarded `requeue_waiting`
/// transition, which refuses an active or unreleased emergency stop, a
/// stagnation block and any task that a control moved or changed since
/// discovery. Never clears an emergency halt.
fn wake_approved(
    orch: &mut Orchestrator,
    task: &Task,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> ApprovalWake {
    match orch
        .database()
        .has_uncertain_journal(&task.project_id, &task.task_id)
    {
        Ok(false) => {}
        Ok(true) => return ApprovalWake::Refused("reconciliation_required"),
        Err(err) => return ApprovalWake::Error(OrchestratorError::Storage(err).label()),
    }
    // A stagnation block is a normal refusal, not a service-stopping error.
    match orch.database().stagnation_recovery_block(task) {
        Ok(None) => {}
        Ok(Some(label)) => return ApprovalWake::Refused(label),
        Err(err) => return ApprovalWake::Error(OrchestratorError::Storage(err).label()),
    }
    match orch.database_mut().requeue_waiting(
        &task.project_id,
        &task.task_id,
        task.version,
        clock,
        redactor,
    ) {
        Ok(_queued) => ApprovalWake::Requeued,
        Err(StorageError::Emergency(label)) => ApprovalWake::Refused(label),
        Err(StorageError::VersionConflict { .. } | StorageError::InvalidTaskTransition { .. }) => {
            ApprovalWake::Refused("task_changed")
        }
        Err(StorageError::MissingCheckpoint { .. }) => ApprovalWake::Refused("missing_checkpoint"),
        Err(err) => ApprovalWake::Error(OrchestratorError::Storage(err).label()),
    }
}

/// Executes one read-only discovery step and at most one runner invocation
/// for an already validated request. Never returns an error: a storage error
/// during discovery or a runner error is an `error` tick with its fixed label.
#[allow(clippy::too_many_arguments)]
fn tick_once(
    orch: &mut Orchestrator,
    request: &ServeRequest<'_>,
    job: ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    tick_index: u32,
    now: i64,
    deferred: &RefusedWakes,
) -> ServeTick {
    let discovery = match discover(orch, request, now, deferred) {
        Ok(discovery) => discovery,
        Err(err) => return error_tick(tick_index, None, err.label()),
    };
    let (task_id, goal, wake_reason) = match discovery {
        Discovery::Idle => return tick(tick_index, "idle", None, None, None),
        Discovery::Busy { task_id } => {
            return tick(
                tick_index,
                "busy",
                Some(task_id),
                Some("lease_active".to_string()),
                None,
            );
        }
        Discovery::Halted { reason } => {
            return tick(tick_index, "busy", None, Some(reason.to_string()), None);
        }
        Discovery::Skipped { task_id, reason } => {
            return tick(
                tick_index,
                "skipped",
                Some(task_id),
                Some(reason.to_string()),
                None,
            );
        }
        Discovery::WaitingDue(task) => {
            let checkpoint_goal = match candidate_goal(orch, request, &task.task_id) {
                Ok(goal) => goal,
                Err(err) => return error_tick(tick_index, Some(task.task_id), err.label()),
            };
            let Some(goal) = checkpoint_goal else {
                // A goal-less candidate is a non-fatal busy state: nothing is
                // claimed or written and the loop keeps polling so an operator
                // can cancel it or bind a goal through the product API.
                return tick(
                    tick_index,
                    "busy",
                    Some(task.task_id),
                    Some("goal_missing".to_string()),
                    None,
                );
            };
            if task.status == TaskStatus::WaitingForQuota {
                match wake_quota_wait(orch, request, &task, clock.as_ref(), redactor) {
                    QuotaWake::Requeued => (task.task_id, goal, Some("quota_wait_due".to_string())),
                    QuotaWake::Refused(label) => {
                        return tick(
                            tick_index,
                            "skipped",
                            Some(task.task_id),
                            Some(label.to_string()),
                            None,
                        );
                    }
                    QuotaWake::Error(label) => {
                        return error_tick(tick_index, Some(task.task_id), label);
                    }
                }
            } else {
                match orch.resume_waiting_task(
                    request.project_id,
                    &task.task_id,
                    request.waiting_revalidation.as_ref(),
                    None,
                    clock.as_ref(),
                    redactor,
                ) {
                    Ok(WaitingResume::Requeued(_queued)) => {
                        (task.task_id, goal, Some("waiting_due".to_string()))
                    }
                    Ok(WaitingResume::Refused { task, label }) => {
                        return tick(tick_index, "skipped", Some(task.task_id), Some(label), None);
                    }
                    Err(err) => return error_tick(tick_index, Some(task.task_id), err.label()),
                }
            }
        }
        Discovery::Approved(task) => {
            let goal = match candidate_goal(orch, request, &task.task_id) {
                Ok(Some(goal)) => goal,
                Ok(None) => {
                    return tick(
                        tick_index,
                        "busy",
                        Some(task.task_id),
                        Some("goal_missing".to_string()),
                        None,
                    );
                }
                Err(err) => return error_tick(tick_index, Some(task.task_id), err.label()),
            };
            match wake_approved(orch, &task, clock.as_ref(), redactor) {
                ApprovalWake::Requeued => {
                    (task.task_id, goal, Some("approval_granted".to_string()))
                }
                ApprovalWake::Refused(label) => {
                    return tick(
                        tick_index,
                        "skipped",
                        Some(task.task_id),
                        Some(label.to_string()),
                        None,
                    );
                }
                ApprovalWake::Error(label) => {
                    return error_tick(tick_index, Some(task.task_id), label);
                }
            }
        }
        Discovery::Seed => match request.seed.as_ref() {
            Some(seed) => (seed.task_id.to_string(), seed.goal.to_string(), None),
            None => return error_tick(tick_index, None, "seed"),
        },
        Discovery::Runnable(task) => {
            let checkpoint_goal = match candidate_goal(orch, request, &task.task_id) {
                Ok(goal) => goal,
                Err(err) => return error_tick(tick_index, Some(task.task_id), err.label()),
            };
            match checkpoint_goal {
                Some(goal) => (task.task_id, goal, None),
                None => {
                    return tick(
                        tick_index,
                        "busy",
                        Some(task.task_id),
                        Some("goal_missing".to_string()),
                        None,
                    );
                }
            }
        }
    };
    let runner_req = runner_request(request, &task_id, &goal);
    match run_next_task_with_approvals(orch, &runner_req, job, clock, redactor, request.approvals) {
        Ok(outcome) => tick(
            tick_index,
            "ran",
            Some(outcome.task_id.clone()),
            wake_reason,
            Some(outcome),
        ),
        // A control moved the task out of the queue after discovery.
        Err(RunnerError::TaskNotQueued) => tick(tick_index, "idle", None, None, None),
        // Setup started between discovery and claim: wait like at discovery.
        Err(err) if err.label() == "setup.incomplete" => tick(
            tick_index,
            "busy",
            Some(task_id),
            Some("setup.incomplete".to_string()),
            None,
        ),
        Err(err) => error_tick(tick_index, Some(task_id), err.label()),
    }
}

/// Validates the request, then executes one read-only discovery step and at
/// most one runner invocation. Validation errors return `Err`; a storage error
/// during discovery or a runner error is reported as an `error` tick with its
/// fixed label.
pub fn serve_tick(
    orch: &mut Orchestrator,
    request: &ServeRequest<'_>,
    job: ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    tick_index: u32,
) -> Result<ServeTick, RunnerError> {
    validate_serve_request(request)?;
    let now = clock.now_unix_seconds();
    Ok(tick_once(
        orch,
        request,
        job,
        clock,
        redactor,
        tick_index,
        now,
        &RefusedWakes::default(),
    ))
}

/// Runs the poll loop until the stop file exists or `max_ticks` is reached,
/// or stops fail-closed with `head_skipped` (a due retrying queue head) or
/// `runner_error`. A refused wake does not stop the loop; the task is left
/// alone for [`REFUSED_WAKE_RETRY_SECONDS`]. Sleeps `poll_interval_millis`
/// only after `idle`, `busy` or `skipped` ticks.
pub fn serve_loop(
    orch: &mut Orchestrator,
    request: &ServeRequest<'_>,
    job_factory: &mut dyn FnMut() -> ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    on_tick: &mut dyn FnMut(&ServeTick),
) -> Result<ServeSummary, RunnerError> {
    validate_serve_request(request)?;
    let mut summary = ServeSummary::new();
    let mut deferred = RefusedWakes::default();
    loop {
        if request
            .stop_file
            .is_some_and(|stop_file| stop_file.exists())
        {
            summary.stop_reason = "stop_requested";
            break;
        }
        if let Some(max_ticks) = request.max_ticks
            && summary.ticks >= max_ticks
        {
            summary.stop_reason = "tick_limit";
            break;
        }
        let tick_index = summary.ticks + 1;
        let now = clock.now_unix_seconds();
        deferred.expire(now);
        let current = tick_once(
            orch,
            request,
            job_factory(),
            clock.clone(),
            redactor,
            tick_index,
            now,
            &deferred,
        );
        summary.record(&current);
        // Before `on_tick`: the deferral counts from this tick's clock reading.
        deferred.observe(&current, now);
        on_tick(&current);
        match current.kind {
            "skipped" if current.reason.as_deref() == Some("retrying_head") => {
                summary.stop_reason = "head_skipped";
                break;
            }
            "error" => {
                summary.stop_reason = "runner_error";
                break;
            }
            "ran" => {}
            _ => {
                let stop_pending = request
                    .stop_file
                    .is_some_and(|stop_file| stop_file.exists());
                let tick_limit = request
                    .max_ticks
                    .is_some_and(|max_ticks| summary.ticks >= max_ticks);
                if request.poll_interval_millis > 0 && !stop_pending && !tick_limit {
                    std::thread::sleep(Duration::from_millis(request.poll_interval_millis));
                }
            }
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner(outcome: &'static str) -> RunnerOutcome {
        RunnerOutcome {
            contract_version: RUNNER_CONTRACT_VERSION,
            project_id: "project-a".to_string(),
            task_id: "task-1".to_string(),
            outcome,
            status: None,
            reason: None,
            wait_reason: None,
            answer: None,
            task_version: None,
            lease_epoch: None,
            checkpoints: 0,
            checkpoint_version: None,
            journal_state: None,
            provider_turns: 0,
            tool_dispatched: false,
            injected_quota: false,
            injected_quota_request: None,
            usage_unrecorded: 0,
            usage_unrecorded_label: None,
        }
    }

    #[test]
    fn refused_wake_memory_stays_bounded_and_forgets_tasks_that_ran() {
        let skipped = |id: &str| {
            let reason = Some("quota_still_exhausted".to_string());
            tick(1, "skipped", Some(id.to_string()), reason, None)
        };
        let mut refused = RefusedWakes::default();
        // One new task is refused every second: only the refusals of the last
        // `REFUSED_WAKE_RETRY_SECONDS` seconds are kept.
        for now in 0..1_000 {
            refused.expire(now);
            refused.observe(&skipped(&format!("task-{now}")), now);
            let kept = usize::try_from((now + 1).min(REFUSED_WAKE_RETRY_SECONDS)).expect("kept");
            assert_eq!(refused.0.len(), kept, "second {now}");
        }
        assert!(refused.defers("task-999"));
        assert!(refused.defers("task-995"));
        assert!(!refused.defers("task-994"));
        refused.expire(999 + REFUSED_WAKE_RETRY_SECONDS);
        assert!(refused.0.is_empty());

        refused.observe(&skipped("task-1"), 2_000);
        refused.observe(&skipped("task-2"), 2_000);
        // A tick that did not run the task keeps its deferral.
        let busy = tick(2, "busy", Some("task-1".to_string()), None, None);
        refused.observe(&busy, 2_001);
        assert!(refused.defers("task-1"));
        let ran = tick(3, "ran", Some("task-1".to_string()), None, None);
        refused.observe(&ran, 2_001);
        assert!(!refused.defers("task-1"));
        assert!(refused.defers("task-2"));
    }

    #[test]
    fn summary_counts_every_tick_kind_and_ran_outcome() {
        let mut summary = ServeSummary::new();
        summary.record(&tick(1, "idle", None, None, None));
        summary.record(&tick(
            2,
            "busy",
            Some("task-1".to_string()),
            Some("lease_active".to_string()),
            None,
        ));
        summary.record(&tick(
            3,
            "skipped",
            Some("task-2".to_string()),
            Some("goal_missing".to_string()),
            None,
        ));
        for (index, outcome) in ["completed", "waiting", "failed", "no_eligible_task"]
            .into_iter()
            .enumerate()
        {
            summary.record(&tick(
                4 + index as u32,
                "ran",
                Some("task-3".to_string()),
                None,
                Some(runner(outcome)),
            ));
        }
        assert_eq!(summary.ticks, 7);
        assert_eq!(summary.idle, 1);
        assert_eq!(summary.busy, 1);
        assert_eq!(summary.skipped, 1);
        assert_eq!(summary.completed, 1);
        assert_eq!(summary.waiting, 1);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.no_eligible_task, 1);
        assert_eq!(summary.last_task_id.as_deref(), Some("task-3"));
        assert_eq!(summary.last_reason, None);
        let mut error = ServeSummary::new();
        error.record(&error_tick(1, None, "storage_error"));
        assert_eq!(error.ticks, 1);
        assert_eq!(error.last_task_id, None);
        assert_eq!(error.last_reason.as_deref(), Some("storage_error"));
        assert_eq!(
            error.completed + error.waiting + error.failed + error.no_eligible_task,
            0
        );
    }
}
