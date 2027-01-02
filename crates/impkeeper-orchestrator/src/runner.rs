//! Headless single-task runner: durable WP05 task execution over the WP03
//! provider client, WP02 policy/approval boundary and the WP04 read-only
//! report loop.
//!
//! OpenAI-compatible routes are host-configured: plain HTTP on loopback for
//! legacy fixtures, brokered HTTPS on literal loopback, or a brokered
//! production HTTPS route with a host-supplied trusted transport, WP02 broker
//! and WP03 gate (with optional HTTPS failover routes). No vault unlock flag or
//! product-API write route is reachable from here. A locked vault yields the
//! existing credential wait. The verified report
//! read is recorded durably (step-2 checkpoint and confirmed journal receipt)
//! so an interrupted invocation resumes the same task without repeating it.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use impkeeper_context::{
    MAX_CONTEXT_RESOURCE_TOKENS, MAX_FILTER_BYTES, RotationReason, RotationResource,
    detect_category,
};
use impkeeper_core::clock::Clock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::ImpactDeclaration;
use impkeeper_core::quota::{FailureClass, TelemetryLabel, TelemetryTokens};
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_providers::adapters::ProviderAdapter;
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::capability::{
    ModelCapabilities, ProjectConstraints, ProviderRuntimeGate, StructuredOutputSupport,
};
use impkeeper_providers::client::{
    BrokerCredentialSource, CallContext, CredentialSource, CredentialState, ProviderClient,
    ProviderError, StaticCredentialSource,
};
use impkeeper_providers::contract::{
    ErrorKind, Message, Modality, NormalizedEvent, ProviderKind, ProviderRequest, ResponseFormat,
    Role, UsageSource,
};
use impkeeper_providers::live_transport::LiveHttpsTransport;
use impkeeper_providers::quota_failover::{RouteCandidate, RouteRequirements};
use impkeeper_providers::transport::{FixtureHttpTransport, Transport};
use impkeeper_runtime::{
    APPLY_REPOSITORY_PATCH_TOOL, ApprovalCheck, CargoCommandOutcome, Citation, DispatchControls,
    MAX_CARGO_COMMANDS, MAX_REPOSITORY_READ_CALLS, MAX_WORKTREE_DIFF_BYTES, Outcome, ProcessSpec,
    READ_REPOSITORY_FILE_TOOL, RUN_CARGO_COMMAND_TOOL, RepositoryPatchChange,
    RepositoryPatchOutcome, RepositoryRead, RetainedCargoCommand, RetainedRepositoryRead,
    RunResult, ToolJob, WorkspacePatchFile, WorkspacePatchKind, WorktreeTools, cargo_call_id,
    run_cargo_continuation, run_report_continuation, run_repository_patch_continuation,
    run_repository_read_loop, run_repository_reads_continuation, run_worktree_patch_loop,
    shell::{SHELL_TOOL, ShellConfig, ShellOutcome, ShellStep},
};
use impkeeper_security::approvals::{
    ApprovalError, ApprovalScope, ApprovalStatus, ApprovalStore, OwnerProof, reject_model_authority,
};
use impkeeper_security::broker::Broker;
use impkeeper_security::disclosure::{DataClass, DisclosureProfile, check_disclosure};
use impkeeper_security::policy::{PolicyEngine, Profile, RiskTier};
use impkeeper_storage::{
    ActionOutput, ActionOutputDraft, AttemptMode, ClaimedTask, ContextEntryDraft,
    CostEvidenceDraft, DelegationFence, FinishOutcome, HandoverKind, ImpactAdmissionOutcome,
    JournalEntry, JournalState, LeaseProof, NewEffect, StepKind, StepOutcomeInput, StorageError,
    Task, TaskHandover,
};
use serde::Serialize;
use serde_json::{Value, json};
use thiserror::Error;

use crate::failover::{RouteGateError, effective_route_requirements, gate_now, route_gate};
use crate::worktree::{allocate_task_worktree, bounded_worktree_diff, patch_change_id};
use crate::{
    CheckpointDraft, FailoverHandoverBuildFields, FailoverHandoverFields, FailoverResolution,
    FinishRequest, ImpactActionDraft, MAX_QUOTA_LIST, Orchestrator, OrchestratorError,
    ProviderFailureDraft, ProviderFailureInput, TaskAuthorityRefs, TaskDispatch, WaitRequest,
    route_breaker_key,
};

mod claim_cancel;

use claim_cancel::{ClaimCancel, finish_cancelled};

/// Version of the headless runner contract.
pub const RUNNER_CONTRACT_VERSION: u32 = 45;
/// Fixed durable call id of a replayed confirmed patch receipt (FT-04a).
pub const PATCH_CALL_ID: &str = "synpatch01";
/// Fixed number of durable per-call journal slots of one attempt (the fixed
/// multi-read turn cap): slot 1 uses the attempt read key and durable call ID
/// `synread01`, slot k uses the key suffix and durable call ID `synreadNN`.
const MAX_DURABLE_CALLS: u32 = MAX_REPOSITORY_READ_CALLS as u32;
/// Fixed runner action token for the retained handover context delivered to
/// the target model (Round 26 compression compatibility, ADR 0200).
pub const RUNNER_HANDOVER_CONTEXT_ACTION: &str = "handover_context";
/// Bound passed to the action-output filter for the rendered handover context:
/// the filter maximum, so a bounded canonical snapshot is never truncated.
const RUNNER_HANDOVER_CONTEXT_MAX_BYTES: usize = MAX_FILTER_BYTES;
/// Fixed label of the Q76 path when the suppressed uncompressed handover
/// context exceeds the filter bound.
const HANDOVER_CONTEXT_TOO_LARGE: &str = "handover_context_too_large";
/// Fixed prefix of the context message delivered ahead of the goal.
const HANDOVER_CONTEXT_PREFIX: &str = "Retained context from the handover snapshot:\n";
/// Synthetic account id used by the loopback fixture route.
pub const RUNNER_LOOPBACK_ACCOUNT: &str = "loopback-fixture";
/// Static candidate fields shared by the CLI failover candidates and the
/// service primary-route retry candidate.
pub const FAILOVER_CANDIDATE_CONTEXT_TOKENS: u64 = 200_000;
pub const FAILOVER_CANDIDATE_QUALITY_TIER: u8 = 3;
/// Maximum goal length accepted by the runner and stored in a checkpoint.
pub const MAX_GOAL_CHARS: usize = 512;
const LOOPBACK_CREDENTIAL_REF: &str = "loopback-fixture-key";
const LOOPBACK_CREDENTIAL_VALUE: &str = "loopback-fixture-only";
const MAX_REPORT_NAME_CHARS: usize = 160;
const MAX_TOKEN_CHARS: usize = 64;
const MAX_MODEL_CHARS: usize = 128;
const MAX_IDEM_KEY_CHARS: usize = 256;
const MAX_PROJECT_ROOT_CHARS: usize = 1024;
const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 256;
const TOOL_NAME: &str = "read_test_report";
/// Which read exchange confirmed the attempt's durable effect; selects the
/// step-3 completion checkpoint evidence (report vs repository read) and, for
/// a repository read, the highest confirmed call's durable ID.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfirmedRead {
    Report,
    Repository { last_call: u32 },
    Patch,
    Cargo { last_call: u32 },
}
/// Fixed reason used when an unconfirmed dispatched read has no authoritative
/// read-back source on restart.
const READ_BACK_UNAVAILABLE: &str = "read_back_unavailable";
/// Next step of the checkpoint saved before the read approval is requested.
pub(crate) const READ_NEXT_STEP: &str = "read the bound test report and verify the citation";
const SAFE_POINT_FRESH_STEPS: [i64; 2] = [1, 2];
const SAFE_POINT_CONTINUE_STEPS: [i64; 2] = [2, 3];
const EMERGENCY_STOP_LABELS: [&str; 2] = ["emergency_stop_active", "emergency_stop_not_released"];

struct ArcClock(Arc<dyn Clock>);

impl Clock for ArcClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

/// Fixed consent gate for the loopback fixture route: only the requested
/// official openai-compatible model of the fixture account is enabled.
struct LoopbackFixtureGate {
    model_id: String,
    model_version: String,
}

impl ProviderRuntimeGate for LoopbackFixtureGate {
    fn is_model_enabled(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> bool {
        provider == ProviderKind::OpenAiCompatible
            && account_id == RUNNER_LOOPBACK_ACCOUNT
            && model_id == self.model_id
            && model_version == self.model_version
    }

    fn experimental_opt_in(&self, _provider: ProviderKind, _account_id: &str) -> bool {
        false
    }

    fn project_constraints(&self, _project_id: &str) -> Option<ProjectConstraints> {
        None
    }

    /// The fixture endpoint is loopback-only, so nothing leaves the host.
    fn disclosure_profile(
        &self,
        _provider: ProviderKind,
        _account_id: &str,
        _model_id: &str,
        _model_version: &str,
    ) -> Option<DisclosureProfile> {
        Some(DisclosureProfile {
            region: "local".into(),
            retention: "none".into(),
            training_use: "none".into(),
            source: "built-in loopback fixture".into(),
            source_date: "2026-12-29".into(),
        })
    }
}

fn runner_capabilities() -> ModelCapabilities {
    ModelCapabilities {
        streaming: true,
        tools: true,
        modalities: vec![Modality::Text],
        structured_outputs: StructuredOutputSupport::JsonObject,
        ..ModelCapabilities::default()
    }
}

/// Explicit provider route of one runner invocation (loopback HTTP, literal
/// loopback HTTPS or a configured production HTTPS endpoint, matched to
/// `RunnerProviderAuth`).
#[derive(Debug, Clone)]
pub struct RunnerRoute<'a> {
    pub base_url: &'a str,
    pub model_id: &'a str,
    pub model_version: &'a str,
    pub max_output_tokens: Option<u32>,
}

/// Explicit route entry resolving a selected failover target to a route
/// endpoint and broker credential reference (loopback HTTP or, with
/// `BrokerHttps`, a configured production HTTPS endpoint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerFailoverRoute<'a> {
    pub provider: ProviderKind,
    pub account_id: &'a str,
    pub model: &'a str,
    pub model_version: &'a str,
    pub base_url: &'a str,
    pub credential_ref: &'a str,
}

/// Bounded host-supplied failover configuration of one runner invocation.
#[derive(Clone)]
pub struct RunnerFailover<'a> {
    pub source_provider: ProviderKind,
    pub source_session: &'a str,
    pub target_session: &'a str,
    pub actor: &'a str,
    pub decision_note: &'a str,
    pub candidates: &'a [RouteCandidate],
    pub requirements: &'a RouteRequirements,
    /// Require explicit request opt-in and allow stored billing policy to narrow it.
    /// Other hosts can set this to false to retain request-scope precedence.
    pub require_paid_fallback_opt_in: bool,
    pub routes: &'a [RunnerFailoverRoute<'a>],
    pub breaker_failure_threshold: u32,
    pub breaker_open_duration_s: i64,
    pub wait_policy: &'a BackoffPolicy,
    pub wait_attempt: u32,
    pub wait_limit_seconds: i64,
    pub wait_resume_policy: ResumePolicy,
    pub rotation_tokens_before: u64,
    pub rotation_tokens_after: u64,
    pub target_context_tokens: u64,
}

impl std::fmt::Debug for RunnerFailover<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunnerFailover")
            .field("source_provider", &self.source_provider)
            .field("routes", &self.routes.len())
            .field("candidates", &self.candidates.len())
            .finish_non_exhaustive()
    }
}

/// Provider credential and consent boundary of one runner invocation.
#[derive(Clone)]
pub enum RunnerProviderAuth {
    /// Synthetic loopback fixture credential (`loopback-fixture-only`) and the
    /// fixed loopback consent gate; no vault, broker or registry is involved.
    LoopbackFixture,
    /// WP02 broker credential source over the unlocked vault and a
    /// caller-supplied WP03 runtime gate (for example the capability registry)
    /// on the same loopback fixture HTTP transport.
    Broker {
        broker: Arc<Broker>,
        gate: Arc<dyn ProviderRuntimeGate>,
        account_id: String,
        credential_ref: String,
    },
    /// WP02 broker and WP03 gate over verified HTTPS on literal IPv4 loopback.
    /// Neither the CLI nor the HTTP failover runner uses this mode.
    BrokerLoopbackTls {
        broker: Arc<Broker>,
        gate: Arc<dyn ProviderRuntimeGate>,
        account_id: String,
        credential_ref: String,
        transport: LiveHttpsTransport,
    },
    /// WP02 broker and WP03 gate over verified HTTPS to a configured route
    /// endpoint (DNS hostname or IP literal, optional port defaulting to 443).
    /// The host supplies the trusted transport; the CLI exposes no flag for it.
    BrokerHttps {
        broker: Arc<Broker>,
        gate: Arc<dyn ProviderRuntimeGate>,
        account_id: String,
        credential_ref: String,
        transport: LiveHttpsTransport,
    },
}

impl std::fmt::Debug for RunnerProviderAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LoopbackFixture => f.write_str("LoopbackFixture"),
            Self::Broker {
                account_id,
                credential_ref,
                ..
            } => f
                .debug_struct("Broker")
                .field("account_id", account_id)
                .field("credential_ref", credential_ref)
                .finish_non_exhaustive(),
            Self::BrokerLoopbackTls { .. } => {
                f.debug_struct("BrokerLoopbackTls").finish_non_exhaustive()
            }
            Self::BrokerHttps { .. } => f.debug_struct("BrokerHttps").finish_non_exhaustive(),
        }
    }
}

/// Bounded trusted inputs of one headless runner invocation.
#[derive(Debug, Clone)]
pub struct RunnerRequest<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub goal: &'a str,
    pub project_root: &'a Path,
    pub report: &'a str,
    pub owner: &'a str,
    pub lease_seconds: u32,
    pub tool_deadline_seconds: Option<u32>,
    pub approve_read: bool,
    pub route: RunnerRoute<'a>,
    pub provider_auth: RunnerProviderAuth,
    pub failover: Option<RunnerFailover<'a>>,
}

/// Host-supplied isolated task worktree configuration (FT-04a): the
/// controlled location outside the checkout and the checkout base commit.
#[derive(Debug, Clone, Copy)]
pub struct WorktreeConfig<'a> {
    pub location_root: &'a Path,
    pub base_commit: &'a str,
    /// Host-supplied sandboxed shell worker executable used by the FT-04b
    /// `run_cargo_command` tool inside the task worktree.
    pub shell_worker: &'a Path,
}

/// Fixed-key serializable result of one runner invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunnerOutcome {
    pub contract_version: u32,
    pub project_id: String,
    pub task_id: String,
    pub outcome: &'static str,
    pub status: Option<String>,
    pub reason: Option<String>,
    pub wait_reason: Option<String>,
    pub answer: Option<String>,
    pub task_version: Option<u32>,
    pub lease_epoch: Option<u32>,
    pub checkpoints: u32,
    pub checkpoint_version: Option<u32>,
    pub journal_state: Option<&'static str>,
    pub provider_turns: u32,
    pub tool_dispatched: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub injected_quota: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub injected_quota_request: Option<u32>,
    /// Provider turns whose reported token usage could not be stored as cost
    /// evidence. The turn is never repeated; a non-zero value means
    /// `usage-report` is short by that many records.
    #[serde(skip_serializing_if = "is_zero")]
    pub usage_unrecorded: u32,
    /// Fixed label of the first refused or failed usage write.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_unrecorded_label: Option<&'static str>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl RunnerOutcome {
    fn base(request: &RunnerRequest<'_>) -> Self {
        Self {
            contract_version: RUNNER_CONTRACT_VERSION,
            project_id: request.project_id.to_string(),
            task_id: request.task_id.to_string(),
            outcome: "failed",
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
}

#[derive(Debug, Error)]
pub enum RunnerError {
    #[error("invalid runner input: {0}")]
    InvalidInput(&'static str),
    #[error("task is not queued")]
    TaskNotQueued,
    #[error("approval error")]
    Approval,
    #[error("orchestrator error: {0}")]
    Orchestrator(#[from] OrchestratorError),
    #[error("storage error: {0}")]
    Storage(#[from] StorageError),
}

impl RunnerError {
    /// Fixed label exported to callers; no free-form text crosses the boundary.
    pub fn label(&self) -> &'static str {
        match self {
            Self::InvalidInput(label) => label,
            Self::TaskNotQueued => "task_not_queued",
            Self::Approval => "approval_error",
            Self::Orchestrator(error) => error.label(),
            Self::Storage(error) => storage_label(error),
        }
    }
}

fn storage_label(error: &StorageError) -> &'static str {
    match error {
        StorageError::TaskNotFound { .. } => "task_not_found",
        StorageError::VersionConflict { .. } => "version_conflict",
        StorageError::StaleLease { .. } => "stale_lease",
        StorageError::LeaseExpired { .. } => "lease_expired",
        StorageError::LeaseNotFound { .. } => "lease_not_found",
        StorageError::JournalConflict { .. } => "journal_conflict",
        StorageError::Redaction(_) => "redaction_failed",
        StorageError::InvalidTaskTransition { .. } => "invalid_transition",
        StorageError::Emergency(label) => label,
        StorageError::SetupIncomplete => "setup.incomplete",
        _ => "storage_error",
    }
}

fn is_safe_point_refusal(label: &str) -> bool {
    EMERGENCY_STOP_LABELS.contains(&label)
        || matches!(label, "steering_invalidated" | "approval_invalidated")
}

fn steering_step_label(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    steps: &[i64],
) -> Result<Option<&'static str>, RunnerError> {
    let records = orch
        .database()
        .list_steering(request.project_id, request.task_id)?;
    if records.iter().any(|record| {
        record
            .invalidated_steps
            .iter()
            .any(|step| steps.contains(step))
    }) {
        return Ok(Some("steering_invalidated"));
    }
    Ok(None)
}

fn safe_point_label(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    steps: &[i64],
    approval_id: Option<&str>,
) -> Result<Option<&'static str>, RunnerError> {
    if let Some(label) = orch
        .database()
        .emergency_start_block(request.project_id, request.task_id)?
    {
        return Ok(Some(label));
    }
    let records = orch
        .database()
        .list_steering(request.project_id, request.task_id)?;
    if let Some(approval_id) = approval_id
        && records.iter().any(|record| {
            record
                .invalidated_approvals
                .iter()
                .any(|id| id == approval_id)
        })
    {
        return Ok(Some("approval_invalidated"));
    }
    if records.iter().any(|record| {
        record
            .invalidated_steps
            .iter()
            .any(|step| steps.contains(step))
    }) {
        return Ok(Some("steering_invalidated"));
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn block_at_safe_point(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    reason: &'static str,
    claimed: Option<&ClaimedTask>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    idem_key: &str,
    mut out: RunnerOutcome,
) -> Result<RunnerOutcome, RunnerError> {
    let blocked: Result<Task, RunnerError> = (|| {
        Ok(if EMERGENCY_STOP_LABELS.contains(&reason) {
            let version = task_version(orch, request)?;
            orch.block(
                request.project_id,
                request.task_id,
                version,
                reason,
                clock.as_ref(),
                redactor,
            )?
        } else {
            let source = claimed.ok_or(RunnerError::InvalidInput("steering_invalidated"))?;
            let current = current_task(orch, request.project_id, request.task_id)?;
            let mut refreshed = source.clone();
            refreshed.task.version = current.version;
            let fence = DelegationFence::from_claim(&refreshed)?;
            orch.database_mut()
                .block_delegation_parent(fence, reason, clock.as_ref(), redactor)?
        })
    })();
    let blocked = match blocked {
        Ok(task) => task,
        Err(RunnerError::Storage(error))
        | Err(RunnerError::Orchestrator(OrchestratorError::Storage(error)))
            if claimed
                .map(|claim| claim_released(orch, request, claim.lease.lease_epoch, &error))
                .transpose()?
                == Some(true) =>
        {
            return released_outcome(orch, request, out, idem_key);
        }
        Err(error) => return Err(error),
    };
    out.outcome = "failed";
    out.reason = Some(reason.to_string());
    out.status = Some(blocked.status.as_str().to_string());
    out.task_version = Some(blocked.version);
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    Ok(out)
}

fn valid_token(label: &'static str, value: &str, max: usize) -> Result<(), RunnerError> {
    if value.is_empty()
        || value.len() > max
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(RunnerError::InvalidInput(label));
    }
    Ok(())
}

fn valid_model_text(label: &'static str, value: &str) -> Result<(), RunnerError> {
    if value.is_empty()
        || value.len() > MAX_MODEL_CHARS
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(RunnerError::InvalidInput(label));
    }
    Ok(())
}

fn valid_report_name(name: &str) -> Result<(), RunnerError> {
    if name.is_empty()
        || name.len() > MAX_REPORT_NAME_CHARS
        || name.starts_with('/')
        || name.split('/').any(|segment| {
            segment.is_empty()
                || segment == "."
                || segment == ".."
                || !segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
    {
        return Err(RunnerError::InvalidInput("report"));
    }
    Ok(())
}

fn valid_loopback_base_url_label(base_url: &str, label: &'static str) -> Result<(), RunnerError> {
    valid_loopback_endpoint(base_url, label, false)
}

fn valid_production_https_endpoint(base_url: &str, label: &'static str) -> Result<(), RunnerError> {
    let bad = || RunnerError::InvalidInput(label);
    let rest = base_url.strip_prefix("https://").ok_or_else(bad)?;
    if base_url.len() > MAX_MODEL_CHARS
        || rest.is_empty()
        || !base_url.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b':' | b'/' | b'.' | b'_' | b'-' | b'[' | b']' | b'~')
        })
    {
        return Err(bad());
    }
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return Err(bad());
    }
    let (host, port_text, bracketed_ipv6) = if let Some(stripped) = authority.strip_prefix('[') {
        let (inner, tail) = stripped.split_once(']').ok_or_else(bad)?;
        if inner.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(bad());
        }
        let port = match tail {
            "" => None,
            tail => Some(tail.strip_prefix(':').ok_or_else(bad)?),
        };
        (inner, port, true)
    } else {
        if authority.contains('[') || authority.contains(']') {
            return Err(bad());
        }
        match authority.split_once(':') {
            Some((host, port)) => {
                if port.contains(':') {
                    return Err(bad());
                }
                (host, Some(port), false)
            }
            None => (authority, None, false),
        }
    };
    if let Some(text) = port_text {
        let port: u16 = text.parse().map_err(|_| bad())?;
        if port == 0 {
            return Err(bad());
        }
    }
    if !bracketed_ipv6 && !valid_dns_host(host) {
        return Err(bad());
    }
    Ok(())
}

fn valid_dns_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty() && !label.starts_with('-') && !label.ends_with('-') && label.len() <= 63
    })
}

fn valid_loopback_endpoint(
    base_url: &str,
    label: &'static str,
    tls: bool,
) -> Result<(), RunnerError> {
    let rest = base_url
        .strip_prefix(if tls { "https://" } else { "http://" })
        .ok_or(RunnerError::InvalidInput(label))?;
    if base_url.len() > MAX_MODEL_CHARS
        || !base_url.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b':' | b'/' | b'.' | b'_' | b'-' | b'[' | b']' | b'~')
        })
    {
        return Err(RunnerError::InvalidInput(label));
    }
    let authority = rest.split('/').next().unwrap_or("");
    let (host, port) = if let Some(port) = authority.strip_prefix("[::1]:") {
        ("[::1]", port)
    } else {
        authority
            .rsplit_once(':')
            .ok_or(RunnerError::InvalidInput(label))?
    };
    let port: u16 = port.parse().map_err(|_| RunnerError::InvalidInput(label))?;
    let allowed_host = host == "127.0.0.1" || (!tls && matches!(host, "localhost" | "[::1]"));
    if port == 0 || !allowed_host {
        return Err(RunnerError::InvalidInput(label));
    }
    Ok(())
}

fn valid_failover(
    failover: &RunnerFailover<'_>,
    primary_account: &str,
    primary_model: &str,
    production_https: bool,
) -> Result<(), RunnerError> {
    let bad = || RunnerError::InvalidInput("failover_config");
    valid_token("failover_config", failover.source_session, MAX_TOKEN_CHARS)?;
    valid_token("failover_config", failover.target_session, MAX_TOKEN_CHARS)?;
    valid_token("failover_config", failover.actor, MAX_TOKEN_CHARS)?;
    if failover.source_provider != ProviderKind::OpenAiCompatible
        || failover.decision_note.is_empty()
        || failover.decision_note.chars().count() > 256
        || failover.decision_note.chars().any(char::is_control)
        || failover.breaker_failure_threshold == 0
        || failover.breaker_failure_threshold > 1_000
        || failover.breaker_open_duration_s <= 0
        || failover.breaker_open_duration_s > 86_400
        || failover.wait_attempt > 1_000_000
        || failover.wait_limit_seconds <= 0
        || failover.wait_limit_seconds > 86_400
        || failover.rotation_tokens_before > MAX_CONTEXT_RESOURCE_TOKENS
        || failover.rotation_tokens_after > failover.rotation_tokens_before
        || failover.target_context_tokens == 0
        || failover.target_context_tokens > MAX_CONTEXT_RESOURCE_TOKENS
        || failover.candidates.is_empty()
        || failover.candidates.len() > 64
        || failover.routes.is_empty()
        || failover.routes.len() > 16
    {
        return Err(bad());
    }
    for route in failover.routes {
        if route.provider != ProviderKind::OpenAiCompatible {
            return Err(bad());
        }
        valid_token("failover_config", route.account_id, MAX_TOKEN_CHARS)?;
        valid_token("failover_config", route.credential_ref, MAX_TOKEN_CHARS)?;
        if !valid_failover_model(route.model)
            || !breaker_key_is_token(&route_breaker_key(
                route.provider,
                route.account_id,
                route.model,
            ))
        {
            return Err(bad());
        }
        valid_model_text("failover_config", route.model_version)?;
        if production_https {
            valid_production_https_endpoint(route.base_url, "failover_config")?;
        } else {
            valid_loopback_base_url_label(route.base_url, "failover_config")?;
        }
    }
    for (index, route) in failover.routes.iter().enumerate() {
        if failover.routes[..index]
            .iter()
            .any(|earlier| earlier.provider == route.provider && earlier.model == route.model)
        {
            return Err(bad());
        }
    }
    for candidate in failover.candidates {
        let routed = failover.routes.iter().any(|route| {
            route.provider == candidate.provider
                && route.account_id == candidate.account_id
                && route.model == candidate.model
                && route.model_version == candidate.model_version
        });
        if !routed {
            return Err(bad());
        }
    }
    for route in failover.routes {
        let candidate = failover.candidates.iter().any(|candidate| {
            candidate.provider == route.provider
                && candidate.account_id == route.account_id
                && candidate.model == route.model
                && candidate.model_version == route.model_version
        });
        if !candidate {
            return Err(bad());
        }
    }
    if !valid_failover_model(primary_model) {
        return Err(bad());
    }
    let breaker_key = route_breaker_key(failover.source_provider, primary_account, primary_model);
    if !breaker_key_is_token(&breaker_key) {
        return Err(bad());
    }
    Ok(())
}

fn breaker_key_is_token(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

/// Model names used by the failover decision and handover target must satisfy
/// the storage route-token rule.
fn valid_failover_model(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_MODEL_CHARS
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

/// Canonical absolute project root bound into the approval scope. The
/// directory basename must equal the project id so an approved read cannot
/// silently target another project's directory.
pub(crate) fn canonical_project_root(request: &RunnerRequest<'_>) -> Result<String, RunnerError> {
    let canonical = std::fs::canonicalize(request.project_root)
        .map_err(|_| RunnerError::InvalidInput("project_root"))?;
    if !canonical.is_dir() {
        return Err(RunnerError::InvalidInput("project_root"));
    }
    if canonical.file_name().and_then(|name| name.to_str()) != Some(request.project_id) {
        return Err(RunnerError::InvalidInput("project_root"));
    }
    let text = canonical
        .to_str()
        .ok_or(RunnerError::InvalidInput("project_root"))?
        .to_string();
    if text.is_empty() || text.len() > MAX_PROJECT_ROOT_CHARS || text.chars().any(char::is_control)
    {
        return Err(RunnerError::InvalidInput("project_root"));
    }
    Ok(text)
}

/// Validates the operator production-HTTPS route fields before any CLI store
/// or database is opened; shares the runner validation rules.
pub fn validate_production_route(
    base_url: &str,
    model_id: &str,
    model_version: &str,
    account_id: &str,
    credential_ref: &str,
) -> Result<(), RunnerError> {
    valid_production_https_endpoint(base_url, "base_url")?;
    valid_model_text("model_id", model_id)?;
    valid_model_text("model_version", model_version)?;
    valid_token("provider_auth", account_id, MAX_TOKEN_CHARS)?;
    valid_token("provider_auth", credential_ref, MAX_TOKEN_CHARS)?;
    Ok(())
}

/// Validates a host failover configuration for the production HTTPS broker
/// route with the runner `failover_config` rules, without any network I/O or
/// write, so a CLI can refuse an invalid operator route file before any store
/// or database is opened. `validate_request` repeats the same checks (plus the
/// goal-dependent context floor) as the inner guard.
pub fn validate_production_failover(
    failover: &RunnerFailover<'_>,
    primary_account: &str,
    primary_model: &str,
) -> Result<(), RunnerError> {
    valid_token("provider_auth", primary_account, MAX_TOKEN_CHARS)?;
    valid_failover(failover, primary_account, primary_model, true)
}

/// Validates every bounded runner input without creating, claiming or writing anything.
pub fn validate_request(request: &RunnerRequest<'_>) -> Result<(), RunnerError> {
    valid_token("project_id", request.project_id, MAX_TOKEN_CHARS)?;
    valid_token("task_id", request.task_id, MAX_TOKEN_CHARS)?;
    valid_token("owner", request.owner, MAX_TOKEN_CHARS)?;
    if request.goal.is_empty()
        || request.goal.chars().count() > MAX_GOAL_CHARS
        || request.goal.chars().any(char::is_control)
    {
        return Err(RunnerError::InvalidInput("goal"));
    }
    valid_report_name(request.report)?;
    if request.lease_seconds == 0 || request.lease_seconds > 3600 {
        return Err(RunnerError::InvalidInput("lease_seconds"));
    }
    if request.tool_deadline_seconds == Some(0) {
        return Err(RunnerError::InvalidInput("tool_deadline_seconds"));
    }
    if request.project_id.len() + request.task_id.len() + 40 > MAX_IDEM_KEY_CHARS {
        return Err(RunnerError::InvalidInput("idem_key"));
    }
    canonical_project_root(request)?;
    let production_https = matches!(
        request.provider_auth,
        RunnerProviderAuth::BrokerHttps { .. }
    );
    let tls = matches!(
        request.provider_auth,
        RunnerProviderAuth::BrokerLoopbackTls { .. }
    );
    if production_https {
        valid_production_https_endpoint(request.route.base_url, "base_url")?;
    } else {
        valid_loopback_endpoint(request.route.base_url, "base_url", tls)?;
    }
    valid_model_text("model_id", request.route.model_id)?;
    valid_model_text("model_version", request.route.model_version)?;
    if matches!(request.route.max_output_tokens, Some(0)) {
        return Err(RunnerError::InvalidInput("max_output_tokens"));
    }
    if let RunnerProviderAuth::Broker {
        account_id,
        credential_ref,
        ..
    }
    | RunnerProviderAuth::BrokerLoopbackTls {
        account_id,
        credential_ref,
        ..
    }
    | RunnerProviderAuth::BrokerHttps {
        account_id,
        credential_ref,
        ..
    } = &request.provider_auth
    {
        valid_token("provider_auth", account_id, MAX_TOKEN_CHARS)?;
        valid_token("provider_auth", credential_ref, MAX_TOKEN_CHARS)?;
    }
    if let Some(failover) = &request.failover {
        let primary_account = match &request.provider_auth {
            RunnerProviderAuth::LoopbackFixture => RUNNER_LOOPBACK_ACCOUNT,
            RunnerProviderAuth::Broker { account_id, .. }
            | RunnerProviderAuth::BrokerHttps { account_id, .. } => account_id.as_str(),
            RunnerProviderAuth::BrokerLoopbackTls { .. } => {
                return Err(RunnerError::InvalidInput("failover_config"));
            }
        };
        valid_failover(
            failover,
            primary_account,
            request.route.model_id,
            production_https,
        )?;
        // The canonical snapshot always holds at least the `objective` entry
        // (kind 9 bytes plus the goal bytes), so a smaller capacity can never
        // hold the protected context floor.
        if failover.target_context_tokens < 9 + request.goal.len() as u64 {
            return Err(RunnerError::InvalidInput("failover_config"));
        }
    }
    Ok(())
}

fn redaction_would_change(redactor: &dyn PayloadRedactor, value: &Value) -> bool {
    match redactor.redact(value) {
        Ok(redacted) => &redacted != value,
        Err(_) => true,
    }
}

pub(crate) fn approval_scope(request: &RunnerRequest<'_>, project_root: &str) -> ApprovalScope {
    ApprovalScope {
        project_id: request.project_id.to_string(),
        task_id: request.task_id.to_string(),
        tool: TOOL_NAME.to_string(),
        operation: TOOL_NAME.to_string(),
        target: format!("{}:{}", request.project_id, request.report),
        parameters: json!({
            "project": request.project_id,
            "project_root": project_root,
            "report": request.report,
        }),
        credential_scope: Vec::new(),
        risk: RiskTier::R0Observe,
    }
}

pub(crate) fn provider_failure(err: &ProviderError) -> (ErrorKind, &'static str) {
    match err {
        ProviderError::WaitingForCredential => (ErrorKind::AuthExpired, "credential"),
        ProviderError::CredentialUnavailable => {
            (ErrorKind::InvalidRequest, "credential_unavailable")
        }
        ProviderError::ConsentRequired => (ErrorKind::InvalidRequest, "consent_required"),
        ProviderError::ExperimentalOptInRequired => {
            (ErrorKind::InvalidRequest, "experimental_opt_in_required")
        }
        ProviderError::ProjectPolicyDenied(_) => {
            (ErrorKind::InvalidRequest, "provider_policy_denied")
        }
        ProviderError::DisclosureRefused(label) => (ErrorKind::InvalidRequest, label),
        ProviderError::PinnedModelMismatch => (ErrorKind::InvalidRequest, "pinned_model_mismatch"),
        ProviderError::UnsupportedFeature(_) => (ErrorKind::InvalidRequest, "unsupported_feature"),
        ProviderError::RequestInvalid(_) => (ErrorKind::InvalidRequest, "invalid_request"),
        ProviderError::TransportDenied(_) => (ErrorKind::Disconnected, "transport_denied"),
        ProviderError::Adapter(_) => (ErrorKind::InvalidRequest, "adapter_error"),
        ProviderError::Credential(_) => (ErrorKind::InvalidRequest, "credential_denied"),
    }
}

fn current_task(orch: &Orchestrator, project_id: &str, task_id: &str) -> Result<Task, RunnerError> {
    Ok(orch.database().get_task(project_id, task_id)?)
}

fn journal_state(
    orch: &Orchestrator,
    project_id: &str,
    task_id: &str,
    idem_key: &str,
) -> Option<&'static str> {
    orch.database()
        .get_journal(idem_key)
        .ok()
        .filter(|entry| entry.project_id == project_id && entry.task_id == task_id)
        .map(|entry| entry.state.as_str())
}

fn outcome_journal_state(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    task: &Task,
) -> Option<&'static str> {
    let own = attempt_journal_states(orch, request, task.attempt);
    if let Some(state) = settled_journal_state(&own) {
        return Some(state);
    }
    if let Some(state) = attempt_patch_state(orch, request, task.attempt) {
        return Some(state);
    }
    if let Some(state) = attempt_cargo_state(orch, request, task.attempt) {
        return Some(state);
    }
    if task.attempt > 1
        && handover_attempt(orch, request, task)
            .ok()
            .flatten()
            .is_some()
    {
        let source = attempt_journal_states(orch, request, task.attempt - 1);
        if let Some(state) = settled_journal_state(&source) {
            return Some(state);
        }
        if let Some(state) = attempt_patch_state(orch, request, task.attempt - 1) {
            return Some(state);
        }
        return attempt_cargo_state(orch, request, task.attempt - 1);
    }
    None
}

fn outcome_status(orch: &Orchestrator, project_id: &str, task_id: &str) -> Option<String> {
    orch.database()
        .get_task(project_id, task_id)
        .ok()
        .map(|task| task.status.as_str().to_string())
}

fn read_idem_key(request: &RunnerRequest<'_>, attempt: u32) -> String {
    format!(
        "{}:{}:attempt{}:{}",
        request.project_id, request.task_id, attempt, TOOL_NAME
    )
}

/// Durable per-call ID of the 1-based read call `index` of one attempt:
/// `synread01`, `synread02`, ... Nine ASCII alphanumerics, the strictest
/// provider tool-call id format.
fn durable_call_id(index: u32) -> String {
    format!("synread{index:02}")
}

/// 1-based call index of a durable call ID (`synreadNN`); any non-matching ID
/// falls back to call 1.
fn durable_call_index(call_id: &str) -> u32 {
    call_id
        .strip_prefix("synread")
        .and_then(|suffix| suffix.parse::<u32>().ok())
        .filter(|index| *index >= 1)
        .unwrap_or(1)
}

/// Per-call journal key of read call `index` of one attempt. Slot 1 keeps the
/// FT-01 attempt read key; each further call gets its own key suffix so two
/// calls to the same tool never collide.
fn read_call_idem_key(request: &RunnerRequest<'_>, attempt: u32, index: u32) -> String {
    let base = read_idem_key(request, attempt);
    if index <= 1 {
        base
    } else {
        format!("{base}:{}", durable_call_id(index))
    }
}

/// Fixed journal key of the single patch effect of one attempt (FT-04a).
fn patch_idem_key(request: &RunnerRequest<'_>, attempt: u32) -> String {
    format!(
        "{}:{}:attempt{}:{}",
        request.project_id, request.task_id, attempt, APPLY_REPOSITORY_PATCH_TOOL
    )
}

/// Fixed journal payload of the patch effect of one attempt.
fn patch_payload(request: &RunnerRequest<'_>) -> Value {
    json!({"project": request.project_id, "report": request.report})
}

/// Per-call journal key of Cargo command call `index` of one attempt: slot 1
/// keeps `{project}:{task}:attempt{n}:run_cargo_command`, each further call
/// gets its durable call-id suffix so two commands never collide.
fn cargo_idem_key(request: &RunnerRequest<'_>, attempt: u32, index: u32) -> String {
    let base = format!(
        "{}:{}:attempt{}:{}",
        request.project_id, request.task_id, attempt, RUN_CARGO_COMMAND_TOOL
    );
    if index <= 1 {
        base
    } else {
        format!("{base}:{}", cargo_call_id(index))
    }
}

/// Fixed journal payload of one Cargo command call of an attempt.
fn cargo_payload(request: &RunnerRequest<'_>, index: u32, mode: &str) -> Value {
    json!({
        "project": request.project_id,
        "report": request.report,
        "call": cargo_call_id(index),
        "command": cargo_shell_command(mode),
    })
}

/// Shell command name of one Cargo tool mode.
fn cargo_shell_command(mode: &str) -> &'static str {
    if mode == "test" {
        "cargo-test"
    } else {
        "cargo-build"
    }
}

/// Verified Cargo outcome of one completed shell command evidence object.
fn cargo_outcome_from_evidence(mode: &str, evidence: &Value) -> Option<CargoCommandOutcome> {
    if evidence.get("toolchain").and_then(Value::as_str) != Some("cargo") {
        return None;
    }
    let outcome = CargoCommandOutcome {
        command: mode.to_string(),
        status: evidence.get("status")?.as_str()?.to_string(),
        compiled: evidence.get("compiled")?.as_bool()?,
        passed: evidence.get("passed")?.as_bool()?,
        exit_code: evidence.get("exit_code")?.as_i64()?,
        diagnostics: evidence.get("diagnostics")?.as_str()?.to_string(),
        diagnostics_bytes: evidence.get("diagnostics_bytes")?.as_u64()?,
        diagnostics_truncated: evidence.get("diagnostics_truncated")?.as_bool()?,
    };
    outcome.is_valid().then_some(outcome)
}

/// Fixed runner refusal label of a failed or denied shell report of the Cargo
/// command tool; unknown reasons stay a generic fixed label.
fn cargo_refusal_label(label: Option<&str>) -> &'static str {
    match label {
        Some("toolchain_unavailable") => "toolchain_unavailable",
        Some("toolchain_timeout") => "toolchain_timeout",
        Some("output_oversize") => "output_oversize",
        Some("resource_limit_exceeded") => "resource_limit_exceeded",
        Some("task_dispatch_replayed") => "task_dispatch_replayed",
        Some("lease_expired") => "lease_expired",
        Some("stale_lease") => "stale_lease",
        Some("lease_lost") => "lease_lost",
        Some("steering_invalidated") => "steering_invalidated",
        Some("task_dispatch_invalid") => "task_dispatch_invalid",
        Some("emergency_stop_active") => "emergency_stop_active",
        Some("emergency_stop_not_released") => "emergency_stop_not_released",
        Some("autonomy_unavailable") => "autonomy_unavailable",
        Some("approval_required") => "approval_required",
        Some("approval_invalid") => "approval_invalid",
        Some("approval_consumed") => "approval_consumed",
        Some("task_dispatch_scope") => "task_dispatch_scope",
        Some("task_dispatch_impact_wait") => "task_dispatch_impact_wait",
        Some("project_policy_denied") => "project_policy_denied",
        Some("cross_project") => "cross_project",
        Some("isolation_unavailable") => "isolation_unavailable",
        Some("command_denied") => "command_denied",
        Some("argument_invalid") => "argument_invalid",
        Some("invalid_operation") => "invalid_operation",
        Some("task_dispatch_pool") => "task_dispatch_pool",
        _ => "cargo_command_failed",
    }
}

/// File edit of one validated patch file for the existing file-change gate.
fn patch_edit(file: &WorkspacePatchFile) -> crate::FileEdit<'_> {
    match file.kind {
        WorkspacePatchKind::Create => {
            crate::FileEdit::Create(file.content.as_deref().unwrap_or_default().as_bytes())
        }
        WorkspacePatchKind::Replace => {
            crate::FileEdit::Replace(file.content.as_deref().unwrap_or_default().as_bytes())
        }
        WorkspacePatchKind::Delete => crate::FileEdit::Delete,
    }
}

/// Error label of one orchestrator or storage failure of the patch precheck
/// and apply paths.
fn change_label(error: &OrchestratorError) -> &'static str {
    error.label()
}

fn storage_change_label(error: &StorageError) -> &'static str {
    match error {
        StorageError::FileChange(label) | StorageError::Emergency(label) => label,
        StorageError::StaleLease { .. } => "stale_lease",
        StorageError::LeaseExpired { .. } => "lease_expired",
        StorageError::LeaseNotFound { .. } => "lease_not_found",
        StorageError::VersionConflict { .. } => "version_conflict",
        StorageError::TaskNotFound { .. } => "task_not_found",
        StorageError::ProjectMismatch { .. } => "project_mismatch",
        _ => "storage_error",
    }
}

/// Journal state of the patch row of one attempt, if present.
fn attempt_patch_state(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    attempt: u32,
) -> Option<&'static str> {
    orch.database()
        .get_journal(&patch_idem_key(request, attempt))
        .ok()
        .filter(|entry| entry.project_id == request.project_id && entry.task_id == request.task_id)
        .map(|entry| entry.state.as_str())
}

/// Journal states of the contiguous Cargo command rows of one attempt, in
/// call order.
fn attempt_cargo_states(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    attempt: u32,
) -> Vec<&'static str> {
    let mut states = Vec::new();
    for index in 1..=MAX_CARGO_COMMANDS as u32 {
        let key = cargo_idem_key(request, attempt, index);
        match orch.database().get_journal(&key) {
            Ok(entry)
                if entry.project_id == request.project_id && entry.task_id == request.task_id =>
            {
                states.push(entry.state.as_str());
            }
            _ => break,
        }
    }
    states
}

/// Settled-or-pending journal state of the Cargo command rows of one attempt.
fn attempt_cargo_state(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    attempt: u32,
) -> Option<&'static str> {
    settled_journal_state(&attempt_cargo_states(orch, request, attempt))
}

/// Per-call journal payload of read call `index`: the FT-01 payload for slot 1
/// and an additive durable `call` field for each further call.
fn read_call_payload(request: &RunnerRequest<'_>, index: u32) -> Value {
    if index <= 1 {
        read_payload(request)
    } else {
        json!({
            "project": request.project_id,
            "report": request.report,
            "call": durable_call_id(index),
        })
    }
}

/// Journal states of the existing call slots of one attempt, in call order.
fn attempt_journal_states(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    attempt: u32,
) -> Vec<&'static str> {
    let mut states = Vec::new();
    for index in 1..=MAX_DURABLE_CALLS {
        let key = read_call_idem_key(request, attempt, index);
        match orch.database().get_journal(&key) {
            Ok(entry)
                if entry.project_id == request.project_id && entry.task_id == request.task_id =>
            {
                states.push(entry.state.as_str());
            }
            Ok(_) => break,
            Err(_) => break,
        }
    }
    states
}

fn settled_journal_state(states: &[&'static str]) -> Option<&'static str> {
    if states.is_empty() {
        return None;
    }
    if let Some(pending) = states
        .iter()
        .find(|state| !matches!(**state, "confirmed" | "reconciled"))
    {
        return Some(*pending);
    }
    Some(states[0])
}

/// Durable phase of one claimed task. `Continue` resumes the continuation
/// provider turn from a confirmed read receipt and its step-2 checkpoint;
/// `Finalize` only finishes a task whose step-3 completion checkpoint was
/// already saved.
enum Phase {
    Fresh,
    /// A handover target attempt with no confirmed source-receipt effect
    /// (first-turn provider limit): deliver the retained snapshot and run the
    /// fresh tool loop on the handover route.
    FreshHandover,
    /// The read effect is `dispatched` without a receipt: claim the task first
    /// and then mark the unconfirmed effect uncertain under the claim.
    ReconcileUnconfirmed {
        idem_key: String,
    },
    Continue {
        citation: Citation,
    },
    /// Confirmed or reconciled repository-confined read receipts resume the
    /// continuation provider turn from the retained reads only, replaying each
    /// under its durable call ID.
    ContinueRepository {
        reads: Vec<RetainedRepositoryRead>,
    },
    /// Confirmed or reconciled patch receipt resumes the continuation provider
    /// turn from the retained bounded patch result without a new dispatch or
    /// apply.
    ContinuePatch {
        patch: RepositoryPatchOutcome,
    },
    /// Confirmed or reconciled Cargo command receipts resume the continuation
    /// provider turn from the retained outcomes without running a command.
    ContinueCargo {
        commands: Vec<RetainedCargoCommand>,
    },
    Finalize {
        citation: Citation,
        checkpoint_version: u32,
    },
}

/// Continuation provider turn of the resumed read exchange: the report
/// citation path (`Continue`), the retained repository read
/// (`ContinueRepository`) or the retained worktree patch (`ContinuePatch`).
enum Continuation {
    Report(Citation),
    Repository(Vec<RetainedRepositoryRead>),
    Patch(RepositoryPatchOutcome),
    Cargo(Vec<RetainedCargoCommand>),
}

enum ResumeCheck {
    Phase(Phase),
    Outcome(RunnerOutcome),
}

/// Resolved provider route of the current attempt: the invocation route for an
/// initial or fresh attempt, or the handover target route entry for a
/// `handover` attempt.
pub(crate) struct ActiveRoute {
    pub(crate) base_url: String,
    pub(crate) model_id: String,
    pub(crate) model_version: String,
    pub(crate) account_id: String,
    pub(crate) credential_ref: String,
}

pub(crate) fn primary_active_route(request: &RunnerRequest<'_>) -> ActiveRoute {
    active_route(
        &request.provider_auth,
        request.route.base_url,
        request.route.model_id,
        request.route.model_version,
    )
}

pub(crate) fn active_route(
    auth: &RunnerProviderAuth,
    base_url: &str,
    model_id: &str,
    model_version: &str,
) -> ActiveRoute {
    let (account_id, credential_ref) = match auth {
        RunnerProviderAuth::LoopbackFixture => (
            RUNNER_LOOPBACK_ACCOUNT.to_string(),
            LOOPBACK_CREDENTIAL_REF.to_string(),
        ),
        RunnerProviderAuth::Broker {
            account_id,
            credential_ref,
            ..
        }
        | RunnerProviderAuth::BrokerLoopbackTls {
            account_id,
            credential_ref,
            ..
        }
        | RunnerProviderAuth::BrokerHttps {
            account_id,
            credential_ref,
            ..
        } => (account_id.clone(), credential_ref.clone()),
    };
    ActiveRoute {
        base_url: base_url.to_string(),
        model_id: model_id.to_string(),
        model_version: model_version.to_string(),
        account_id,
        credential_ref,
    }
}

/// Returns the stored handover row when the task's current attempt is a
/// `handover` attempt. Read-only.
fn handover_attempt(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    task: &Task,
) -> Result<Option<TaskHandover>, RunnerError> {
    let attempts = orch
        .database()
        .list_attempts(request.project_id, request.task_id)?;
    let Some(current) = attempts
        .iter()
        .find(|attempt| attempt.attempt_number == task.attempt)
    else {
        return Ok(None);
    };
    if current.mode != AttemptMode::Handover {
        return Ok(None);
    }
    let seq = current
        .handover_seq
        .ok_or(RunnerError::InvalidInput("resume_binding_mismatch"))?;
    let handover = orch
        .list_handovers(request.project_id, request.task_id)?
        .into_iter()
        .find(|handover| handover.handover_seq == seq)
        .ok_or(RunnerError::InvalidInput("resume_binding_mismatch"))?;
    // The runner only resumes failover handover attempts; other handover kinds
    // fail closed rather than being treated as fresh attempts.
    if handover.kind != HandoverKind::Failover {
        return Err(RunnerError::InvalidInput("resume_route_missing"));
    }
    Ok(Some(handover))
}

fn active_route_for_handover(
    request: &RunnerRequest<'_>,
    handover: &TaskHandover,
) -> Result<ActiveRoute, RunnerError> {
    let failover = request
        .failover
        .as_ref()
        .ok_or(RunnerError::InvalidInput("resume_route_missing"))?;
    let route = failover
        .routes
        .iter()
        .find(|route| {
            route.provider.as_str() == handover.target_provider
                && route.model == handover.target_model
        })
        .ok_or(RunnerError::InvalidInput("resume_route_missing"))?;
    let (account_id, credential_ref) = match &request.provider_auth {
        RunnerProviderAuth::LoopbackFixture => (
            RUNNER_LOOPBACK_ACCOUNT.to_string(),
            LOOPBACK_CREDENTIAL_REF.to_string(),
        ),
        RunnerProviderAuth::Broker { .. } | RunnerProviderAuth::BrokerHttps { .. } => (
            route.account_id.to_string(),
            route.credential_ref.to_string(),
        ),
        RunnerProviderAuth::BrokerLoopbackTls { .. } => {
            return Err(RunnerError::InvalidInput("resume_route_missing"));
        }
    };
    Ok(ActiveRoute {
        base_url: route.base_url.to_string(),
        model_id: route.model.to_string(),
        model_version: route.model_version.to_string(),
        account_id,
        credential_ref,
    })
}

fn handover_billing_allowed(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    handover: &TaskHandover,
) -> Result<bool, RunnerError> {
    let failover = request
        .failover
        .as_ref()
        .ok_or(RunnerError::InvalidInput("resume_route_missing"))?;
    let currently_billed = failover.candidates.iter().any(|candidate| {
        candidate.provider.as_str() == handover.target_provider
            && candidate.model == handover.target_model
            && candidate.fallback_billed
    });
    if !currently_billed {
        // A changed route file cannot relabel a previously billed target as
        // free. Decisions identify targets only by provider/model. At the
        // listing bound, newer decisions may also be hidden.
        let decisions = orch.list_failover_decisions(request.project_id, request.task_id)?;
        let recorded_billing = decisions.iter().any(|decision| {
            decision.paid_fallback_billed
                && decision.selected_provider.as_deref() == Some(handover.target_provider.as_str())
                && decision.selected_model.as_deref() == Some(handover.target_model.as_str())
        });
        if !recorded_billing && decisions.len() < MAX_QUOTA_LIST {
            return Ok(true);
        }
    }
    Ok(effective_route_requirements(
        orch.database(),
        request.project_id,
        request.task_id,
        failover.requirements,
        failover.require_paid_fallback_opt_in,
    )?
    .paid_fallback_authorized)
}

/// Agent identity of the headless runner. Stored broker grants and audit rows
/// bind to this exact value, so it keeps the former project name: a new value
/// would make the broker refuse every existing owner grant.
const RUNNER_AGENT: &str = "synapbench-runner";

fn runner_client(
    request: &RunnerRequest<'_>,
    active: &ActiveRoute,
) -> (ProviderClient, CallContext) {
    provider_client(
        &request.provider_auth,
        active,
        request.project_id,
        request.task_id,
    )
}

fn runtime_gate(
    auth: &RunnerProviderAuth,
    model_id: &str,
    model_version: &str,
) -> Arc<dyn ProviderRuntimeGate> {
    match auth {
        RunnerProviderAuth::LoopbackFixture => Arc::new(LoopbackFixtureGate {
            model_id: model_id.to_string(),
            model_version: model_version.to_string(),
        }),
        RunnerProviderAuth::Broker { gate, .. }
        | RunnerProviderAuth::BrokerLoopbackTls { gate, .. }
        | RunnerProviderAuth::BrokerHttps { gate, .. } => Arc::clone(gate),
    }
}

/// Marks every target whose terms do not carry project data, so failover
/// selection and the quota wake never count it.
pub(crate) fn refuse_undisclosed(auth: &RunnerProviderAuth, candidates: &mut [RouteCandidate]) {
    for candidate in candidates {
        let gate = runtime_gate(auth, &candidate.model, &candidate.model_version);
        // The key the call itself is checked under: the runner has one adapter.
        let profile = gate.disclosure_profile(
            ProviderKind::OpenAiCompatible,
            &candidate.account_id,
            &candidate.model,
            &candidate.model_version,
        );
        candidate.disclosure_refused =
            check_disclosure(DataClass::default(), profile.as_ref()).is_err();
    }
}

/// Provider client and call identity of one invocation; chat replies use the
/// same credential source, consent gate and runner identity.
pub(crate) fn provider_client(
    auth: &RunnerProviderAuth,
    active: &ActiveRoute,
    project_id: &str,
    task_id: &str,
) -> (ProviderClient, CallContext) {
    let adapter = ProviderAdapter::openai_compatible(&active.base_url);
    let context = CallContext {
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        agent: RUNNER_AGENT.to_string(),
        tool: "provider".to_string(),
        operation: "generate".to_string(),
        account_id: active.account_id.clone(),
        credential_ref: Some(active.credential_ref.clone()),
        credential_state: CredentialState::Valid,
        workflow: None,
        // Project data is `confidential`, the only class a project can have.
        data_class: DataClass::default(),
    };
    let credentials: Arc<dyn CredentialSource> = match auth {
        RunnerProviderAuth::LoopbackFixture => {
            Arc::new(StaticCredentialSource::new(LOOPBACK_CREDENTIAL_VALUE))
        }
        RunnerProviderAuth::Broker { broker, .. }
        | RunnerProviderAuth::BrokerLoopbackTls { broker, .. }
        | RunnerProviderAuth::BrokerHttps { broker, .. } => {
            Arc::new(BrokerCredentialSource::new(Arc::clone(broker)))
        }
    };
    let gate = runtime_gate(auth, &active.model_id, &active.model_version);
    let transport: Arc<dyn Transport> = match auth {
        RunnerProviderAuth::BrokerLoopbackTls { transport, .. }
        | RunnerProviderAuth::BrokerHttps { transport, .. } => Arc::new(transport.clone()),
        _ => Arc::new(FixtureHttpTransport::default()),
    };
    let client = ProviderClient::new(adapter, transport, credentials, gate, runner_capabilities());
    (client, context)
}

fn provider_call(
    client: &ProviderClient,
    context: &CallContext,
    provider_request: &ProviderRequest,
    provider_turns: &Cell<u32>,
    provider_failure_label: &Cell<Option<&'static str>>,
    cancel: &dyn Fn() -> bool,
) -> Vec<NormalizedEvent> {
    provider_turns.set(provider_turns.get() + 1);
    match client.call_with_cancel(context, provider_request, cancel) {
        Ok(events) => events,
        Err(err) => {
            let (kind, label) = provider_failure(&err);
            provider_failure_label.set(Some(label));
            vec![NormalizedEvent::error(kind, None, None)]
        }
    }
}

fn remaining_tool_budget(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
) -> Result<Option<u64>, RunnerError> {
    let (tokens, _cost_micros) = orch
        .database()
        .task_loop_budget_usage(request.project_id, request.task_id)?;
    Ok(Some(
        impkeeper_runtime::MAX_TOOL_LOOP_TOKENS.saturating_sub(tokens),
    ))
}

/// Stores the token usage one provider turn reported as cost evidence, with
/// no price and therefore an `unknown` cost. Returns `false` when the provider
/// reported usage that could not be stored; a turn without reported usage
/// stores nothing and returns `true`.
///
/// Not lease-fenced: the append changes no task state or authority, and the
/// tokens of a claim released during the call were still spent.
fn record_usage(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    events: &[NormalizedEvent],
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<(), &'static str> {
    let Some(tokens) = events.iter().find_map(|event| match *event {
        NormalizedEvent::Usage {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            reasoning_tokens,
            source,
            ..
        } if source != UsageSource::Unknown => Some(TelemetryTokens {
            input_tokens,
            output_tokens,
            reasoning_tokens,
            cache_read_tokens,
            cache_write_tokens,
            uncached_tokens: None,
        }),
        _ => None,
    }) else {
        return Ok(());
    };
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: request.project_id,
            task_id: request.task_id,
            token_label: TelemetryLabel::ProviderReported,
            tokens,
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        clock,
        redactor,
    )
    .map(drop)
    .map_err(|error| error.label())
}

fn provider_request(
    request: &RunnerRequest<'_>,
    active: &ActiveRoute,
    messages: Vec<Message>,
) -> ProviderRequest {
    ProviderRequest {
        project_id: request.project_id.to_string(),
        task_id: request.task_id.to_string(),
        model_id: active.model_id.clone(),
        model_version: active.model_version.clone(),
        messages,
        tools: Vec::new(),
        response_format: ResponseFormat::Text,
        modalities: Vec::new(),
        max_output_tokens: Some(
            request
                .route
                .max_output_tokens
                .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS),
        ),
        stream: true,
        effort: None,
        metadata: Default::default(),
    }
}

/// Resolves the durable phase of an interrupted or queued task from its read
/// effect journal row and the retained checkpoints. Read-only.
fn resume_check(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    task: &Task,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<ResumeCheck, RunnerError> {
    if let Some(handover) = handover_attempt(orch, request, task)? {
        let _ = active_route_for_handover(request, &handover)?;
        if attempt_has_rows(orch, request, task.attempt)? {
            // A fresh handover target that already dispatched its own effects
            // before a crash or reopen replays from its own durable rows on the
            // handover route instead of re-entering FreshHandover and colliding
            // with them (FT-03). A prepared-only row falls back to the fresh
            // handover path like the fresh attempt path.
            return Ok(
                match resolve_attempt(orch, request, task, clock, redactor)? {
                    ResumeCheck::Phase(Phase::Fresh) => ResumeCheck::Phase(Phase::FreshHandover),
                    other => other,
                },
            );
        }
        let source_attempt = task
            .attempt
            .checked_sub(1)
            .ok_or(RunnerError::InvalidInput("resume_binding_mismatch"))?;
        let entries = attempt_entries(orch, request, source_attempt)
            .map_err(|_| RunnerError::InvalidInput("resume_binding_mismatch"))?;
        if entries.is_empty() {
            // A fork-family member has no own journal rows and is never
            // dispatched fresh: preserve the binding refusal (ADR 0179).
            if orch
                .database()
                .fork_family_receipt(request.project_id, request.task_id, &read_payload(request))?
                .is_some()
            {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            }
            // First-turn quota handover: the source attempt dispatched no
            // effect, so there is no confirmed receipt to continue from. The
            // target runs the fresh tool loop on the handover route with the
            // retained snapshot delivered first (FT-03).
            let latest = orch
                .database()
                .latest_checkpoint_version(request.project_id, request.task_id)?
                .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?;
            if latest.version < handover.checkpoint_version {
                return Err(RunnerError::InvalidInput("resume_checkpoint_missing"));
            }
            if latest.state.get("goal").and_then(Value::as_str) != Some(request.goal) {
                return Err(RunnerError::InvalidInput("resume_goal_mismatch"));
            }
            return Ok(ResumeCheck::Phase(Phase::FreshHandover));
        }
        if entries.iter().any(|(_, _, entry)| {
            !matches!(
                entry.state,
                JournalState::Confirmed | JournalState::Reconciled
            )
        }) {
            return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
        }
        let latest = orch
            .database()
            .latest_checkpoint_version(request.project_id, request.task_id)?
            .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?;
        // The handover references the retained step-2 checkpoint; a killed
        // completion may already have saved the newer step-3 checkpoint, which
        // resume_phase maps to Finalize.
        if latest.version < handover.checkpoint_version {
            return Err(RunnerError::InvalidInput("resume_checkpoint_missing"));
        }
        let phase = resume_phase(&entries, request, orch)?;
        return Ok(ResumeCheck::Phase(phase));
    }
    resolve_attempt(orch, request, task, clock, redactor)
}

/// Resolves the durable phase of one attempt from its own journal rows and the
/// latest retained checkpoint; used for the current attempt of a non-handover
/// task and for a handover target that already has its own durable rows.
fn resolve_attempt(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    task: &Task,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<ResumeCheck, RunnerError> {
    let entries = attempt_entries(orch, request, task.attempt)?;
    let mut cargo_rows: Vec<(u32, String, JournalEntry)> = Vec::new();
    for index in 1..=MAX_CARGO_COMMANDS as u32 {
        let key = cargo_idem_key(request, task.attempt, index);
        match orch.database().get_journal(&key) {
            Ok(entry) => {
                if entry.project_id != request.project_id || entry.task_id != request.task_id {
                    return Err(RunnerError::Storage(StorageError::JournalConflict {
                        idem_key: key,
                    }));
                }
                cargo_rows.push((index, key, entry));
            }
            Err(StorageError::JournalNotFound { .. }) => break,
            Err(err) => return Err(RunnerError::Storage(err)),
        }
    }
    if let Ok(entry) = orch
        .database()
        .get_journal(&patch_idem_key(request, task.attempt))
    {
        if entry.project_id != request.project_id || entry.task_id != request.task_id {
            return Err(RunnerError::Storage(StorageError::JournalConflict {
                idem_key: patch_idem_key(request, task.attempt),
            }));
        }
        match entry.state {
            JournalState::Dispatched => {
                return Ok(ResumeCheck::Phase(Phase::ReconcileUnconfirmed {
                    idem_key: patch_idem_key(request, task.attempt),
                }));
            }
            JournalState::Uncertain => {
                let task = if task.status != TaskStatus::Reconciling {
                    orch.database_mut().require_reconciliation(
                        request.project_id,
                        request.task_id,
                        task.version,
                        "reconciliation_required",
                        clock,
                        redactor,
                    )?
                } else {
                    task.clone()
                };
                return Ok(ResumeCheck::Outcome(reconciliation_outcome(
                    request,
                    &task,
                    "uncertain",
                )));
            }
            JournalState::Rejected | JournalState::Compensated => {
                let mut out = RunnerOutcome::base(request);
                out.outcome = "failed";
                out.reason = Some("journal_conflict".to_string());
                out.status = Some(task.status.as_str().to_string());
                out.task_version = Some(task.version);
                out.journal_state = Some(entry.state.as_str());
                return Ok(ResumeCheck::Outcome(out));
            }
            JournalState::Prepared => {
                if entry.payload.get("project").and_then(Value::as_str) != Some(request.project_id)
                    || entry.payload.get("report").and_then(Value::as_str) != Some(request.report)
                {
                    return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
                }
                return Ok(ResumeCheck::Phase(Phase::Fresh));
            }
            JournalState::Confirmed | JournalState::Reconciled => {
                if !entries.is_empty() || !cargo_rows.is_empty() {
                    return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
                }
                let Some(receipt) = entry.receipt.as_ref() else {
                    return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
                };
                let Some(value) = receipt.get("repository_patch") else {
                    return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
                };
                let patch: RepositoryPatchOutcome = serde_json::from_value(value.clone())
                    .map_err(|_| RunnerError::InvalidInput("resume_binding_mismatch"))?;
                if !patch.is_valid()
                    || !entry
                        .payload
                        .get("project")
                        .and_then(Value::as_str)
                        .is_some_and(|project| project == request.project_id)
                    || entry.payload.get("report").and_then(Value::as_str) != Some(request.report)
                {
                    return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
                }
                let checkpoint = orch
                    .database()
                    .latest_checkpoint_version(request.project_id, request.task_id)?
                    .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?;
                let progress_ok = checkpoint
                    .state
                    .get("progress")
                    .and_then(Value::as_array)
                    .is_some_and(|items| {
                        items.iter().any(|item| item == "repository_patch")
                            && items.iter().any(|item| item == "patch_applied")
                            && items.iter().any(|item| item == PATCH_CALL_ID)
                    });
                if !progress_ok {
                    return Err(RunnerError::InvalidInput("resume_checkpoint_missing"));
                }
                if checkpoint.state.get("goal").and_then(Value::as_str) != Some(request.goal) {
                    return Err(RunnerError::InvalidInput("resume_goal_mismatch"));
                }
                return Ok(ResumeCheck::Phase(Phase::ContinuePatch { patch }));
            }
        }
    }
    if !cargo_rows.is_empty() {
        if let Some((_, key, _)) = cargo_rows
            .iter()
            .find(|(_, _, entry)| matches!(entry.state, JournalState::Dispatched))
        {
            return Ok(ResumeCheck::Phase(Phase::ReconcileUnconfirmed {
                idem_key: key.clone(),
            }));
        }
        if cargo_rows
            .iter()
            .any(|(_, _, entry)| matches!(entry.state, JournalState::Uncertain))
        {
            let task = if task.status != TaskStatus::Reconciling {
                orch.database_mut().require_reconciliation(
                    request.project_id,
                    request.task_id,
                    task.version,
                    "reconciliation_required",
                    clock,
                    redactor,
                )?
            } else {
                task.clone()
            };
            return Ok(ResumeCheck::Outcome(reconciliation_outcome(
                request,
                &task,
                "uncertain",
            )));
        }
        if let Some((_, _, entry)) = cargo_rows.iter().find(|(_, _, entry)| {
            matches!(
                entry.state,
                JournalState::Rejected | JournalState::Compensated
            )
        }) {
            let mut out = RunnerOutcome::base(request);
            out.outcome = "failed";
            out.reason = Some("journal_conflict".to_string());
            out.status = Some(task.status.as_str().to_string());
            out.task_version = Some(task.version);
            out.journal_state = Some(entry.state.as_str());
            return Ok(ResumeCheck::Outcome(out));
        }
        if cargo_rows
            .iter()
            .any(|(_, _, entry)| matches!(entry.state, JournalState::Prepared))
        {
            for (index, _, entry) in &cargo_rows {
                let mode = match entry.payload.get("command").and_then(Value::as_str) {
                    Some("cargo-build") => "build",
                    Some("cargo-test") => "test",
                    _ => return Err(RunnerError::InvalidInput("resume_binding_mismatch")),
                };
                if entry.payload.get("project").and_then(Value::as_str) != Some(request.project_id)
                    || entry.payload.get("report").and_then(Value::as_str) != Some(request.report)
                    || entry.payload.get("call").and_then(Value::as_str)
                        != Some(cargo_call_id(*index).as_str())
                    || entry.payload.get("command").and_then(Value::as_str)
                        != Some(cargo_shell_command(mode))
                {
                    return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
                }
            }
            return Ok(ResumeCheck::Phase(Phase::Fresh));
        }
        // Confirmed/reconciled cargo receipts: combined with read or patch
        // rows they fail closed like the combined patch-plus-read limit.
        if !entries.is_empty()
            || orch
                .database()
                .get_journal(&patch_idem_key(request, task.attempt))
                .is_ok()
        {
            return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
        }
        let mut commands = Vec::with_capacity(cargo_rows.len());
        for (index, _, entry) in &cargo_rows {
            if !matches!(
                entry.state,
                JournalState::Confirmed | JournalState::Reconciled
            ) {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            }
            let Some(receipt) = entry.receipt.as_ref() else {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            };
            let Some(value) = receipt.get("cargo_command") else {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            };
            let outcome: CargoCommandOutcome = serde_json::from_value(value.clone())
                .map_err(|_| RunnerError::InvalidInput("resume_binding_mismatch"))?;
            let mode = outcome.command.as_str();
            if !outcome.is_valid()
                || entry.payload.get("project").and_then(Value::as_str) != Some(request.project_id)
                || entry.payload.get("report").and_then(Value::as_str) != Some(request.report)
                || entry.payload.get("call").and_then(Value::as_str)
                    != Some(cargo_call_id(*index).as_str())
                || entry.payload.get("command").and_then(Value::as_str)
                    != Some(cargo_shell_command(mode))
            {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            }
            commands.push(RetainedCargoCommand {
                call_id: cargo_call_id(*index),
                outcome,
            });
        }
        let last_index = cargo_rows.last().map(|(index, _, _)| *index).unwrap_or(1);
        let last_call = cargo_call_id(last_index);
        let checkpoint = orch
            .database()
            .latest_checkpoint_version(request.project_id, request.task_id)?
            .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?;
        let progress_ok = checkpoint
            .state
            .get("progress")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| item == "repository_cargo")
                    && items.iter().any(|item| item == "cargo_command")
                    && items
                        .iter()
                        .any(|item| item == &Value::String(last_call.clone()))
            });
        if !progress_ok {
            return Err(RunnerError::InvalidInput("resume_checkpoint_missing"));
        }
        if checkpoint.state.get("goal").and_then(Value::as_str) != Some(request.goal) {
            return Err(RunnerError::InvalidInput("resume_goal_mismatch"));
        }
        return Ok(ResumeCheck::Phase(Phase::ContinueCargo { commands }));
    }
    if entries.is_empty() {
        return Ok(ResumeCheck::Phase(fork_phase(request, orch)?));
    }
    if let Some((_, key, _)) = entries
        .iter()
        .find(|(_, _, entry)| matches!(entry.state, JournalState::Dispatched))
    {
        return Ok(ResumeCheck::Phase(Phase::ReconcileUnconfirmed {
            idem_key: key.clone(),
        }));
    }
    if entries
        .iter()
        .any(|(_, _, entry)| matches!(entry.state, JournalState::Uncertain))
    {
        let task = if task.status != TaskStatus::Reconciling {
            orch.database_mut().require_reconciliation(
                request.project_id,
                request.task_id,
                task.version,
                "reconciliation_required",
                clock,
                redactor,
            )?
        } else {
            task.clone()
        };
        return Ok(ResumeCheck::Outcome(reconciliation_outcome(
            request,
            &task,
            "uncertain",
        )));
    }
    if let Some((_, _, entry)) = entries.iter().find(|(_, _, entry)| {
        matches!(
            entry.state,
            JournalState::Rejected | JournalState::Compensated
        )
    }) {
        let mut out = RunnerOutcome::base(request);
        out.outcome = "failed";
        out.reason = Some("journal_conflict".to_string());
        out.status = Some(task.status.as_str().to_string());
        out.task_version = Some(task.version);
        out.journal_state = Some(entry.state.as_str());
        return Ok(ResumeCheck::Outcome(out));
    }
    if entries
        .iter()
        .any(|(_, _, entry)| matches!(entry.state, JournalState::Prepared))
    {
        for (index, _, entry) in &entries {
            if entry.payload.get("project").and_then(Value::as_str) != Some(request.project_id)
                || entry.payload.get("report").and_then(Value::as_str) != Some(request.report)
                || (*index >= 2
                    && entry.payload.get("call").and_then(Value::as_str)
                        != Some(durable_call_id(*index).as_str()))
            {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            }
        }
        return Ok(ResumeCheck::Phase(Phase::Fresh));
    }
    let phase = resume_phase(&entries, request, orch)?;
    Ok(ResumeCheck::Phase(phase))
}

type AttemptEntries = Vec<(u32, String, JournalEntry)>;

/// Existing per-call journal rows of one attempt in call order; stops at the
/// first missing call slot of the contiguous call sequence.
fn attempt_entries(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    attempt: u32,
) -> Result<AttemptEntries, RunnerError> {
    let mut entries = Vec::new();
    for index in 1..=MAX_DURABLE_CALLS {
        let key = read_call_idem_key(request, attempt, index);
        match orch.database().get_journal(&key) {
            Ok(entry) => {
                if entry.project_id != request.project_id || entry.task_id != request.task_id {
                    return Err(RunnerError::Storage(StorageError::JournalConflict {
                        idem_key: key,
                    }));
                }
                entries.push((index, key, entry));
            }
            Err(StorageError::JournalNotFound { .. }) => break,
            Err(err) => return Err(RunnerError::Storage(err)),
        }
    }
    Ok(entries)
}

/// Whether one attempt already has any durable journal row (a read call slot,
/// the patch key or a cargo call slot). Read-only; absent rows stop the scan at
/// the first missing contiguous slot.
fn attempt_has_rows(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    attempt: u32,
) -> Result<bool, RunnerError> {
    if !attempt_entries(orch, request, attempt)?.is_empty() {
        return Ok(true);
    }
    match orch
        .database()
        .get_journal(&patch_idem_key(request, attempt))
    {
        Ok(_) => return Ok(true),
        Err(StorageError::JournalNotFound { .. }) => {}
        Err(error) => return Err(RunnerError::Storage(error)),
    }
    // Cargo call rows are contiguous from slot 1 (the resolver stops at the
    // first missing slot), so slot 1 decides whether any cargo row exists.
    match orch
        .database()
        .get_journal(&cargo_idem_key(request, attempt, 1))
    {
        Ok(_) => Ok(true),
        Err(StorageError::JournalNotFound { .. }) => Ok(false),
        Err(error) => Err(RunnerError::Storage(error)),
    }
}

fn reconciliation_outcome(
    request: &RunnerRequest<'_>,
    task: &Task,
    journal: &'static str,
) -> RunnerOutcome {
    let mut out = RunnerOutcome::base(request);
    out.outcome = "failed";
    out.reason = Some("reconciliation_required".to_string());
    out.status = Some(task.status.as_str().to_string());
    out.task_version = Some(task.version);
    out.wait_reason = task.wait_reason.clone();
    out.journal_state = Some(journal);
    out
}

/// Phase of a task without an own read effect. A fork family member that
/// already executed this exact read is never dispatched again: the task
/// continues from the confirmed receipt (ADR 0179).
fn fork_phase(request: &RunnerRequest<'_>, orch: &Orchestrator) -> Result<Phase, RunnerError> {
    let Some(receipt) = orch.database().fork_family_receipt(
        request.project_id,
        request.task_id,
        &read_payload(request),
    )?
    else {
        return Ok(Phase::Fresh);
    };
    if let Some(read_value) = receipt.get("repository_read") {
        let read: RepositoryRead = serde_json::from_value(read_value.clone())
            .map_err(|_| RunnerError::InvalidInput("resume_binding_mismatch"))?;
        if !read.is_valid() {
            return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
        }
        let checkpoint = orch
            .database()
            .latest_checkpoint_version(request.project_id, request.task_id)?
            .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?;
        let progress_ok = checkpoint
            .state
            .get("progress")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| item == "repository_read")
                    && items.iter().any(|item| item == "path_confined")
                    && items
                        .iter()
                        .any(|item| item == &Value::String(durable_call_id(1)))
            });
        if !progress_ok {
            return Err(RunnerError::InvalidInput("resume_checkpoint_missing"));
        }
        if checkpoint.state.get("goal").and_then(Value::as_str) != Some(request.goal) {
            return Err(RunnerError::InvalidInput("resume_goal_mismatch"));
        }
        return Ok(Phase::ContinueRepository {
            reads: vec![RetainedRepositoryRead {
                call_id: durable_call_id(1),
                read,
            }],
        });
    }
    let citation = receipt
        .get("report")
        .and_then(|report| serde_json::to_vec(report).ok())
        .and_then(|bytes| Citation::parse(&bytes))
        .ok_or(RunnerError::InvalidInput("resume_binding_mismatch"))?;
    let checkpoint = orch
        .database()
        .latest_checkpoint_version(request.project_id, request.task_id)?
        .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?;
    if checkpoint.state.get("goal").and_then(Value::as_str) != Some(request.goal) {
        return Err(RunnerError::InvalidInput("resume_goal_mismatch"));
    }
    Ok(if checkpoint.step == 3 {
        Phase::Finalize {
            citation,
            checkpoint_version: checkpoint.version,
        }
    } else {
        Phase::Continue { citation }
    })
}

fn read_payload(request: &RunnerRequest<'_>) -> Value {
    json!({"project": request.project_id, "report": request.report})
}

/// Validates the confirmed read receipts of one attempt (or handover source
/// attempt) and the retained checkpoint against the request. Any mismatch
/// fails closed before a claim.
fn resume_phase(
    entries: &AttemptEntries,
    request: &RunnerRequest<'_>,
    orch: &Orchestrator,
) -> Result<Phase, RunnerError> {
    if entries.is_empty() {
        return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
    }
    let mut reads = Vec::new();
    let mut report_citation = None;
    for (index, _, entry) in entries {
        if entry.payload.get("project").and_then(Value::as_str) != Some(request.project_id)
            || entry.payload.get("report").and_then(Value::as_str) != Some(request.report)
            || (*index >= 2
                && entry.payload.get("call").and_then(Value::as_str)
                    != Some(durable_call_id(*index).as_str()))
        {
            return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
        }
        let Some(receipt) = entry.receipt.as_ref() else {
            return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
        };
        if let Some(read_value) = receipt.get("repository_read") {
            let read: RepositoryRead = serde_json::from_value(read_value.clone())
                .map_err(|_| RunnerError::InvalidInput("resume_binding_mismatch"))?;
            if !read.is_valid() {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            }
            reads.push(RetainedRepositoryRead {
                call_id: durable_call_id(*index),
                read,
            });
        } else if let Some(receipt_report) = receipt.get("report") {
            if *index != 1 || report_citation.is_some() {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            }
            let bytes = serde_json::to_vec(receipt_report)
                .map_err(|_| RunnerError::InvalidInput("resume_binding_mismatch"))?;
            report_citation = Some(
                Citation::parse(&bytes)
                    .ok_or(RunnerError::InvalidInput("resume_binding_mismatch"))?,
            );
        } else {
            return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
        }
    }
    let checkpoint = orch
        .database()
        .latest_checkpoint_version(request.project_id, request.task_id)?
        .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?;
    if checkpoint.state.get("goal").and_then(Value::as_str) != Some(request.goal) {
        return Err(RunnerError::InvalidInput("resume_goal_mismatch"));
    }
    if let Some(citation) = report_citation {
        if !reads.is_empty() {
            return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
        }
        let progress_ok = checkpoint
            .state
            .get("progress")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| item == "report_read")
                    && items.iter().any(|item| item == "citation_verified")
            });
        if !progress_ok {
            return Err(RunnerError::InvalidInput("resume_checkpoint_missing"));
        }
        return match checkpoint.step {
            2 => Ok(Phase::Continue { citation }),
            3 => Ok(Phase::Finalize {
                citation,
                checkpoint_version: checkpoint.version,
            }),
            _ => Err(RunnerError::InvalidInput("resume_checkpoint_missing")),
        };
    }
    let Some(last_index) = entries.last().map(|(index, _, _)| *index) else {
        return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
    };
    let progress_ok = checkpoint
        .state
        .get("progress")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|item| item == "repository_read")
                && items.iter().any(|item| item == "path_confined")
                && items
                    .iter()
                    .any(|item| item == &Value::String(durable_call_id(last_index)))
        });
    if !progress_ok {
        return Err(RunnerError::InvalidInput("resume_checkpoint_missing"));
    }
    match checkpoint.step {
        2 | 3 => Ok(Phase::ContinueRepository { reads }),
        _ => Err(RunnerError::InvalidInput("resume_checkpoint_missing")),
    }
}

/// Executes the next eligible task of one project from claim through
/// completion, waiting or failed state. The requested `task_id` is created
/// when absent and must be the project FIFO head; a claimed head that differs
/// is blocked with reason `queue_head_mismatch` before any provider or tool
/// activity. An interrupted task (`running`, `planning` or `verifying`)
/// recovers its expired or missing lease and resumes from its confirmed read
/// receipt and retained checkpoint; an active lease or an unconfirmed read
/// effect fails closed without a claim, provider or tool call.
pub fn run_next_task(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    job: ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
) -> Result<RunnerOutcome, RunnerError> {
    run_next_task_with_approvals(orch, request, job, clock, redactor, None)
}

/// Runs one runner invocation with an optional host-shared approval store.
/// Without a shared store the fresh phase binds its one-time approval scope in
/// a per-invocation in-memory store (the accepted single-invocation
/// behaviour); with a shared store it reuses the most recent approval for the
/// exact scope hash instead of submitting a new pending request on every
/// invocation.
#[allow(clippy::too_many_arguments)]
pub fn run_next_task_with_approvals(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    job: ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    approvals: Option<&ApprovalStore>,
) -> Result<RunnerOutcome, RunnerError> {
    run_next_task_with_worktree(orch, request, job, clock, redactor, approvals, None)
}

/// Runs one runner invocation with an optional host-supplied isolated task
/// worktree configuration (FT-04a). `None` is byte-identical to
/// `run_next_task_with_approvals`; `Some` allocates the per-task Git worktree
/// on a fresh attempt and offers the gated multi-file patch tool.
#[allow(clippy::too_many_arguments)]
pub fn run_next_task_with_worktree(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    job: ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    approvals: Option<&ApprovalStore>,
    worktree: Option<&WorktreeConfig<'_>>,
) -> Result<RunnerOutcome, RunnerError> {
    let injection = match &request.provider_auth {
        RunnerProviderAuth::BrokerLoopbackTls { transport, .. }
        | RunnerProviderAuth::BrokerHttps { transport, .. } => transport.quota_injection(),
        _ => None,
    };
    if let Some(injection) = &injection {
        injection.reset();
    }
    let mut outcome = run_invocation(orch, request, job, clock, redactor, approvals, worktree)?;
    if let Some(injection) = &injection
        && injection.fired()
    {
        outcome.injected_quota = true;
        outcome.injected_quota_request = Some(injection.request());
    }
    Ok(outcome)
}

/// Runs one validated runner invocation body; the public wrapper above resets
/// and reads the per-invocation live quota injection state.
#[allow(clippy::too_many_arguments)]
fn run_invocation(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    job: ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    approvals: Option<&ApprovalStore>,
    worktree: Option<&WorktreeConfig<'_>>,
) -> Result<RunnerOutcome, RunnerError> {
    validate_request(request)?;
    if redaction_would_change(redactor, &json!({"goal": request.goal})) {
        return Err(RunnerError::InvalidInput("redaction_failed"));
    }
    if let Some(failover) = &request.failover {
        let payload = json!({
            "actor": failover.actor,
            "source_session": failover.source_session,
            "target_session": failover.target_session,
            "decision_note": failover.decision_note,
            "routes": failover
                .routes
                .iter()
                .map(|route| {
                    json!({
                        "account_id": route.account_id,
                        "model": route.model,
                        "model_version": route.model_version,
                        "credential_ref": route.credential_ref,
                    })
                })
                .collect::<Vec<_>>(),
        });
        if redaction_would_change(redactor, &payload) {
            return Err(RunnerError::InvalidInput("failover_config"));
        }
    }

    // Nothing is created, reclaimed or resumed before activation (Q300).
    orch.database().require_setup_activated()?;

    let mut phase = Phase::Fresh;
    let existing = match orch
        .database()
        .get_task(request.project_id, request.task_id)
    {
        Ok(task) => Some(task),
        Err(StorageError::TaskNotFound { .. }) => None,
        Err(err) => return Err(RunnerError::Storage(err)),
    };
    match existing {
        None => {
            orch.database_mut().create_task(
                request.project_id,
                request.task_id,
                clock.as_ref(),
                redactor,
            )?;
        }
        Some(task) if task.status.is_terminal() => {
            let mut out = RunnerOutcome::base(request);
            out.outcome = "no_eligible_task";
            out.status = Some(task.status.as_str().to_string());
            out.task_version = Some(task.version);
            return Ok(out);
        }
        Some(task) => {
            match task.status {
                TaskStatus::Queued => {}
                TaskStatus::Planning | TaskStatus::Running | TaskStatus::Verifying => {
                    let now = clock.now_unix_seconds();
                    let lease = orch
                        .database()
                        .get_lease(request.project_id, request.task_id)?;
                    if lease.as_ref().is_some_and(|lease| lease.expires_at > now) {
                        let mut out = RunnerOutcome::base(request);
                        out.outcome = "failed";
                        out.reason = Some("lease_active".to_string());
                        out.status = Some(task.status.as_str().to_string());
                        out.task_version = Some(task.version);
                        out.journal_state = outcome_journal_state(orch, request, &task);
                        return Ok(out);
                    }
                    match orch.database_mut().reclaim_stale_lease(
                        request.project_id,
                        request.task_id,
                        clock.as_ref(),
                        redactor,
                    ) {
                        // A control moved the task first; the guarded claim
                        // below then claims nothing.
                        Ok(_) | Err(StorageError::InvalidTaskTransition { .. }) => {}
                        Err(err) => return Err(RunnerError::Storage(err)),
                    }
                }
                TaskStatus::Reconciling => {
                    let out = reconciliation_outcome(
                        request,
                        &task,
                        journal_state(
                            orch,
                            request.project_id,
                            request.task_id,
                            &read_idem_key(request, task.attempt),
                        )
                        .unwrap_or("uncertain"),
                    );
                    return Ok(out);
                }
                _ => return Err(RunnerError::TaskNotQueued),
            }
            let task = current_task(orch, request.project_id, request.task_id)?;
            match resume_check(orch, request, &task, clock.as_ref(), redactor)? {
                ResumeCheck::Phase(resolved) => phase = resolved,
                ResumeCheck::Outcome(out) => return Ok(out),
            }
        }
    }

    let mut job = Some(job);
    let mut accumulated_turns = 0u32;
    let mut accumulated_checkpoints = 0u32;
    let mut accumulated_tool = false;
    let mut accumulated_unrecorded = 0u32;
    let mut accumulated_label: Option<&'static str> = None;
    loop {
        let Some(mut claimed) = orch.claim_next_if_queued(
            request.project_id,
            request.task_id,
            request.owner,
            request.lease_seconds,
            clock.as_ref(),
            redactor,
        )?
        else {
            let mut out = RunnerOutcome::base(request);
            out.outcome = "no_eligible_task";
            if let Ok(task) = current_task(orch, request.project_id, request.task_id) {
                out.status = Some(task.status.as_str().to_string());
                out.task_version = Some(task.version);
                out.journal_state = outcome_journal_state(orch, request, &task);
            }
            out.usage_unrecorded = accumulated_unrecorded;
            out.usage_unrecorded_label = accumulated_label;
            out.provider_turns = accumulated_turns;
            out.checkpoints = accumulated_checkpoints;
            out.tool_dispatched = accumulated_tool;
            return Ok(out);
        };

        let fence = DelegationFence::from_claim(&claimed)?;
        if claimed.task.task_id != request.task_id {
            orch.database_mut().block_delegation_parent(
                fence,
                "queue_head_mismatch",
                clock.as_ref(),
                redactor,
            )?;
            let mut out = RunnerOutcome::base(request);
            out.reason = Some("queue_head_mismatch".to_string());
            out.status = outcome_status(orch, request.project_id, request.task_id);
            out.usage_unrecorded = accumulated_unrecorded;
            out.usage_unrecorded_label = accumulated_label;
            out.provider_turns = accumulated_turns;
            out.checkpoints = accumulated_checkpoints;
            out.tool_dispatched = accumulated_tool;
            return Ok(out);
        }

        let failover_scheduled = Cell::new(false);
        let result = run_claimed(
            orch,
            request,
            job.take(),
            clock.clone(),
            redactor,
            &claimed,
            phase,
            &failover_scheduled,
            approvals,
            worktree,
        );
        if result.is_err()
            && let Ok(current) = current_task(orch, request.project_id, request.task_id)
            && current.steering_version == claimed.task.steering_version
        {
            // Checkpoints advance the task CAS version. Refresh only that version,
            // not the original lease or attempt. The atomic block also rejects
            // changes (including steering) between this read and the write.
            claimed.task.version = current.version;
            let _ = DelegationFence::from_claim(&claimed).and_then(|fence| {
                orch.database_mut().block_delegation_parent(
                    fence,
                    "runner_error",
                    clock.as_ref(),
                    redactor,
                )
            });
        }
        let mut out = result?;
        if failover_scheduled.get() {
            accumulated_turns += out.provider_turns;
            accumulated_unrecorded += out.usage_unrecorded;
            accumulated_label = accumulated_label.or(out.usage_unrecorded_label);
            accumulated_checkpoints += out.checkpoints;
            accumulated_tool |= out.tool_dispatched;
            let task = current_task(orch, request.project_id, request.task_id)?;
            phase = match resume_check(orch, request, &task, clock.as_ref(), redactor)? {
                ResumeCheck::Phase(resolved) => resolved,
                ResumeCheck::Outcome(mut refused) => {
                    refused.provider_turns += accumulated_turns;
                    refused.usage_unrecorded += accumulated_unrecorded;
                    refused.usage_unrecorded_label =
                        accumulated_label.or(refused.usage_unrecorded_label);
                    refused.checkpoints += accumulated_checkpoints;
                    refused.tool_dispatched |= accumulated_tool;
                    return Ok(refused);
                }
            };
            continue;
        }
        out.provider_turns += accumulated_turns;
        out.usage_unrecorded += accumulated_unrecorded;
        out.usage_unrecorded_label = accumulated_label.or(out.usage_unrecorded_label);
        out.checkpoints += accumulated_checkpoints;
        out.tool_dispatched |= accumulated_tool;
        if out.journal_state.is_none()
            && let Ok(task) = current_task(orch, request.project_id, request.task_id)
        {
            out.journal_state = outcome_journal_state(orch, request, &task);
        }
        return Ok(out);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_claimed(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    job: Option<ToolJob>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    claimed: &ClaimedTask,
    phase: Phase,
    failover_scheduled: &Cell<bool>,
    approvals: Option<&ApprovalStore>,
    worktree: Option<&WorktreeConfig<'_>>,
) -> Result<RunnerOutcome, RunnerError> {
    let proof = LeaseProof {
        owner: &claimed.lease.owner,
        lease_epoch: claimed.lease.lease_epoch,
    };
    let idem_key = match &phase {
        Phase::ContinuePatch { .. } => patch_idem_key(request, claimed.attempt.attempt_number),
        Phase::ContinueCargo { commands } => {
            let index = commands.len().max(1) as u32;
            cargo_idem_key(request, claimed.attempt.attempt_number, index)
        }
        Phase::ReconcileUnconfirmed { idem_key } => idem_key.clone(),
        _ => read_idem_key(request, claimed.attempt.attempt_number),
    };
    let mut out = RunnerOutcome::base(request);
    out.lease_epoch = Some(proof.lease_epoch);
    match phase {
        Phase::Fresh => {
            let Some(job) = job else {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            };
            // A handover may continue or finalize, but must never take the
            // fresh provider/tool path and bypass the continuation's billing check.
            if claimed.attempt.mode == AttemptMode::Handover {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            }
            let active = primary_active_route(request);
            run_fresh(
                orch,
                request,
                job,
                clock,
                redactor,
                proof,
                idem_key,
                out,
                &active,
                failover_scheduled,
                approvals,
                claimed,
                worktree,
            )
        }
        Phase::ReconcileUnconfirmed { idem_key } => {
            reconcile_unconfirmed(orch, request, clock, redactor, &idem_key, out)
        }
        Phase::FreshHandover => {
            // The first fresh attempt already consumed the invocation's
            // one-shot report job, so a second in-invocation handover target
            // uses a placeholder report job (a report-tool call then refuses
            // `report_unavailable`); repository/patch/cargo tools do not use it.
            let job = job.unwrap_or_else(|| {
                ToolJob::InProcess(Box::new(|ctx: impkeeper_runtime::ToolContext| {
                    ctx.started();
                    None
                }))
            });
            let handover = handover_attempt(orch, request, &claimed.task)?
                .ok_or(RunnerError::InvalidInput("resume_route_missing"))?;
            let active = active_route_for_handover(request, &handover)?;
            if !handover_billing_allowed(orch, request, &handover)? {
                let reason = "paid_fallback_not_authorized";
                let blocked = match orch.database_mut().block_delegation_parent(
                    DelegationFence::from_claim(claimed)?,
                    reason,
                    clock.as_ref(),
                    redactor,
                ) {
                    Ok(task) => task,
                    Err(error) if claim_released(orch, request, proof.lease_epoch, &error)? => {
                        return released_outcome(orch, request, out, &idem_key);
                    }
                    Err(error) => return Err(RunnerError::Storage(error)),
                };
                out.reason = Some(reason.to_string());
                out.status = Some(blocked.status.as_str().to_string());
                out.task_version = Some(blocked.version);
                return Ok(out);
            }
            run_fresh(
                orch,
                request,
                job,
                clock,
                redactor,
                proof,
                idem_key,
                out,
                &active,
                failover_scheduled,
                approvals,
                claimed,
                worktree,
            )
        }
        Phase::Continue { citation } => run_continuation_phase(
            orch,
            request,
            clock,
            redactor,
            proof,
            idem_key,
            Continuation::Report(citation),
            out,
            failover_scheduled,
            claimed,
        ),
        Phase::ContinueRepository { reads } => run_continuation_phase(
            orch,
            request,
            clock,
            redactor,
            proof,
            idem_key,
            Continuation::Repository(reads),
            out,
            failover_scheduled,
            claimed,
        ),
        Phase::ContinuePatch { patch } => run_continuation_phase(
            orch,
            request,
            clock,
            redactor,
            proof,
            idem_key,
            Continuation::Patch(patch),
            out,
            failover_scheduled,
            claimed,
        ),
        Phase::ContinueCargo { commands } => run_continuation_phase(
            orch,
            request,
            clock,
            redactor,
            proof,
            idem_key,
            Continuation::Cargo(commands),
            out,
            failover_scheduled,
            claimed,
        ),
        Phase::Finalize {
            citation,
            checkpoint_version,
        } => finalize_from_checkpoint(
            orch,
            request,
            clock,
            redactor,
            proof,
            idem_key,
            citation,
            checkpoint_version,
            out,
            claimed,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_continuation_phase(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    proof: LeaseProof<'_>,
    idem_key: String,
    continuation: Continuation,
    mut out: RunnerOutcome,
    failover_scheduled: &Cell<bool>,
    claimed: &ClaimedTask,
) -> Result<RunnerOutcome, RunnerError> {
    let active = if let Some(handover) = handover_attempt(orch, request, &claimed.task)? {
        let active = active_route_for_handover(request, &handover)?;
        if !handover_billing_allowed(orch, request, &handover)? {
            let reason = "paid_fallback_not_authorized";
            let blocked = match orch.database_mut().block_delegation_parent(
                DelegationFence::from_claim(claimed)?,
                reason,
                clock.as_ref(),
                redactor,
            ) {
                Ok(task) => task,
                Err(error) if claim_released(orch, request, proof.lease_epoch, &error)? => {
                    return released_outcome(orch, request, out, &idem_key);
                }
                Err(error) => return Err(RunnerError::Storage(error)),
            };
            out.reason = Some(reason.to_string());
            out.status = Some(blocked.status.as_str().to_string());
            out.task_version = Some(blocked.version);
            return Ok(out);
        }
        active
    } else {
        primary_active_route(request)
    };
    run_continue(
        orch,
        request,
        clock,
        redactor,
        proof,
        idem_key,
        continuation,
        out,
        &active,
        failover_scheduled,
        claimed,
    )
}

/// Revalidates the shared route gate of a conversation-linked task before a
/// provider turn: the chat path checks the same project preset, stored route
/// scope and durable quota state when the task is created. A task started
/// outside a conversation keeps the documented serve path unchanged. Returns
/// the fixed refusal label on a refusal and a runner error on a store failure.
fn revalidate_linked_task_route(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    active: &ActiveRoute,
    clock: &dyn Clock,
) -> Result<Result<(), &'static str>, RunnerError> {
    if orch
        .database()
        .task_conversation(request.project_id, request.task_id)?
        .is_none()
    {
        return Ok(Ok(()));
    }
    let project = match orch.database().project_with_profile(request.project_id) {
        Ok(Some((project, _))) if project.slug == request.project_id => project,
        Ok(_) => return Ok(Err("provider_policy_denied")),
        Err(impkeeper_storage::registry::RegistryError::Sqlite(error)) => {
            return Err(RunnerError::Storage(StorageError::Sqlite(error)));
        }
        Err(_) => {
            return Err(RunnerError::Storage(StorageError::InvalidInput(
                "registry_unavailable".into(),
            )));
        }
    };
    let now = gate_now(orch.database(), clock)?;
    match route_gate(
        orch.database(),
        &project,
        request.task_id,
        &active.account_id,
        &active.model_id,
        &active.model_version,
        false,
        now,
    ) {
        Ok(()) => Ok(Ok(())),
        Err(RouteGateError::PolicyDenied) => Ok(Err("provider_policy_denied")),
        Err(RouteGateError::NewWorkMoved) => Ok(Err("new_work_moved")),
        Err(RouteGateError::NoEligibleRoute) => Ok(Err("no_eligible_route")),
        Err(RouteGateError::Storage(error)) => Err(RunnerError::Storage(error)),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_fresh(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    job: ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    proof: LeaseProof<'_>,
    idem_key: String,
    mut out: RunnerOutcome,
    active: &ActiveRoute,
    failover_scheduled: &Cell<bool>,
    shared_approvals: Option<&ApprovalStore>,
    claimed: &ClaimedTask,
    worktree: Option<&WorktreeConfig<'_>>,
) -> Result<RunnerOutcome, RunnerError> {
    if let Some(label) = safe_point_label(orch, request, &SAFE_POINT_FRESH_STEPS, None)? {
        return block_at_safe_point(
            orch,
            request,
            label,
            Some(claimed),
            clock,
            redactor,
            &idem_key,
            out,
        );
    }
    // A conversation-linked task re-checks the chat path's route gate before
    // any provider turn (no quota or policy revalidation happened since task
    // creation). Refusals write nothing and spend no provider request.
    if let Err(label) = revalidate_linked_task_route(orch, request, active, clock.as_ref())? {
        return finish_failed(orch, request, label, proof, out, clock, redactor, &idem_key);
    }
    let mut handover_context_message = None;
    if let Some(handover) = handover_attempt(orch, request, &claimed.task)? {
        let failover = request
            .failover
            .as_ref()
            .ok_or(RunnerError::InvalidInput("failover_config"))?;
        let loaded =
            match load_handover_context(orch, request, &handover, failover.target_context_tokens) {
                Ok(loaded) => loaded,
                Err(label) => {
                    return finish_failed(
                        orch, request, label, proof, out, clock, redactor, &idem_key,
                    );
                }
            };
        if loaded.compressed {
            match record_handover_compression(orch, claimed, &handover, clock.as_ref(), redactor) {
                Ok(true) => {}
                Ok(false) => {
                    out.outcome = "failed";
                    out.reason = Some("loop_detected".to_string());
                    out.status = outcome_status(orch, request.project_id, request.task_id);
                    out.task_version = Some(task_version(orch, request)?);
                    out.journal_state =
                        journal_state(orch, request.project_id, request.task_id, &idem_key);
                    return Ok(out);
                }
                Err(label) => {
                    return finish_failed(
                        orch, request, label, proof, out, clock, redactor, &idem_key,
                    );
                }
            }
        }
        handover_context_message = Some(format!("{HANDOVER_CONTEXT_PREFIX}{}", loaded.text));
    }
    let (client, context) = runner_client(request, active);
    let initial = CheckpointDraft::minimal(1, request.goal, READ_NEXT_STEP);
    let first_checkpoint = orch.checkpoint(
        request.project_id,
        request.task_id,
        &initial,
        clock.as_ref(),
        redactor,
    )?;
    let saved_checkpoints = Cell::new(1u32);
    let saved_checkpoint_version = Cell::new(Some(first_checkpoint.version));

    let project_root = canonical_project_root(request)?;
    let owned_approvals;
    let approvals: &ApprovalStore = match shared_approvals {
        Some(store) => store,
        None => {
            owned_approvals = ApprovalStore::new(Box::new(ArcClock(clock.clone())));
            &owned_approvals
        }
    };
    let scope = approval_scope(request, &project_root);
    let approval_id = match approvals.resolve_or_submit(scope.clone(), None, true) {
        Ok(id) => id,
        // ADR 0160 same-second boundary: the stop activated (and possibly
        // released) in this very second, so a fresh approval would be dead
        // on arrival. No provider turn is spent and no dead pending row is
        // created; the claimed task is parked in the normal
        // waiting-for-approval state (manual resume) and the owner resumes it
        // once the clock second has advanced.
        Err(ApprovalError::EmergencyStop) => {
            let version = task_version(orch, request)?;
            let waited = match orch.wait_fenced(
                &WaitRequest {
                    project_id: request.project_id,
                    task_id: request.task_id,
                    expected_version: version,
                    reason: WaitReason::Approval,
                    resume_policy: ResumePolicy::Manual,
                    next_eligible_at: None,
                },
                proof,
                clock.as_ref(),
                redactor,
            ) {
                Ok(waited) => waited,
                Err(OrchestratorError::Storage(error))
                    if claim_released(orch, request, proof.lease_epoch, &error)? =>
                {
                    return released_outcome(orch, request, out, &idem_key);
                }
                Err(OrchestratorError::Storage(error)) if is_lease_denial(&error) => {
                    return lease_failure_outcome(orch, request, &error, out, &idem_key);
                }
                Err(error) => return Err(RunnerError::Orchestrator(error)),
            };
            out.outcome = "waiting";
            out.status = Some(waited.status.as_str().to_string());
            out.reason = Some("approval".to_string());
            out.wait_reason = Some(WaitReason::Approval.as_str().to_string());
            out.task_version = Some(waited.version);
            out.checkpoints = saved_checkpoints.get();
            out.checkpoint_version = saved_checkpoint_version.get();
            return Ok(out);
        }
        Err(_) => return Err(RunnerError::Approval),
    };
    let pending = approvals
        .try_get(&approval_id)
        .map_err(|_| RunnerError::Approval)?
        .is_some_and(|approval| matches!(approval.status, ApprovalStatus::Pending));
    if request.approve_read && pending {
        let principal = reject_model_authority("owner").map_err(|_| RunnerError::Approval)?;
        let proof = OwnerProof::from_authenticated_session(
            &principal,
            "headless-owner-session",
            clock.now_unix_seconds(),
        );
        match approvals.approve(&approval_id, &scope, "owner", Some(&proof)) {
            Ok(()) => {}
            // A concurrent owner decision or expiry moved the record between
            // the pending read and the decision: revalidation below decides
            // the outcome (approved reuse, waiting, denial or consumption)
            // instead of aborting the tick with an approval error.
            Err(
                ApprovalError::NotPending | ApprovalError::Expired | ApprovalError::EmergencyStop,
            ) => {}
            Err(_) => return Err(RunnerError::Approval),
        }
    }
    if let Some(label) = safe_point_label(
        orch,
        request,
        &SAFE_POINT_FRESH_STEPS,
        Some(approval_id.as_str()),
    )? {
        out.checkpoints = saved_checkpoints.get();
        out.checkpoint_version = saved_checkpoint_version.get();
        return block_at_safe_point(
            orch,
            request,
            label,
            Some(claimed),
            clock,
            redactor,
            &idem_key,
            out,
        );
    }
    // Impact admission (ADR 0178) comes before the provider turn: the dispatch
    // gate runs after the one-time read approval is consumed, too late to park.
    // The declaration is derived from trusted host inputs only.
    let declaration = ImpactDeclaration {
        changed_files: Vec::new(),
        external_effect: false,
        external_effect_key: None,
        targets: vec![format!("{TOOL_NAME}:{}", request.report)],
    };
    let action_id = format!("{TOOL_NAME}:attempt{}", claimed.attempt.attempt_number);
    let admission = orch.admit_host_action(
        &ImpactActionDraft {
            project_id: request.project_id,
            task_id: request.task_id,
            action_id: &action_id,
            operation: TOOL_NAME,
            declaration: &declaration,
            approval_id: None,
            approval_expires_at: None,
        },
        proof,
        clock.as_ref(),
        redactor,
    );
    out.checkpoints = saved_checkpoints.get();
    out.checkpoint_version = saved_checkpoint_version.get();
    match admission {
        Ok(None | Some(ImpactAdmissionOutcome::Admitted { .. })) => {}
        Ok(Some(ImpactAdmissionOutcome::WaitingApproval { task, .. })) => {
            out.outcome = "waiting";
            out.status = Some(task.status.as_str().to_string());
            out.reason.clone_from(&task.wait_reason);
            out.wait_reason = task.wait_reason;
            out.task_version = Some(task.version);
            return Ok(out);
        }
        Err(OrchestratorError::Storage(StorageError::Impact(label)))
        | Err(OrchestratorError::Authority(label)) => {
            return finish_failed(orch, request, label, proof, out, clock, redactor, &idem_key);
        }
        Err(OrchestratorError::Storage(StorageError::Emergency(label))) => {
            return block_at_safe_point(
                orch,
                request,
                label,
                Some(claimed),
                clock,
                redactor,
                &idem_key,
                out,
            );
        }
        Err(OrchestratorError::Storage(error))
            if claim_released(orch, request, proof.lease_epoch, &error)? =>
        {
            return released_outcome(orch, request, out, &idem_key);
        }
        Err(OrchestratorError::Storage(error)) if is_lease_denial(&error) => {
            return lease_failure_outcome(orch, request, &error, out, &idem_key);
        }
        Err(error) => return Err(RunnerError::Orchestrator(error)),
    }
    let attempt_number_for_worktree = claimed.attempt.attempt_number;
    let worktree_root: Option<PathBuf> = match worktree {
        Some(config) => match allocate_task_worktree(
            request.project_root,
            config.location_root,
            request.project_id,
            request.task_id,
            attempt_number_for_worktree,
            config.base_commit,
        ) {
            Ok(allocation) => Some(allocation.root),
            Err(label) => {
                out.checkpoints = saved_checkpoints.get();
                out.checkpoint_version = saved_checkpoint_version.get();
                return finish_failed(orch, request, label, proof, out, clock, redactor, &idem_key);
            }
        },
        None => None,
    };
    let policy = PolicyEngine::new();

    let tool_budget_remaining = remaining_tool_budget(orch, request)?;
    let dispatched = Cell::new(false);
    let confirmed = Cell::new(false);
    let repository_confirmed = Cell::new(false);
    let patch_confirmed = Cell::new(false);
    let patch_dispatched = Cell::new(false);
    let cargo_confirmed = Cell::new(false);
    let cargo_dispatched = Cell::new(false);
    let last_cargo_call = Cell::new(0u32);
    let calls = Cell::new(0u32);
    let current_call = Cell::new(0u32);
    let dispatched_unconfirmed = Cell::new(false);
    let gate_failure: Cell<Option<&'static str>> = Cell::new(None);
    let route_refusal: Cell<Option<&'static str>> = Cell::new(None);
    let provider_failure_label: Cell<Option<&'static str>> = Cell::new(None);
    let provider_turns = Cell::new(0u32);
    let usage_unrecorded = Cell::new(0u32);
    let usage_unrecorded_label: Cell<Option<&'static str>> = Cell::new(None);
    let deadline = request
        .tool_deadline_seconds
        .map(|seconds| clock.now_unix_seconds() + i64::from(seconds));
    let clock_ref: Option<&dyn Clock> = deadline.map(|_| clock.as_ref());

    let project_id = request.project_id;
    let task_id = request.task_id;
    let goal = request.goal;
    let lease_seconds = request.lease_seconds;
    let attempt_number = claimed.attempt.attempt_number;
    let idem_key_ref = idem_key.as_str();
    let approval_id_ref = approval_id.as_str();
    let gate_clock = clock.clone();
    let orch_cell = RefCell::new(&mut *orch);
    // The answer of a claim that a control released while the call was in
    // flight is dropped before the runtime sees it, so it cannot consume the
    // one-time approval that the resumed task still needs.
    let cancel = ClaimCancel::default();
    let route_refusal_ref = &route_refusal;
    let provider = |provider_request: &ProviderRequest| {
        // Every provider turn of a conversation-linked task re-checks the
        // shared route gate before the call (the initial turn and the
        // continuation turn after the confirmed read alike).
        match revalidate_linked_task_route(
            &orch_cell.borrow(),
            request,
            active,
            gate_clock.as_ref(),
        ) {
            Ok(Ok(())) => {}
            Ok(Err(label)) => {
                route_refusal_ref.set(Some(label));
                return Vec::new();
            }
            Err(_) => {
                route_refusal_ref.set(Some("source_unavailable"));
                return Vec::new();
            }
        }
        let events = provider_call(
            &client,
            &context,
            provider_request,
            &provider_turns,
            &provider_failure_label,
            &|| cancel.poll(&orch_cell.borrow(), request, proof.lease_epoch),
        );
        if let Err(label) = record_usage(
            &mut orch_cell.borrow_mut(),
            request,
            &events,
            gate_clock.as_ref(),
            redactor,
        ) {
            usage_unrecorded_label.set(usage_unrecorded_label.get().or(Some(label)));
            usage_unrecorded.set(usage_unrecorded.get() + 1);
        }
        let released = orch_cell
            .borrow()
            .database()
            .get_lease(project_id, task_id)
            .is_ok_and(|lease| lease.is_none_or(|lease| lease.lease_epoch != proof.lease_epoch));
        if released { Default::default() } else { events }
    };
    let dispatched_ref = &dispatched;
    let confirmed_ref = &confirmed;
    let repository_confirmed_ref = &repository_confirmed;
    let patch_confirmed_ref = &patch_confirmed;
    let patch_dispatched_ref = &patch_dispatched;
    let calls_ref = &calls;
    let current_call_ref = &current_call;
    let dispatched_unconfirmed_ref = &dispatched_unconfirmed;
    let gate_failure_ref = &gate_failure;
    let saved_checkpoints_ref = &saved_checkpoints;
    let saved_checkpoint_version_ref = &saved_checkpoint_version;
    let dispatch_gate = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        move || -> Result<(), &'static str> {
            let mut orch = orch_cell.borrow_mut();
            match safe_point_label(
                &orch,
                request,
                &SAFE_POINT_FRESH_STEPS,
                Some(approval_id_ref),
            ) {
                Ok(None) => {}
                Ok(Some(label)) => {
                    gate_failure_ref.set(Some(label));
                    return Err(label);
                }
                Err(_) => {
                    gate_failure_ref.set(Some("storage_error"));
                    return Err("storage_error");
                }
            }
            if orch
                .heartbeat(
                    project_id,
                    task_id,
                    proof,
                    lease_seconds,
                    gate_clock.as_ref(),
                )
                .is_err()
            {
                gate_failure_ref.set(Some("lease_lost"));
                return Err("lease_lost");
            }
            let call_index = calls_ref.get() + 1;
            let call_payload = read_call_payload(request, call_index);
            if redaction_would_change(redactor, &call_payload) {
                gate_failure_ref.set(Some("redaction_failed"));
                return Err("redaction_failed");
            }
            let call_key = read_call_idem_key(request, attempt_number, call_index);
            let effect = NewEffect {
                project_id,
                task_id,
                idem_key: &call_key,
                effect_id: &call_key,
                payload: &call_payload,
            };
            if orch
                .database_mut()
                .prepare_effect(&effect, gate_clock.as_ref(), redactor)
                .is_err()
            {
                gate_failure_ref.set(Some("journal_prepare_failed"));
                return Err("journal_prepare_failed");
            }
            match orch
                .database_mut()
                .try_mark_dispatched(&call_key, gate_clock.as_ref(), redactor)
            {
                Ok(Some(_)) => {
                    dispatched_ref.set(true);
                    dispatched_unconfirmed_ref.set(true);
                    calls_ref.set(call_index);
                    // The current call index only advances once dispatch is
                    // claimed, so an outcome key never names an absent slot.
                    current_call_ref.set(call_index);
                    Ok(())
                }
                Ok(None) => {
                    gate_failure_ref.set(Some("journal_conflict"));
                    Err("journal_conflict")
                }
                Err(_) => {
                    gate_failure_ref.set(Some("journal_dispatch_failed"));
                    Err("journal_dispatch_failed")
                }
            }
        }
    };
    let report_read = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        move |citation: &Citation| -> Result<(), &'static str> {
            let mut orch = orch_cell.borrow_mut();
            if orch
                .heartbeat(
                    project_id,
                    task_id,
                    proof,
                    lease_seconds,
                    gate_clock.as_ref(),
                )
                .is_err()
            {
                return Err("lease_lost");
            }
            let receipt = json!({"report": citation});
            if redaction_would_change(redactor, &receipt) {
                return Err("redaction_failed");
            }
            let mut draft =
                CheckpointDraft::minimal(2, goal, "answer from the verified report citation");
            draft.progress = vec!["report_read".into(), "citation_verified".into()];
            draft.verification = vec!["citation_verified".into()];
            draft.external_effects = vec![TOOL_NAME.into()];
            match orch.checkpoint(project_id, task_id, &draft, gate_clock.as_ref(), redactor) {
                Ok(saved) => {
                    saved_checkpoints_ref.set(saved_checkpoints_ref.get() + 1);
                    saved_checkpoint_version_ref.set(Some(saved.version));
                }
                Err(_) => return Err("checkpoint_failed"),
            }
            match orch.database_mut().confirm_effect(
                idem_key_ref,
                &receipt,
                gate_clock.as_ref(),
                redactor,
            ) {
                Ok(_) => {
                    confirmed_ref.set(true);
                    Ok(())
                }
                Err(_) => Err("journal_confirm_failed"),
            }
        }
    };

    let repository_read = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        move |read: &RepositoryRead| -> Result<(), &'static str> {
            let mut orch = orch_cell.borrow_mut();
            if orch
                .heartbeat(
                    project_id,
                    task_id,
                    proof,
                    lease_seconds,
                    gate_clock.as_ref(),
                )
                .is_err()
            {
                return Err("lease_lost");
            }
            let receipt = json!({"repository_read": read});
            if redaction_would_change(redactor, &receipt) {
                return Err("redaction_failed");
            }
            let call_index = current_call_ref.get().max(1);
            let call_key = read_call_idem_key(request, attempt_number, call_index);
            let call_id = durable_call_id(call_index);
            let mut draft =
                CheckpointDraft::minimal(2, goal, "answer from the confined repository read");
            draft.progress = vec!["repository_read".into(), "path_confined".into(), call_id];
            draft.verification = vec!["path_confined".into()];
            draft.external_effects = vec![READ_REPOSITORY_FILE_TOOL.into()];
            match orch.checkpoint(project_id, task_id, &draft, gate_clock.as_ref(), redactor) {
                Ok(saved) => {
                    saved_checkpoints_ref.set(saved_checkpoints_ref.get() + 1);
                    saved_checkpoint_version_ref.set(Some(saved.version));
                }
                Err(_) => return Err("checkpoint_failed"),
            }
            match orch.database_mut().confirm_effect(
                &call_key,
                &receipt,
                gate_clock.as_ref(),
                redactor,
            ) {
                Ok(_) => {
                    confirmed_ref.set(true);
                    repository_confirmed_ref.set(true);
                    dispatched_unconfirmed_ref.set(false);
                    Ok(())
                }
                Err(_) => Err("journal_confirm_failed"),
            }
        }
    };

    let patch_precheck = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        let worktree_root = worktree_root.clone();
        move |files: &[WorkspacePatchFile]| -> Result<(), &'static str> {
            let orch = orch_cell.borrow_mut();
            let root = worktree_root.as_ref().ok_or("patch_unavailable")?;
            let version = current_task(&orch, project_id, task_id)
                .map_err(|_| "storage_error")?
                .version;
            let steps = SAFE_POINT_FRESH_STEPS;
            let scope = crate::FileChangeScope {
                project_id,
                task_id,
                expected_version: version,
                proof: Some(proof),
                steps: &steps,
            };
            orch.database()
                .check_file_change_scope(&scope, gate_clock.as_ref())
                .map_err(|error| storage_change_label(&error))?;
            for (index, file) in files.iter().enumerate() {
                if let Some(content) = &file.content
                    && redaction_would_change(
                        redactor,
                        &json!({"repository_patch_content": content}),
                    )
                {
                    return Err("redaction_failed");
                }
                let change_id =
                    patch_change_id(project_id, task_id, attempt_number, index, &file.path);
                let preview = orch
                    .preview_file_change(
                        root,
                        &scope,
                        &change_id,
                        &file.path,
                        patch_edit(file),
                        gate_clock.as_ref(),
                        redactor,
                    )
                    .map_err(|error| change_label(&error))?;
                if preview.impact_wait {
                    return Err("file_change_impact_wait");
                }
            }
            Ok(())
        }
    };
    let patch_gate = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        move || -> Result<(), &'static str> {
            let mut orch = orch_cell.borrow_mut();
            match safe_point_label(
                &orch,
                request,
                &SAFE_POINT_FRESH_STEPS,
                Some(approval_id_ref),
            ) {
                Ok(None) => {}
                Ok(Some(label)) => {
                    gate_failure_ref.set(Some(label));
                    return Err(label);
                }
                Err(_) => {
                    gate_failure_ref.set(Some("storage_error"));
                    return Err("storage_error");
                }
            }
            if orch
                .heartbeat(
                    project_id,
                    task_id,
                    proof,
                    lease_seconds,
                    gate_clock.as_ref(),
                )
                .is_err()
            {
                gate_failure_ref.set(Some("lease_lost"));
                return Err("lease_lost");
            }
            let payload = patch_payload(request);
            if redaction_would_change(redactor, &payload) {
                gate_failure_ref.set(Some("redaction_failed"));
                return Err("redaction_failed");
            }
            let call_key = patch_idem_key(request, attempt_number);
            let effect = NewEffect {
                project_id,
                task_id,
                idem_key: &call_key,
                effect_id: &call_key,
                payload: &payload,
            };
            if orch
                .database_mut()
                .prepare_effect(&effect, gate_clock.as_ref(), redactor)
                .is_err()
            {
                gate_failure_ref.set(Some("journal_prepare_failed"));
                return Err("journal_prepare_failed");
            }
            match orch
                .database_mut()
                .try_mark_dispatched(&call_key, gate_clock.as_ref(), redactor)
            {
                Ok(Some(_)) => {
                    dispatched_ref.set(true);
                    dispatched_unconfirmed_ref.set(true);
                    patch_dispatched_ref.set(true);
                    Ok(())
                }
                Ok(None) => {
                    gate_failure_ref.set(Some("journal_conflict"));
                    Err("journal_conflict")
                }
                Err(_) => {
                    gate_failure_ref.set(Some("journal_dispatch_failed"));
                    Err("journal_dispatch_failed")
                }
            }
        }
    };
    let patch_apply = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        let worktree_root = worktree_root.clone();
        move |files: &[WorkspacePatchFile]| -> Result<RepositoryPatchOutcome, &'static str> {
            let mut orch = orch_cell.borrow_mut();
            let root = worktree_root.as_ref().ok_or("patch_unavailable")?;
            if orch
                .heartbeat(
                    project_id,
                    task_id,
                    proof,
                    lease_seconds,
                    gate_clock.as_ref(),
                )
                .is_err()
            {
                return Err("lease_lost");
            }
            let version = current_task(&orch, project_id, task_id)
                .map_err(|_| "storage_error")?
                .version;
            let steps = SAFE_POINT_FRESH_STEPS;
            let scope = crate::FileChangeScope {
                project_id,
                task_id,
                expected_version: version,
                proof: Some(proof),
                steps: &steps,
            };
            let mut changes = Vec::new();
            let mut paths = Vec::new();
            for (index, file) in files.iter().enumerate() {
                let change_id =
                    patch_change_id(project_id, task_id, attempt_number, index, &file.path);
                let change = orch
                    .apply_file_change(
                        root,
                        &scope,
                        &change_id,
                        &file.path,
                        patch_edit(file),
                        gate_clock.as_ref(),
                        redactor,
                    )
                    .map_err(|error| change_label(&error))?;
                changes.push(RepositoryPatchChange {
                    path: file.path.clone(),
                    kind: file.kind,
                    change_id: change.change_id,
                });
                paths.push(file.path.clone());
            }
            let diff = bounded_worktree_diff(root, &paths, redactor, MAX_WORKTREE_DIFF_BYTES)?;
            let outcome = RepositoryPatchOutcome {
                changes,
                diff: diff.diff,
                truncated: diff.truncated,
            };
            let receipt = json!({"repository_patch": &outcome});
            if redaction_would_change(redactor, &receipt) {
                return Err("redaction_failed");
            }
            let mut draft =
                CheckpointDraft::minimal(2, goal, "answer from the applied repository patch");
            draft.progress = vec![
                "repository_patch".into(),
                "patch_applied".into(),
                PATCH_CALL_ID.into(),
            ];
            draft.verification = vec!["patch_applied".into()];
            draft.external_effects = vec![APPLY_REPOSITORY_PATCH_TOOL.into()];
            match orch.checkpoint(project_id, task_id, &draft, gate_clock.as_ref(), redactor) {
                Ok(saved) => {
                    saved_checkpoints_ref.set(saved_checkpoints_ref.get() + 1);
                    saved_checkpoint_version_ref.set(Some(saved.version));
                }
                Err(_) => return Err("checkpoint_failed"),
            }
            let call_key = patch_idem_key(request, attempt_number);
            match orch.database_mut().confirm_effect(
                &call_key,
                &receipt,
                gate_clock.as_ref(),
                redactor,
            ) {
                Ok(_) => {
                    confirmed_ref.set(true);
                    patch_confirmed_ref.set(true);
                    dispatched_unconfirmed_ref.set(false);
                    Ok(outcome)
                }
                Err(_) => Err("journal_confirm_failed"),
            }
        }
    };

    let continuation_gate = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        move || -> Result<(), &'static str> {
            let mut orch = orch_cell.borrow_mut();
            match safe_point_label(&orch, request, &SAFE_POINT_CONTINUE_STEPS, None) {
                Ok(None) => {}
                Ok(Some(label)) => return Err(label),
                Err(_) => return Err("storage_error"),
            }
            if orch
                .heartbeat(
                    request.project_id,
                    request.task_id,
                    proof,
                    lease_seconds,
                    gate_clock.as_ref(),
                )
                .is_err()
            {
                return Err("lease_lost");
            }
            Ok(())
        }
    };

    let cargo_gate = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        let dispatched_ref = &dispatched;
        let dispatched_unconfirmed_ref = &dispatched_unconfirmed;
        let cargo_dispatched_ref = &cargo_dispatched;
        let last_cargo_call_ref = &last_cargo_call;
        let gate_failure_ref = &gate_failure;
        move |mode: &'static str, index: u32, _call_id: &str| -> Result<(), &'static str> {
            let mut orch = orch_cell.borrow_mut();
            match safe_point_label(
                &orch,
                request,
                &SAFE_POINT_FRESH_STEPS,
                Some(approval_id_ref),
            ) {
                Ok(None) => {}
                Ok(Some(label)) => {
                    gate_failure_ref.set(Some(label));
                    return Err(label);
                }
                Err(_) => {
                    gate_failure_ref.set(Some("storage_error"));
                    return Err("storage_error");
                }
            }
            if orch
                .heartbeat(
                    project_id,
                    task_id,
                    proof,
                    lease_seconds,
                    gate_clock.as_ref(),
                )
                .is_err()
            {
                gate_failure_ref.set(Some("lease_lost"));
                return Err("lease_lost");
            }
            let payload = cargo_payload(request, index, mode);
            if redaction_would_change(redactor, &payload) {
                gate_failure_ref.set(Some("redaction_failed"));
                return Err("redaction_failed");
            }
            let call_key = cargo_idem_key(request, attempt_number, index);
            let effect = NewEffect {
                project_id,
                task_id,
                idem_key: &call_key,
                effect_id: &call_key,
                payload: &payload,
            };
            if orch
                .database_mut()
                .prepare_effect(&effect, gate_clock.as_ref(), redactor)
                .is_err()
            {
                gate_failure_ref.set(Some("journal_prepare_failed"));
                return Err("journal_prepare_failed");
            }
            match orch
                .database_mut()
                .try_mark_dispatched(&call_key, gate_clock.as_ref(), redactor)
            {
                Ok(Some(_)) => {
                    dispatched_ref.set(true);
                    dispatched_unconfirmed_ref.set(true);
                    cargo_dispatched_ref.set(true);
                    last_cargo_call_ref.set(index);
                    Ok(())
                }
                Ok(None) => {
                    gate_failure_ref.set(Some("journal_conflict"));
                    Err("journal_conflict")
                }
                Err(_) => {
                    gate_failure_ref.set(Some("journal_dispatch_failed"));
                    Err("journal_dispatch_failed")
                }
            }
        }
    };
    let cargo_run = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        let worktree_root = worktree_root.clone();
        let shell_worker = worktree.map(|config| config.shell_worker.to_path_buf());
        let probe_path = request.project_root.join(request.report);
        let confirmed_ref = &confirmed;
        let cargo_confirmed_ref = &cargo_confirmed;
        let dispatched_unconfirmed_ref = &dispatched_unconfirmed;
        let saved_checkpoints_ref = &saved_checkpoints;
        let saved_checkpoint_version_ref = &saved_checkpoint_version;
        move |mode: &'static str,
              index: u32,
              call_id: &str|
              -> Result<CargoCommandOutcome, &'static str> {
            let mut orch = orch_cell.borrow_mut();
            let root = worktree_root.as_ref().ok_or("cargo_unavailable")?;
            let worker = shell_worker.as_ref().ok_or("cargo_unavailable")?;
            if orch
                .heartbeat(
                    project_id,
                    task_id,
                    proof,
                    lease_seconds,
                    gate_clock.as_ref(),
                )
                .is_err()
            {
                return Err("lease_lost");
            }
            let shell_command = cargo_shell_command(mode);
            let probe = if probe_path.is_file() {
                probe_path.clone()
            } else {
                request.project_root.join("Cargo.toml")
            };
            let spec = ProcessSpec {
                limits: None,
                program: worker.clone(),
                args: vec![
                    OsString::from("--project-root"),
                    root.as_os_str().to_os_string(),
                    OsString::from("--command"),
                    OsString::from(shell_command),
                    OsString::from("--outside-probe"),
                    probe.as_os_str().to_os_string(),
                ],
                current_dir: Some(root.clone()),
                on_spawned: None,
                on_started: None,
            };
            let step = ShellStep {
                operation: SHELL_TOOL.into(),
                target_project: project_id.to_string(),
                risk: RiskTier::R2Modify,
                command: shell_command.to_string(),
                args: Vec::new(),
                approval: None,
                job: spec,
            };
            let shell_config = ShellConfig {
                profile: Profile::Developer,
                project: project_id.to_string(),
                isolation_required: true,
                isolation_satisfied: true,
                deadline,
                clock: Some(gate_clock.as_ref()),
                approvals: Some(approvals),
                pool: None,
            };
            let dispatch = TaskDispatch {
                task_id,
                proof,
                steps: &SAFE_POINT_FRESH_STEPS,
                action_id: call_id,
            };
            let report = orch.run_task_shell(
                &dispatch,
                step,
                &PolicyEngine::new(),
                &shell_config,
                &|| false,
                gate_clock.as_ref(),
                redactor,
            );
            let outcome = match report.outcome {
                ShellOutcome::Completed => {
                    let evidence = report.evidence.ok_or("cargo_evidence_invalid")?;
                    cargo_outcome_from_evidence(mode, &evidence).ok_or("cargo_evidence_invalid")?
                }
                ShellOutcome::Failed | ShellOutcome::ToolDenied => {
                    return Err(cargo_refusal_label(report.denial_reason.as_deref()));
                }
                ShellOutcome::ToolTimeout => return Err("toolchain_timeout"),
                ShellOutcome::Waiting => return Err("approval_required"),
                ShellOutcome::Cancelled => return Err("cancelled"),
            };
            let receipt = json!({"cargo_command": &outcome});
            if redaction_would_change(redactor, &receipt) {
                return Err("redaction_failed");
            }
            let mut draft =
                CheckpointDraft::minimal(2, goal, "answer from the confirmed cargo command");
            draft.progress = vec![
                "repository_cargo".into(),
                "cargo_command".into(),
                call_id.to_string(),
            ];
            draft.verification = vec!["cargo_command_recorded".into()];
            draft.external_effects = vec![RUN_CARGO_COMMAND_TOOL.into()];
            match orch.checkpoint(project_id, task_id, &draft, gate_clock.as_ref(), redactor) {
                Ok(saved) => {
                    saved_checkpoints_ref.set(saved_checkpoints_ref.get() + 1);
                    saved_checkpoint_version_ref.set(Some(saved.version));
                }
                Err(_) => return Err("checkpoint_failed"),
            }
            let call_key = cargo_idem_key(request, attempt_number, index);
            match orch.database_mut().confirm_effect(
                &call_key,
                &receipt,
                gate_clock.as_ref(),
                redactor,
            ) {
                Ok(_) => {
                    confirmed_ref.set(true);
                    cargo_confirmed_ref.set(true);
                    dispatched_unconfirmed_ref.set(false);
                    Ok(outcome)
                }
                Err(_) => Err("journal_confirm_failed"),
            }
        }
    };

    let controls = DispatchControls {
        isolation_required: false,
        isolation_satisfied: true,
        approval: Some(ApprovalCheck {
            store: approvals,
            approval_id: approval_id.as_str(),
            presented_scope: &scope,
        }),
        credential: None,
        dispatch_gate: Some(Box::new(dispatch_gate)),
        report_read: Some(Box::new(report_read)),
        continuation_gate: Some(Box::new(continuation_gate)),
        deadline,
        clock: clock_ref,
        budget_remaining: tool_budget_remaining,
    };
    let initial_messages = match handover_context_message {
        Some(context) => vec![Message::new(
            Role::User,
            format!("{context}\n\n{}", request.goal),
        )],
        None => vec![Message::new(Role::User, request.goal)],
    };
    let initial_request = provider_request(request, active, initial_messages);
    let result = if let Some(root) = worktree_root.as_ref() {
        let tools = WorktreeTools {
            root: root.as_path(),
            patch_precheck: Box::new(patch_precheck),
            patch_gate: Box::new(patch_gate),
            patch_apply: Box::new(patch_apply),
            cargo_gate: Box::new(cargo_gate),
            cargo_run: Box::new(cargo_run),
        };
        run_worktree_patch_loop(
            initial_request,
            &policy,
            controls,
            root.as_path(),
            Box::new(repository_read),
            tools,
            provider,
            job,
            || false,
        )
    } else {
        run_repository_read_loop(
            initial_request,
            &policy,
            controls,
            Path::new(&project_root),
            Box::new(repository_read),
            provider,
            job,
            || false,
        )
    };

    let outcome_key = if patch_dispatched.get() {
        patch_idem_key(request, attempt_number)
    } else if cargo_dispatched.get() {
        cargo_idem_key(request, attempt_number, last_cargo_call.get().max(1))
    } else {
        read_call_idem_key(request, attempt_number, current_call.get().max(1))
    };
    out.provider_turns = provider_turns.get();
    out.usage_unrecorded = usage_unrecorded.get();
    out.usage_unrecorded_label = usage_unrecorded_label.get();
    out.tool_dispatched = dispatched.get();
    out.checkpoints = saved_checkpoints.get();
    out.checkpoint_version = saved_checkpoint_version.get();

    if let Some(stop) = cancel.stop() {
        return finish_cancelled(
            orch,
            request,
            stop,
            claimed,
            clock,
            redactor,
            &outcome_key,
            out,
        );
    }
    if let Some(label) = route_refusal.get() {
        return finish_failed(
            orch,
            request,
            label,
            proof,
            out,
            clock,
            redactor,
            &outcome_key,
        );
    }

    if result.outcome == Outcome::HookFailed {
        let label = result.denial_reason.unwrap_or("hook_failed");
        if confirmed.get() && is_safe_point_refusal(label) {
            return block_at_safe_point(
                orch,
                request,
                label,
                Some(claimed),
                clock,
                redactor,
                &outcome_key,
                out,
            );
        }
        out.outcome = "failed";
        out.reason = Some(label.to_string());
        out.status = outcome_status(orch, request.project_id, request.task_id);
        out.task_version = Some(task_version(orch, request)?);
        out.journal_state = journal_state(orch, request.project_id, request.task_id, &outcome_key);
        return Ok(out);
    }

    if let Some(label) = disclosure_refusal(provider_failure_label.get()) {
        return block_undisclosed(
            orch,
            request,
            label,
            proof,
            out,
            clock.as_ref(),
            redactor,
            &outcome_key,
        );
    }

    if result.outcome == Outcome::Completed && confirmed.get() {
        let Some(answer) = result.answer.clone().filter(|value| !value.is_empty()) else {
            return finish_failed(
                orch,
                request,
                "missing_evidence",
                proof,
                out,
                clock,
                redactor,
                &outcome_key,
            );
        };
        if redaction_would_change(redactor, &json!({"answer": answer})) {
            return finish_failed(
                orch,
                request,
                "redaction_failed",
                proof,
                out,
                clock,
                redactor,
                &outcome_key,
            );
        }
        let confirmed_read = if patch_confirmed.get() {
            ConfirmedRead::Patch
        } else if cargo_confirmed.get() {
            ConfirmedRead::Cargo {
                last_call: last_cargo_call.get().max(1),
            }
        } else if repository_confirmed.get() {
            ConfirmedRead::Repository {
                last_call: current_call.get().max(1),
            }
        } else {
            ConfirmedRead::Report
        };
        return finish_completed(
            orch,
            request,
            answer,
            &outcome_key,
            proof,
            out,
            clock,
            redactor,
            claimed,
            confirmed_read,
        );
    }

    if result.outcome == Outcome::Waiting {
        if !confirmed.get() && dispatched.get() {
            let detail = result
                .provider_error
                .map(ErrorKind::as_str)
                .unwrap_or("provider");
            return finish_uncertain(orch, request, detail, out, clock, redactor, &outcome_key);
        }
        return finish_waiting(
            orch,
            request,
            clock,
            redactor,
            &result,
            &outcome_key,
            out,
            proof,
            active,
            failover_scheduled,
            provider_failure_label.get(),
        );
    }

    if result.outcome == Outcome::ToolDenied {
        let mut label = gate_failure
            .get()
            .or(result.denial_reason)
            .unwrap_or("tool_denied");
        // ADR 0160: the approval predates a stop that landed during the
        // provider turn. Block with the live stop label, or as an invalidated
        // approval when the task was already released again.
        if label == "emergency_stop_authority" {
            label = orch
                .database()
                .emergency_start_block(request.project_id, request.task_id)?
                .unwrap_or("approval_invalidated");
        }
        if is_safe_point_refusal(label) && !dispatched_unconfirmed.get() {
            return block_at_safe_point(
                orch,
                request,
                label,
                Some(claimed),
                clock,
                redactor,
                &outcome_key,
                out,
            );
        }
        if label == "journal_conflict"
            && let Ok(entry) = orch.database().get_journal(&outcome_key)
            && entry.project_id == request.project_id
            && entry.task_id == request.task_id
            && matches!(
                entry.state,
                JournalState::Dispatched | JournalState::Uncertain
            )
        {
            return finish_uncertain(orch, request, label, out, clock, redactor, &outcome_key);
        }
        if dispatched_unconfirmed.get() {
            return finish_uncertain(orch, request, label, out, clock, redactor, &outcome_key);
        }
        return finish_failed(
            orch,
            request,
            label,
            proof,
            out,
            clock,
            redactor,
            &outcome_key,
        );
    }

    let failure_label = failure_label(&result, provider_failure_label.get());
    if confirmed.get() {
        return finish_failed(
            orch,
            request,
            failure_label,
            proof,
            out,
            clock,
            redactor,
            &outcome_key,
        );
    }
    if dispatched_unconfirmed.get() {
        return finish_uncertain(
            orch,
            request,
            failure_label,
            out,
            clock,
            redactor,
            &outcome_key,
        );
    }
    finish_failed(
        orch,
        request,
        failure_label,
        proof,
        out,
        clock,
        redactor,
        &outcome_key,
    )
}

/// Marks an unconfirmed dispatched read uncertain under the claim just
/// acquired: no further dispatch, provider turn or tool activity happens.
fn reconcile_unconfirmed(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    idem_key: &str,
    mut out: RunnerOutcome,
) -> Result<RunnerOutcome, RunnerError> {
    orch.database_mut().mark_effect_uncertain(
        idem_key,
        READ_BACK_UNAVAILABLE,
        clock.as_ref(),
        redactor,
    )?;
    let task = current_task(orch, request.project_id, request.task_id)?;
    out.outcome = "failed";
    out.reason = Some("reconciliation_required".to_string());
    out.status = Some(task.status.as_str().to_string());
    out.task_version = Some(task.version);
    out.wait_reason = task.wait_reason.clone();
    out.journal_state = Some("uncertain");
    Ok(out)
}

/// Rendered retained handover context and whether deterministic compression
/// applied to it.
struct HandoverContext {
    text: String,
    compressed: bool,
}

/// Loads the retained canonical snapshot of a failover handover through the
/// read-only continuation call and applies the compression-compatibility gate
/// to its rendered entries (ADR 0200). Returns the fixed failure label on any
/// refusal; no provider call happens on that path.
fn load_handover_context(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    handover: &TaskHandover,
    capacity: u64,
) -> Result<HandoverContext, &'static str> {
    let continuation = orch
        .context_continuation(
            request.project_id,
            request.task_id,
            &handover.target_provider,
            &handover.target_model,
            Some(capacity),
        )
        .map_err(|error| error.label())?;
    let rendered = continuation
        .entries
        .iter()
        .map(|entry| format!("{}: {}", entry.kind, entry.content))
        .collect::<Vec<_>>()
        .join("\n");
    let category = detect_category(&rendered);
    let output = orch
        .compress_action_output(ActionOutputDraft {
            project_id: request.project_id,
            task_id: request.task_id,
            model: &handover.target_model,
            action: RUNNER_HANDOVER_CONTEXT_ACTION,
            category,
            content: &rendered,
            max_bytes: RUNNER_HANDOVER_CONTEXT_MAX_BYTES,
        })
        .map_err(|error| error.label())?;
    handover_context_from_action(output)
}

/// Maps one gated action-output decision to the runner delivery: the filtered
/// text when compression applied, the content unchanged when a signal or
/// saturation marker suppressed it, and the fixed Q76 label when the
/// suppressed content does not fit the bound.
fn handover_context_from_action(output: ActionOutput) -> Result<HandoverContext, &'static str> {
    match output {
        ActionOutput::Compressed { filtered } => Ok(HandoverContext {
            text: filtered.text,
            compressed: true,
        }),
        ActionOutput::Uncompressed { content } => Ok(HandoverContext {
            text: content,
            compressed: false,
        }),
        ActionOutput::DoesNotFit { .. } => Err(HANDOVER_CONTEXT_TOO_LARGE),
    }
}

/// Records an applied handover-context compression as one `compression` step
/// outcome under the claim, idempotently per handover sequence: an existing
/// outcome for the same attempt and fingerprint is kept and nothing is
/// recorded again, so repeated resumes of the same handover attempt record the
/// compression once and cannot inflate loop evidence or the usage count.
/// Returns `false` when loop detection stopped the attempt and the fixed label
/// when the record is refused.
fn record_handover_compression(
    orch: &mut Orchestrator,
    claimed: &ClaimedTask,
    handover: &TaskHandover,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<bool, &'static str> {
    let fingerprint = format!("{RUNNER_HANDOVER_CONTEXT_ACTION}:{}", handover.handover_seq);
    let recorded = orch
        .list_step_outcomes(&claimed.task.project_id, &claimed.task.task_id)
        .map_err(|error| error.label())?;
    if recorded.iter().any(|outcome| {
        outcome.attempt == claimed.task.attempt
            && outcome.kind == StepKind::Compression
            && outcome.fingerprint == fingerprint
    }) {
        return Ok(true);
    }
    let fence = DelegationFence::from_claim(claimed)
        .map_err(|error| OrchestratorError::Storage(error).label())?;
    let result = orch
        .record_step_outcome(
            StepOutcomeInput {
                fence,
                kind: StepKind::Compression,
                fingerprint: &fingerprint,
                step: 2,
            },
            clock,
            redactor,
        )
        .map_err(|error| error.label())?;
    Ok(result.stop.is_none())
}

#[allow(clippy::too_many_arguments)]
fn run_continue(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    proof: LeaseProof<'_>,
    idem_key: String,
    continuation: Continuation,
    mut out: RunnerOutcome,
    active: &ActiveRoute,
    failover_scheduled: &Cell<bool>,
    claimed: &ClaimedTask,
) -> Result<RunnerOutcome, RunnerError> {
    let confirmed_read = match &continuation {
        Continuation::Report(_) => ConfirmedRead::Report,
        Continuation::Repository(reads) => ConfirmedRead::Repository {
            last_call: reads
                .last()
                .map(|retained| durable_call_index(&retained.call_id))
                .unwrap_or(1),
        },
        Continuation::Patch(_) => ConfirmedRead::Patch,
        Continuation::Cargo(commands) => ConfirmedRead::Cargo {
            last_call: commands.len().max(1) as u32,
        },
    };
    if let Some(label) = safe_point_label(orch, request, &SAFE_POINT_CONTINUE_STEPS, None)? {
        return block_at_safe_point(
            orch,
            request,
            label,
            Some(claimed),
            clock,
            redactor,
            &idem_key,
            out,
        );
    }
    if orch
        .heartbeat(
            request.project_id,
            request.task_id,
            proof,
            request.lease_seconds,
            clock.as_ref(),
        )
        .is_err()
    {
        out.outcome = "failed";
        out.reason = Some("lease_lost".to_string());
        out.status = outcome_status(orch, request.project_id, request.task_id);
        out.task_version = Some(task_version(orch, request)?);
        out.journal_state = journal_state(orch, request.project_id, request.task_id, &idem_key);
        return Ok(out);
    }
    // The continuation provider turn of a conversation-linked task re-checks
    // the same route gate before dispatch.
    if let Err(label) = revalidate_linked_task_route(orch, request, active, clock.as_ref())? {
        return finish_failed(orch, request, label, proof, out, clock, redactor, &idem_key);
    }
    let mut handover_context_message = None;
    if let Some(handover) = handover_attempt(orch, request, &claimed.task)? {
        let failover = request
            .failover
            .as_ref()
            .ok_or(RunnerError::InvalidInput("failover_config"))?;
        let loaded =
            match load_handover_context(orch, request, &handover, failover.target_context_tokens) {
                Ok(loaded) => loaded,
                Err(label) => {
                    return finish_failed(
                        orch, request, label, proof, out, clock, redactor, &idem_key,
                    );
                }
            };
        if loaded.compressed {
            match record_handover_compression(orch, claimed, &handover, clock.as_ref(), redactor) {
                Ok(true) => {}
                // Defensive: a repeated compression of the same handover is
                // skipped above, so this branch only fires if loop detection
                // can still stop the attempt.
                Ok(false) => {
                    out.outcome = "failed";
                    out.reason = Some("loop_detected".to_string());
                    out.status = outcome_status(orch, request.project_id, request.task_id);
                    out.task_version = Some(task_version(orch, request)?);
                    out.journal_state =
                        journal_state(orch, request.project_id, request.task_id, &idem_key);
                    return Ok(out);
                }
                Err(label) => {
                    return finish_failed(
                        orch, request, label, proof, out, clock, redactor, &idem_key,
                    );
                }
            }
        }
        handover_context_message = Some(format!("{HANDOVER_CONTEXT_PREFIX}{}", loaded.text));
    }
    let (client, context) = runner_client(request, active);
    let provider_failure_label: Cell<Option<&'static str>> = Cell::new(None);
    let provider_turns = Cell::new(0u32);
    let usage_unrecorded = Cell::new(0u32);
    let usage_unrecorded_label: Cell<Option<&'static str>> = Cell::new(None);
    let cancel = ClaimCancel::default();
    let route_refusal: Cell<Option<&'static str>> = Cell::new(None);
    let route_refusal_ref = &route_refusal;
    let provider = |provider_request: &ProviderRequest| {
        // Every continuation provider turn of a conversation-linked task
        // re-checks the shared route gate before the call.
        match revalidate_linked_task_route(orch, request, active, clock.as_ref()) {
            Ok(Ok(())) => {}
            Ok(Err(label)) => {
                route_refusal_ref.set(Some(label));
                return Vec::new();
            }
            Err(_) => {
                route_refusal_ref.set(Some("source_unavailable"));
                return Vec::new();
            }
        }
        let events = provider_call(
            &client,
            &context,
            provider_request,
            &provider_turns,
            &provider_failure_label,
            &|| cancel.poll(orch, request, proof.lease_epoch),
        );
        if let Err(label) = record_usage(orch, request, &events, clock.as_ref(), redactor) {
            usage_unrecorded_label.set(usage_unrecorded_label.get().or(Some(label)));
            usage_unrecorded.set(usage_unrecorded.get() + 1);
        }
        events
    };
    let messages = match handover_context_message {
        // One user message keeps the report exchange's pinned role sequence
        // and avoids consecutive user messages; the retained context
        // precedes the goal.
        Some(context) => vec![Message::new(
            Role::User,
            format!("{context}\n\n{}", request.goal),
        )],
        None => vec![Message::new(Role::User, request.goal)],
    };
    let request_message = provider_request(request, active, messages);
    let result = match &continuation {
        Continuation::Report(citation) => {
            run_report_continuation(request_message, citation, provider, || false)
        }
        Continuation::Repository(reads) => {
            run_repository_reads_continuation(request_message, reads, provider, || false)
        }
        Continuation::Patch(patch) => {
            run_repository_patch_continuation(request_message, patch, provider, || false)
        }
        Continuation::Cargo(commands) => {
            run_cargo_continuation(request_message, commands, provider, || false)
        }
    };
    out.provider_turns = provider_turns.get();
    out.usage_unrecorded = usage_unrecorded.get();
    out.usage_unrecorded_label = usage_unrecorded_label.get();
    out.tool_dispatched = false;
    if let Some(stop) = cancel.stop() {
        return finish_cancelled(
            orch, request, stop, claimed, clock, redactor, &idem_key, out,
        );
    }
    if let Some(label) = route_refusal.get() {
        return finish_failed(orch, request, label, proof, out, clock, redactor, &idem_key);
    }
    if let Some(label) = disclosure_refusal(provider_failure_label.get()) {
        return block_undisclosed(
            orch,
            request,
            label,
            proof,
            out,
            clock.as_ref(),
            redactor,
            &idem_key,
        );
    }
    finish_continuation(
        orch,
        request,
        clock,
        redactor,
        proof,
        &idem_key,
        result,
        provider_failure_label.get(),
        confirmed_read,
        out,
        active,
        failover_scheduled,
        claimed,
    )
}

/// Pauses a task whose provider call the disclosure check refused (Q278): it
/// blocks with the content-free label, and a resume checks again.
#[allow(clippy::too_many_arguments)]
fn block_undisclosed(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    label: &str,
    proof: LeaseProof<'_>,
    mut out: RunnerOutcome,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
    idem_key: &str,
) -> Result<RunnerOutcome, RunnerError> {
    let Some(blocked) = orch.database_mut().block_claimed_task(
        request.project_id,
        request.task_id,
        proof.lease_epoch,
        label,
        clock,
        redactor,
    )?
    else {
        return released_outcome(orch, request, out, idem_key);
    };
    out.outcome = "failed";
    out.reason = Some(label.to_string());
    out.status = Some(blocked.status.as_str().to_string());
    out.task_version = Some(blocked.version);
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    Ok(out)
}

fn disclosure_refusal(label: Option<&'static str>) -> Option<&'static str> {
    label.filter(|label| label.starts_with("disclosure_"))
}

#[allow(clippy::too_many_arguments)]
fn finalize_from_checkpoint(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    proof: LeaseProof<'_>,
    idem_key: String,
    citation: Citation,
    checkpoint_version: u32,
    mut out: RunnerOutcome,
    claimed: &ClaimedTask,
) -> Result<RunnerOutcome, RunnerError> {
    if let Some(label) = steering_step_label(orch, request, &SAFE_POINT_CONTINUE_STEPS)? {
        return block_at_safe_point(
            orch,
            request,
            label,
            Some(claimed),
            clock,
            redactor,
            &idem_key,
            out,
        );
    }
    let answer = format!(
        "`{}` failed at `{}:{}`.",
        citation.test, citation.file, citation.line
    );
    if redaction_would_change(redactor, &json!({"answer": answer})) {
        return finish_failed(
            orch,
            request,
            "redaction_failed",
            proof,
            out,
            clock,
            redactor,
            &idem_key,
        );
    }
    if let Err(error) = orch.heartbeat(
        request.project_id,
        request.task_id,
        proof,
        request.lease_seconds,
        clock.as_ref(),
    ) {
        out.reason = Some(error.label().to_string());
        out.status = outcome_status(orch, request.project_id, request.task_id);
        out.journal_state = journal_state(orch, request.project_id, request.task_id, &idem_key);
        return Ok(out);
    }
    out.checkpoint_version = Some(checkpoint_version);
    let version = task_version(orch, request)?;
    match orch.finish(
        &FinishRequest {
            project_id: request.project_id,
            task_id: request.task_id,
            expected_version: version,
            proof,
            outcome: FinishOutcome::Completed,
        },
        clock.as_ref(),
        redactor,
    ) {
        Ok(task) => {
            out.outcome = "completed";
            out.status = Some(task.status.as_str().to_string());
            out.answer = Some(answer);
            out.task_version = Some(task.version);
            out.journal_state = Some("confirmed");
            Ok(out)
        }
        Err(OrchestratorError::Storage(error)) if is_lease_failure(&error) => {
            out.reason = Some(storage_label(&error).to_string());
            out.status = outcome_status(orch, request.project_id, request.task_id);
            out.journal_state = Some("confirmed");
            Ok(out)
        }
        Err(OrchestratorError::Storage(error))
            if claim_released(orch, request, proof.lease_epoch, &error)? =>
        {
            released_outcome(orch, request, out, &idem_key)
        }
        Err(error) => Err(RunnerError::Orchestrator(error)),
    }
}

fn failure_label(result: &RunResult, provider_label: Option<&'static str>) -> &'static str {
    if result.outcome == Outcome::Cancelled {
        "cancelled"
    } else if result.outcome == Outcome::CitationMismatch {
        "citation_mismatch"
    } else if result.outcome == Outcome::MissingEvidence {
        "missing_evidence"
    } else if result.outcome == Outcome::ReportUnavailable {
        "report_unavailable"
    } else if result.outcome == Outcome::InvalidStream {
        "invalid_stream"
    } else if result.outcome == Outcome::ToolTimeout {
        "tool_timeout"
    } else {
        provider_label
            .or_else(|| result.provider_error.map(ErrorKind::as_str))
            .unwrap_or("provider_failed")
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_continuation(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    proof: LeaseProof<'_>,
    idem_key: &str,
    result: RunResult,
    provider_label: Option<&'static str>,
    confirmed_read: ConfirmedRead,
    out: RunnerOutcome,
    active: &ActiveRoute,
    failover_scheduled: &Cell<bool>,
    claimed: &ClaimedTask,
) -> Result<RunnerOutcome, RunnerError> {
    if result.outcome == Outcome::Completed {
        let Some(answer) = result.answer.clone().filter(|value| !value.is_empty()) else {
            return finish_failed(
                orch,
                request,
                "missing_evidence",
                proof,
                out,
                clock,
                redactor,
                idem_key,
            );
        };
        if redaction_would_change(redactor, &json!({"answer": answer})) {
            return finish_failed(
                orch,
                request,
                "redaction_failed",
                proof,
                out,
                clock,
                redactor,
                idem_key,
            );
        }
        return finish_completed(
            orch,
            request,
            answer,
            idem_key,
            proof,
            out,
            clock,
            redactor,
            claimed,
            confirmed_read,
        );
    }
    if result.outcome == Outcome::Waiting {
        return finish_waiting(
            orch,
            request,
            clock,
            redactor,
            &result,
            idem_key,
            out,
            proof,
            active,
            failover_scheduled,
            provider_label,
        );
    }
    let label = failure_label(&result, provider_label);
    finish_failed(orch, request, label, proof, out, clock, redactor, idem_key)
}

#[allow(clippy::too_many_arguments)]
fn finish_waiting(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    result: &RunResult,
    idem_key: &str,
    out: RunnerOutcome,
    proof: LeaseProof<'_>,
    active: &ActiveRoute,
    failover_scheduled: &Cell<bool>,
    provider_label: Option<&'static str>,
) -> Result<RunnerOutcome, RunnerError> {
    // Authentication failures and context overflow are fixed refusals with no
    // failover (FT-03); a transient rate limit keeps the bounded quota wait.
    // A locked credential gate is a manual credential wait, not a provider
    // authentication failure.
    if let Some(kind) = result.provider_error
        && provider_label != Some("credential")
        && matches!(
            kind,
            ErrorKind::AuthExpired | ErrorKind::AuthRevoked | ErrorKind::ContextOverflow
        )
    {
        return finish_failed(
            orch,
            request,
            kind.as_str(),
            proof,
            out,
            clock,
            redactor,
            idem_key,
        );
    }
    if matches!(result.provider_error, Some(ErrorKind::QuotaExhausted))
        && let Some(failover) = request.failover.as_ref()
    {
        // A dispatched/prepared/uncertain journal row must be reconciled before
        // another route proceeds; an unconfirmed effect never triggers
        // failover. With no unreconciled row a first turn (no effect yet) and a
        // confirmed effect both hand over, including more than one handover per
        // task (FT-03).
        if orch
            .database()
            .has_unreconciled_journal(request.project_id, request.task_id)?
        {
            return finish_uncertain(
                orch,
                request,
                "quota_exhausted",
                out,
                clock,
                redactor,
                idem_key,
            );
        }
        return finish_failover(
            orch,
            request,
            clock,
            redactor,
            result,
            idem_key,
            out,
            proof,
            active,
            failover,
            failover_scheduled,
        );
    }
    let mut out = out;
    let wait_label = match result.wait_reason {
        Some("approval") => "approval",
        Some("credential") => "credential",
        _ => match result.provider_error {
            Some(ErrorKind::RateLimited) | Some(ErrorKind::QuotaExhausted) => "quota",
            Some(ErrorKind::AuthExpired) | Some(ErrorKind::AuthRevoked) => "credential",
            _ => "provider",
        },
    };
    let (wait_reason, detail) = match wait_label {
        "approval" => (WaitReason::Approval, "approval"),
        "credential" => (
            WaitReason::Credential,
            result
                .provider_error
                .map(ErrorKind::as_str)
                .unwrap_or("credential"),
        ),
        "quota" => (
            WaitReason::Quota,
            result
                .provider_error
                .map(ErrorKind::as_str)
                .unwrap_or("quota"),
        ),
        _ => (WaitReason::Input, "input"),
    };
    let now = clock.now_unix_seconds();
    let next_eligible_at = if matches!(wait_reason, WaitReason::Quota) {
        reported_reset_at(result.reset_at, result.retry_after_s, now)
    } else {
        None
    };
    // A quota or rate-limit wait with a due time strictly in the future is
    // auto-resumable at that time; waits without a future due time and
    // approval, credential or input waits stay operator controlled.
    let resume_policy = if matches!(wait_reason, WaitReason::Quota)
        && next_eligible_at.is_some_and(|due| due > now)
    {
        ResumePolicy::Auto
    } else {
        ResumePolicy::Manual
    };
    let waited = match orch.wait_fenced(
        &WaitRequest {
            project_id: request.project_id,
            task_id: request.task_id,
            expected_version: task_version(orch, request)?,
            reason: wait_reason,
            resume_policy,
            next_eligible_at,
        },
        proof,
        clock.as_ref(),
        redactor,
    ) {
        Ok(waited) => waited,
        Err(OrchestratorError::Storage(error))
            if claim_released(orch, request, proof.lease_epoch, &error)? =>
        {
            return released_outcome(orch, request, out, idem_key);
        }
        Err(OrchestratorError::Storage(error)) if is_lease_denial(&error) => {
            return lease_failure_outcome(orch, request, &error, out, idem_key);
        }
        Err(error) => return Err(RunnerError::Orchestrator(error)),
    };
    out.outcome = "waiting";
    out.status = Some(waited.status.as_str().to_string());
    out.reason = Some(detail.to_string());
    out.wait_reason = Some(wait_reason.as_str().to_string());
    out.task_version = Some(waited.version);
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn finish_failover(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    result: &RunResult,
    idem_key: &str,
    out: RunnerOutcome,
    proof: LeaseProof<'_>,
    active: &ActiveRoute,
    failover: &RunnerFailover<'_>,
    failover_scheduled: &Cell<bool>,
) -> Result<RunnerOutcome, RunnerError> {
    let mut out = out;
    let kind = result
        .provider_error
        .filter(|kind| matches!(kind, ErrorKind::QuotaExhausted))
        .ok_or(RunnerError::InvalidInput("failover_config"))?;
    let label = kind.as_str();
    if let Err(error) = orch.heartbeat(
        request.project_id,
        request.task_id,
        proof,
        request.lease_seconds,
        clock.as_ref(),
    ) {
        out.outcome = "failed";
        out.reason = Some(error.label().to_string());
        out.status = outcome_status(orch, request.project_id, request.task_id);
        out.task_version = Some(task_version(orch, request)?);
        out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
        return Ok(out);
    }
    // All configured routes are already used/exhausted as handover targets:
    // no candidate remains, so the task parks in a durable quota wait. A
    // provider-reported known reset waits automatic at that exact reset; an
    // unknown reset parks manual with no due time (FT-03).
    if remaining_failover_candidates(orch, request, failover.candidates)?.is_empty() {
        return finish_exhausted_failover_wait(
            orch, request, clock, redactor, result, proof, out, idem_key,
        );
    }
    let task = current_task(orch, request.project_id, request.task_id)?;
    let checkpoint_version = orch
        .database()
        .latest_checkpoint_version(request.project_id, request.task_id)?
        .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?
        .version;
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: request.goal,
    }];
    let semantic_entries: [ContextEntryDraft<'_>; 0] = [];
    let loss_notes: [&str; 0] = [];
    let build = FailoverHandoverBuildFields {
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: failover.rotation_tokens_before,
            tokens_after: failover.rotation_tokens_after,
        },
        authority_entries: &authority_entries,
        semantic_entries: &semantic_entries,
        loss_notes: &loss_notes,
    };
    let note = failover.decision_note;
    let handover_fields = FailoverHandoverFields {
        source_provider: failover.source_provider.as_str(),
        source_model: active.model_id.as_str(),
        source_session: failover.source_session,
        target_session: failover.target_session,
        checkpoint_version,
        context_version: 0,
        target_context_tokens: Some(failover.target_context_tokens),
        actor: failover.actor,
        note,
        build: Some(build),
    };
    // The failure handler applies a wait from the executing attempt state and
    // a handover only from an eligible terminal state. Try the executing state
    // first: a wait (fallback denied) commits atomically, while a selected
    // handover is refused with `handover_task_state` and rolled back without
    // any write; the attempt is then finished failed and the handler runs
    // again over the same durable state.
    let resolution = match invoke_failure_handler(
        orch,
        request,
        clock.as_ref(),
        redactor,
        task.version,
        kind,
        result,
        active,
        failover,
        &handover_fields,
        Some(proof),
    ) {
        Ok(resolution) => resolution,
        Err(RunnerError::Orchestrator(OrchestratorError::Storage(StorageError::Handover(
            "handover_task_state",
        )))) => {
            if let Err(error) = orch.heartbeat(
                request.project_id,
                request.task_id,
                proof,
                request.lease_seconds,
                clock.as_ref(),
            ) {
                out.outcome = "failed";
                out.reason = Some(error.label().to_string());
                out.status = outcome_status(orch, request.project_id, request.task_id);
                out.task_version = Some(task_version(orch, request)?);
                out.journal_state =
                    journal_state(orch, request.project_id, request.task_id, idem_key);
                return Ok(out);
            }
            let mut failed = finish_failed(
                orch,
                request,
                label,
                proof,
                out.clone(),
                clock.clone(),
                redactor,
                idem_key,
            )?;
            let failed_task = current_task(orch, request.project_id, request.task_id)?;
            if failed_task.status != TaskStatus::Failed {
                return Ok(failed);
            }
            let resolution = match invoke_failure_handler(
                orch,
                request,
                clock.as_ref(),
                redactor,
                failed_task.version,
                kind,
                result,
                active,
                failover,
                &handover_fields,
                None,
            ) {
                Ok(resolution) => resolution,
                Err(RunnerError::Orchestrator(OrchestratorError::Storage(
                    StorageError::Handover(label)
                    | StorageError::Quota(label)
                    | StorageError::Context(label),
                ))) => {
                    // The attempt is already failed; a residual handover or
                    // decision refusal (for example a protected context floor
                    // above the host capacity or a redacted note) is reported
                    // as the failed outcome with its fixed label.
                    failed.outcome = "failed";
                    failed.reason = Some(label.to_string());
                    failed.status = Some(failed_task.status.as_str().to_string());
                    failed.task_version = Some(failed_task.version);
                    failed.journal_state =
                        journal_state(orch, request.project_id, request.task_id, idem_key);
                    return Ok(failed);
                }
                Err(RunnerError::Orchestrator(OrchestratorError::Storage(error)))
                    if is_lease_denial(&error) =>
                {
                    return lease_failure_outcome(orch, request, &error, failed, idem_key);
                }
                Err(error) => return Err(error),
            };
            if let FailoverResolution::Handover { outcome, .. } = &resolution {
                failover_scheduled.set(true);
                failed.outcome = "failed";
                failed.status = Some(outcome.task.status.as_str().to_string());
                failed.task_version = Some(outcome.task.version);
                failed.reason = Some(label.to_string());
                return Ok(failed);
            }
            resolution
        }
        Err(RunnerError::Orchestrator(OrchestratorError::Storage(error)))
            if claim_released(orch, request, proof.lease_epoch, &error)? =>
        {
            return released_outcome(orch, request, out, idem_key);
        }
        Err(RunnerError::Orchestrator(OrchestratorError::Storage(error)))
            if is_lease_denial(&error) =>
        {
            return lease_failure_outcome(orch, request, &error, out, idem_key);
        }
        Err(error) => return Err(error),
    };
    match resolution {
        FailoverResolution::Handover { outcome, .. } => {
            // Only reachable when the executing state already allowed the
            // handover; keep the metadata for completeness.
            failover_scheduled.set(true);
            out.outcome = "failed";
            out.status = Some(outcome.task.status.as_str().to_string());
            out.task_version = Some(outcome.task.version);
            out.reason = Some(label.to_string());
            Ok(out)
        }
        FailoverResolution::Waiting { task: waited, .. } => {
            out.outcome = "waiting";
            out.status = Some(waited.status.as_str().to_string());
            out.reason = Some(label.to_string());
            out.wait_reason = Some(
                waited
                    .wait_reason
                    .clone()
                    .unwrap_or_else(|| "quota".to_string()),
            );
            out.task_version = Some(waited.version);
            out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
            Ok(out)
        }
        FailoverResolution::WaitExhausted(_) => {
            park_exhausted_wait(orch, request, proof, out, clock, redactor, idem_key)
        }
        FailoverResolution::Recorded(_) => {
            finish_failed(orch, request, label, proof, out, clock, redactor, idem_key)
        }
    }
}

/// Wait attempts this task already used: every quota failure that selected no
/// route left one durable decision record, written with its wait, so the count
/// survives restarts. A full (truncated) decision list counts as used up.
fn durable_wait_attempt(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
) -> Result<u32, RunnerError> {
    let decisions = orch.list_failover_decisions(request.project_id, request.task_id)?;
    if decisions.len() >= MAX_QUOTA_LIST {
        return Ok(u32::MAX);
    }
    let waits = decisions
        .iter()
        .filter(|decision| {
            decision.failure_class == FailureClass::Quota && decision.selected_provider.is_none()
        })
        .count();
    Ok(u32::try_from(waits).unwrap_or(u32::MAX))
}

/// Parks a task whose wait attempts are used up: no due time and no automatic
/// resume, so only the owner can cause another provider request.
#[allow(clippy::too_many_arguments)]
fn park_exhausted_wait(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    proof: LeaseProof<'_>,
    mut out: RunnerOutcome,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    idem_key: &str,
) -> Result<RunnerOutcome, RunnerError> {
    let waited = match orch.wait_fenced(
        &WaitRequest {
            project_id: request.project_id,
            task_id: request.task_id,
            expected_version: task_version(orch, request)?,
            reason: WaitReason::Quota,
            resume_policy: ResumePolicy::Manual,
            next_eligible_at: None,
        },
        proof,
        clock.as_ref(),
        redactor,
    ) {
        Ok(waited) => waited,
        Err(OrchestratorError::Storage(error))
            if claim_released(orch, request, proof.lease_epoch, &error)? =>
        {
            return released_outcome(orch, request, out, idem_key);
        }
        Err(OrchestratorError::Storage(error)) if is_lease_denial(&error) => {
            return lease_failure_outcome(orch, request, &error, out, idem_key);
        }
        Err(error) => return Err(RunnerError::Orchestrator(error)),
    };
    out.outcome = "waiting";
    out.status = Some(waited.status.as_str().to_string());
    out.reason = Some("quota_wait_exhausted".to_string());
    out.wait_reason = Some(WaitReason::Quota.as_str().to_string());
    out.task_version = Some(waited.version);
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    Ok(out)
}

/// The reset time a provider reported: the absolute time, else `now` plus the
/// retry-after delay. A delay that does not fit is ignored.
fn reported_reset_at(reset_at: Option<i64>, retry_after_s: Option<u64>, now: i64) -> Option<i64> {
    reset_at.or_else(|| now.checked_add(i64::try_from(retry_after_s?).ok()?))
}

/// Candidate routes of a handover attempt after removing every route already
/// used as a handover target of this task. Configured route order stays the
/// exact dispatch order and an exhausted route is never dispatched again
/// (FT-03). The primary route of a fresh attempt is not a handover target and
/// stays subject to durable quota/policy state as before.
fn remaining_failover_candidates(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    candidates: &[RouteCandidate],
) -> Result<Vec<RouteCandidate>, RunnerError> {
    let prior_targets: Vec<(String, String)> = orch
        .list_handovers(request.project_id, request.task_id)?
        .into_iter()
        .map(|handover| (handover.target_provider, handover.target_model))
        .collect();
    Ok(candidates
        .iter()
        .filter(|candidate| {
            !prior_targets.iter().any(|(provider, model)| {
                provider == candidate.provider.as_str() && model == &candidate.model
            })
        })
        .cloned()
        .collect())
}

/// Durable all-exhausted quota wait: no active lease, no further provider
/// request; a provider-reported known reset waits automatic at that exact
/// time, an unknown reset parks manual with no due time and only an explicit
/// resume can continue (FT-03).
#[allow(clippy::too_many_arguments)]
fn finish_exhausted_failover_wait(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    result: &RunResult,
    proof: LeaseProof<'_>,
    mut out: RunnerOutcome,
    idem_key: &str,
) -> Result<RunnerOutcome, RunnerError> {
    let now = clock.now_unix_seconds();
    let reset = reported_reset_at(result.reset_at, result.retry_after_s, now).filter(|r| *r > now);
    let resume_policy = if reset.is_some() {
        ResumePolicy::Auto
    } else {
        ResumePolicy::Manual
    };
    let waited = match orch.wait_fenced(
        &WaitRequest {
            project_id: request.project_id,
            task_id: request.task_id,
            expected_version: task_version(orch, request)?,
            reason: WaitReason::Quota,
            resume_policy,
            next_eligible_at: reset,
        },
        proof,
        clock.as_ref(),
        redactor,
    ) {
        Ok(waited) => waited,
        Err(OrchestratorError::Storage(error))
            if claim_released(orch, request, proof.lease_epoch, &error)? =>
        {
            return released_outcome(orch, request, out, idem_key);
        }
        Err(OrchestratorError::Storage(error)) if is_lease_denial(&error) => {
            return lease_failure_outcome(orch, request, &error, out, idem_key);
        }
        Err(error) => return Err(RunnerError::Orchestrator(error)),
    };
    out.outcome = "waiting";
    out.status = Some(waited.status.as_str().to_string());
    out.reason = Some(
        if reset.is_some() {
            "quota_exhausted"
        } else {
            "quota_wait_exhausted"
        }
        .to_string(),
    );
    out.wait_reason = Some(WaitReason::Quota.as_str().to_string());
    out.task_version = Some(waited.version);
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn invoke_failure_handler(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
    expected_task_version: u32,
    kind: ErrorKind,
    result: &RunResult,
    active: &ActiveRoute,
    failover: &RunnerFailover<'_>,
    handover_fields: &FailoverHandoverFields<'_>,
    proof: Option<LeaseProof<'_>>,
) -> Result<FailoverResolution, RunnerError> {
    let breaker_key = route_breaker_key(
        failover.source_provider,
        &active.account_id,
        &active.model_id,
    );
    // The gate time the wait is planned from: after a backward clock jump the
    // durable watermark is ahead of the raw clock.
    let now = gate_now(orch.database(), clock)?;
    let mut candidates = remaining_failover_candidates(orch, request, failover.candidates)?;
    let durable_attempts = durable_wait_attempt(orch, request)?;
    let wait_attempt = durable_attempts.max(failover.wait_attempt);
    // A reported reset that is already over, or one after the last attempt,
    // must not schedule another automatic retry outside the backoff bounds.
    let quota_reset_at = reported_reset_at(result.reset_at, result.retry_after_s, now)
        .filter(|reset| *reset > now && wait_attempt < failover.wait_policy.max_attempts);
    let refs = TaskAuthorityRefs::default();
    let mut random = DeterministicRandom::new(u64::from(wait_attempt) + 1);
    refuse_undisclosed(&request.provider_auth, &mut candidates);
    let draft = ProviderFailureDraft {
        project_id: request.project_id,
        task_id: request.task_id,
        expected_task_version,
        failure: ProviderFailureInput::Normalized(kind),
        breaker_key: &breaker_key,
        breaker_failure_threshold: failover.breaker_failure_threshold,
        breaker_open_duration_s: failover.breaker_open_duration_s,
        quota_reset_at,
        wait_attempt,
        wait_policy: failover.wait_policy,
        wait_limit_seconds: failover.wait_limit_seconds,
        wait_resume_policy: failover.wait_resume_policy,
        candidates: &candidates,
        requirements: failover.requirements,
        handover: Some(handover_fields),
        decision_note: failover.decision_note,
        authority: None,
        authority_refs: &refs,
    };
    let handled = match proof {
        Some(proof) => orch.handle_provider_failure_with_billing_policy_fenced(
            draft,
            failover.require_paid_fallback_opt_in,
            proof,
            clock,
            &mut random,
            redactor,
        ),
        None => orch.handle_provider_failure_with_billing_policy(
            draft,
            failover.require_paid_fallback_opt_in,
            clock,
            &mut random,
            redactor,
        ),
    };
    match handled {
        Ok(resolution) => Ok(resolution),
        Err(OrchestratorError::Failover(label)) => Err(RunnerError::InvalidInput(label)),
        Err(error) => Err(RunnerError::Orchestrator(error)),
    }
}

fn finish_uncertain(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    reason: &str,
    mut out: RunnerOutcome,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    idem_key: &str,
) -> Result<RunnerOutcome, RunnerError> {
    orch.database_mut()
        .mark_effect_uncertain(idem_key, reason, clock.as_ref(), redactor)?;
    let task = current_task(orch, request.project_id, request.task_id)?;
    out.outcome = "failed";
    out.reason = Some(reason.to_string());
    out.status = Some(task.status.as_str().to_string());
    out.task_version = Some(task.version);
    out.journal_state = Some("uncertain");
    out.wait_reason = task.wait_reason.clone();
    Ok(out)
}

fn task_version(orch: &Orchestrator, request: &RunnerRequest<'_>) -> Result<u32, RunnerError> {
    Ok(current_task(orch, request.project_id, request.task_id)?.version)
}

#[allow(clippy::too_many_arguments)]
fn finish_completed(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    answer: String,
    idem_key: &str,
    proof: LeaseProof<'_>,
    mut out: RunnerOutcome,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    claimed: &ClaimedTask,
    confirmed_read: ConfirmedRead,
) -> Result<RunnerOutcome, RunnerError> {
    if let Some(label) = steering_step_label(orch, request, &SAFE_POINT_CONTINUE_STEPS)? {
        return block_at_safe_point(
            orch,
            request,
            label,
            Some(claimed),
            clock,
            redactor,
            idem_key,
            out,
        );
    }
    if let Err(error) = orch.heartbeat(
        request.project_id,
        request.task_id,
        proof,
        request.lease_seconds,
        clock.as_ref(),
    ) {
        out.reason = Some(error.label().to_string());
        out.status = outcome_status(orch, request.project_id, request.task_id);
        out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
        return Ok(out);
    }
    let mut draft = CheckpointDraft::minimal(3, request.goal, "complete");
    match confirmed_read {
        ConfirmedRead::Report => {
            draft.progress = vec!["report_read".into(), "citation_verified".into()];
            draft.verification = vec!["citation_verified".into()];
            draft.external_effects = vec![TOOL_NAME.into()];
        }
        ConfirmedRead::Repository { last_call } => {
            draft.progress = vec![
                "repository_read".into(),
                "path_confined".into(),
                durable_call_id(last_call),
            ];
            draft.verification = vec!["path_confined".into()];
            draft.external_effects = vec![READ_REPOSITORY_FILE_TOOL.into()];
        }
        ConfirmedRead::Patch => {
            draft.progress = vec![
                "repository_patch".into(),
                "patch_applied".into(),
                PATCH_CALL_ID.into(),
            ];
            draft.verification = vec!["patch_applied".into()];
            draft.external_effects = vec![APPLY_REPOSITORY_PATCH_TOOL.into()];
        }
        ConfirmedRead::Cargo { last_call } => {
            draft.progress = vec![
                "repository_cargo".into(),
                "cargo_command".into(),
                cargo_call_id(last_call),
            ];
            draft.verification = vec!["cargo_command_recorded".into()];
            draft.external_effects = vec![RUN_CARGO_COMMAND_TOOL.into()];
        }
    }
    let completion_checkpoint = orch.checkpoint(
        request.project_id,
        request.task_id,
        &draft,
        clock.as_ref(),
        redactor,
    )?;
    out.checkpoints += 1;
    out.checkpoint_version = Some(completion_checkpoint.version);

    let version = task_version(orch, request)?;
    match orch.finish(
        &FinishRequest {
            project_id: request.project_id,
            task_id: request.task_id,
            expected_version: version,
            proof,
            outcome: FinishOutcome::Completed,
        },
        clock.as_ref(),
        redactor,
    ) {
        Ok(task) => {
            out.outcome = "completed";
            out.status = Some(task.status.as_str().to_string());
            out.answer = Some(answer);
            out.task_version = Some(task.version);
            out.journal_state = Some("confirmed");
            Ok(out)
        }
        Err(OrchestratorError::Storage(error)) if is_lease_failure(&error) => {
            out.reason = Some(storage_label(&error).to_string());
            out.status = outcome_status(orch, request.project_id, request.task_id);
            out.journal_state = Some("confirmed");
            Ok(out)
        }
        Err(OrchestratorError::Storage(error))
            if claim_released(orch, request, proof.lease_epoch, &error)? =>
        {
            released_outcome(orch, request, out, idem_key)
        }
        Err(error) => Err(RunnerError::Orchestrator(error)),
    }
}

fn is_lease_failure(error: &StorageError) -> bool {
    matches!(
        error,
        StorageError::StaleLease { .. } | StorageError::LeaseExpired { .. }
    )
}

fn is_lease_denial(error: &StorageError) -> bool {
    matches!(
        error,
        StorageError::StaleLease { .. }
            | StorageError::LeaseExpired { .. }
            | StorageError::LeaseNotFound { .. }
    )
}

fn lease_failure_outcome(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    error: &StorageError,
    mut out: RunnerOutcome,
    idem_key: &str,
) -> Result<RunnerOutcome, RunnerError> {
    out.outcome = "failed";
    out.reason = Some(storage_label(error).to_string());
    out.status = outcome_status(orch, request.project_id, request.task_id);
    out.task_version = Some(task_version(orch, request)?);
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    Ok(out)
}

/// A pause, stop or cancel can release the claim while the invocation runs.
/// The storage refusal that follows is then a finished invocation, not a
/// service error.
fn claim_released(
    orch: &Orchestrator,
    request: &RunnerRequest<'_>,
    lease_epoch: u32,
    error: &StorageError,
) -> Result<bool, RunnerError> {
    if !matches!(
        error,
        StorageError::InvalidTaskTransition { .. }
            | StorageError::VersionConflict { .. }
            | StorageError::DelegationFence
            | StorageError::LeaseNotFound { .. }
    ) {
        return Ok(false);
    }
    let lease = orch
        .database()
        .get_lease(request.project_id, request.task_id)?;
    if lease
        .as_ref()
        .is_some_and(|lease| lease.lease_epoch == lease_epoch)
    {
        return Ok(false);
    }
    // A missing lease on a still active task keeps its own lease label.
    Ok(!matches!(error, StorageError::LeaseNotFound { .. })
        || !current_task(orch, request.project_id, request.task_id)?
            .status
            .requires_lease())
}

fn released_outcome(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    out: RunnerOutcome,
    idem_key: &str,
) -> Result<RunnerOutcome, RunnerError> {
    let released = StorageError::StaleLease {
        task_id: request.task_id.to_string(),
    };
    let mut out = lease_failure_outcome(orch, request, &released, out, idem_key)?;
    out.reason = Some("lease_lost".to_string());
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn finish_failed(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    reason: &str,
    proof: LeaseProof<'_>,
    mut out: RunnerOutcome,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    idem_key: &str,
) -> Result<RunnerOutcome, RunnerError> {
    out.reason = Some(reason.to_string());
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    let version = task_version(orch, request)?;
    match orch.finish(
        &FinishRequest {
            project_id: request.project_id,
            task_id: request.task_id,
            expected_version: version,
            proof,
            outcome: FinishOutcome::Failed { reason },
        },
        clock.as_ref(),
        redactor,
    ) {
        Ok(task) => {
            out.status = Some(task.status.as_str().to_string());
            out.task_version = Some(task.version);
            Ok(out)
        }
        Err(OrchestratorError::Storage(error)) if is_lease_failure(&error) => {
            if out.reason.is_none() {
                out.reason = Some(storage_label(&error).to_string());
            }
            out.status = outcome_status(orch, request.project_id, request.task_id);
            Ok(out)
        }
        Err(OrchestratorError::Storage(error))
            if claim_released(orch, request, proof.lease_epoch, &error)? =>
        {
            released_outcome(orch, request, out, idem_key)
        }
        Err(error) => Err(RunnerError::Orchestrator(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::clock::FixedClock;
    use impkeeper_core::ids::DeterministicRandom;
    use impkeeper_core::quota::{ProjectPolicy, RouteMode};
    use impkeeper_core::redaction::Redactor;
    use impkeeper_storage::FailoverDecisionDraft;

    #[test]
    fn reported_reset_prefers_the_absolute_time_and_ignores_an_oversized_delay() {
        assert_eq!(reported_reset_at(Some(7), Some(60), 1_000), Some(7));
        assert_eq!(reported_reset_at(None, Some(60), 1_000), Some(1_060));
        assert_eq!(reported_reset_at(None, None, 1_000), None);
        assert_eq!(reported_reset_at(None, Some(u64::MAX), 1_000), None);
        assert_eq!(reported_reset_at(None, Some(1), i64::MAX), None);
    }

    #[test]
    fn durable_wait_attempt_counts_quota_waits_and_treats_a_full_list_as_used_up() {
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = FixedClock::new(1000);
        let redactor = Redactor::empty();
        let mut orch = Orchestrator::open(
            dir.path().join("db.sqlite"),
            &clock,
            &mut DeterministicRandom::new(5),
        )
        .expect("open");
        orch.database_mut()
            .create_task("project-a", "t", &clock, &redactor)
            .expect("create");
        let request = RunnerRequest {
            project_id: "project-a",
            task_id: "t",
            goal: "goal",
            project_root: dir.path(),
            report: "report.json",
            owner: "worker",
            lease_seconds: 60,
            tool_deadline_seconds: None,
            approve_read: false,
            route: RunnerRoute {
                base_url: "http://127.0.0.1:9",
                model_id: "fixture-model",
                model_version: "1",
                max_output_tokens: None,
            },
            provider_auth: RunnerProviderAuth::LoopbackFixture,
            failover: None,
        };
        let record =
            |orch: &mut Orchestrator, class: FailureClass, selected: Option<(&str, &str)>| {
                orch.record_failover_decision(
                    FailoverDecisionDraft {
                        project_id: "project-a",
                        task_id: "t",
                        failure_class: class,
                        route_mode: RouteMode::Automatic,
                        policy: ProjectPolicy::Standard,
                        selected_provider: selected.map(|(provider, _)| provider),
                        selected_model: selected.map(|(_, model)| model),
                        selected_effort: None,
                        threshold_stage: crate::ThresholdStage::Normal,
                        paid_fallback_authorized: false,
                        paid_fallback_billed: false,
                        exclusions: &[],
                        note: "note",
                    },
                    &clock,
                    &redactor,
                )
                .expect("decision");
            };
        record(&mut orch, FailureClass::Quota, None);
        record(&mut orch, FailureClass::Network, None);
        record(
            &mut orch,
            FailureClass::Quota,
            Some(("openai_compatible", "fixture-model-b")),
        );
        assert_eq!(durable_wait_attempt(&orch, &request).expect("count"), 1);
        for _ in 3..MAX_QUOTA_LIST {
            record(&mut orch, FailureClass::Network, None);
        }
        assert_eq!(
            durable_wait_attempt(&orch, &request).expect("full"),
            u32::MAX
        );
    }

    // The version conflict between `task_version` and `finish` cannot be
    // injected through a whole invocation, so the predicate is tested alone.
    #[test]
    fn only_a_released_claim_turns_a_storage_refusal_into_an_outcome() {
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = FixedClock::new(1000);
        let redactor = Redactor::empty();
        let mut orch = Orchestrator::open(
            dir.path().join("db.sqlite"),
            &clock,
            &mut DeterministicRandom::new(5),
        )
        .expect("open");
        for step in impkeeper_storage::setup::SETUP_STEPS {
            orch.database_mut()
                .complete_setup_step(step, &json!({}), 1000)
                .expect("fixture setup step");
        }
        orch.database_mut()
            .activate_setup(1000)
            .expect("fixture setup activation");
        orch.database_mut()
            .create_task("project-a", "t", &clock, &redactor)
            .expect("create");
        orch.checkpoint(
            "project-a",
            "t",
            &CheckpointDraft::minimal(1, "goal", "next"),
            &clock,
            &redactor,
        )
        .expect("checkpoint");
        let claimed = orch
            .claim_next("project-a", "worker", 60, &clock, &redactor)
            .expect("claim")
            .expect("task");
        let epoch = claimed.lease.lease_epoch;
        let request = RunnerRequest {
            project_id: "project-a",
            task_id: "t",
            goal: "goal",
            project_root: dir.path(),
            report: "report.json",
            owner: "worker",
            lease_seconds: 60,
            tool_deadline_seconds: None,
            approve_read: false,
            route: RunnerRoute {
                base_url: "http://127.0.0.1:9",
                model_id: "fixture-model",
                model_version: "1",
                max_output_tokens: None,
            },
            provider_auth: RunnerProviderAuth::LoopbackFixture,
            failover: None,
        };
        let refusals = || {
            [
                StorageError::VersionConflict {
                    task_id: "t".into(),
                    expected: 1,
                    found: 2,
                },
                StorageError::InvalidTaskTransition {
                    task_id: "t".into(),
                    from: "paused".into(),
                    to: "completed".into(),
                },
                StorageError::DelegationFence,
                StorageError::LeaseNotFound {
                    task_id: "t".into(),
                },
            ]
        };
        for error in refusals() {
            assert!(!claim_released(&orch, &request, epoch, &error).expect("held"));
        }
        let version = orch
            .database()
            .get_task("project-a", "t")
            .expect("task")
            .version;
        orch.database_mut()
            .pause_task_at_checkpoint("project-a", "t", version, &clock, &redactor)
            .expect("pause");
        for error in refusals() {
            assert!(claim_released(&orch, &request, epoch, &error).expect("released"));
        }
        let unrelated = StorageError::Redaction(impkeeper_core::redaction::RedactionError::Failed);
        assert!(!claim_released(&orch, &request, epoch, &unrelated).expect("unrelated"));
    }

    // The bounded canonical snapshot cannot exceed the 256 KiB filter bound
    // end to end, so the Q76 label mapping is tested alone.
    #[test]
    fn suppressed_handover_context_above_the_bound_fails_with_the_q76_label() {
        let over_bound = ActionOutput::DoesNotFit {
            byte_len: RUNNER_HANDOVER_CONTEXT_MAX_BYTES + 1,
            max_bytes: RUNNER_HANDOVER_CONTEXT_MAX_BYTES,
        };
        assert_eq!(
            handover_context_from_action(over_bound).err(),
            Some(HANDOVER_CONTEXT_TOO_LARGE)
        );
        assert_eq!(HANDOVER_CONTEXT_TOO_LARGE, "handover_context_too_large");
        let unchanged = handover_context_from_action(ActionOutput::Uncompressed {
            content: "objective: goal".to_string(),
        })
        .expect("uncompressed");
        assert_eq!(unchanged.text, "objective: goal");
        assert!(!unchanged.compressed);
    }
}
