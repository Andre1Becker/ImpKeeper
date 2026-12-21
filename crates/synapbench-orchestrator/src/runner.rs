//! Headless single-task runner: durable WP05 task execution over the WP03
//! provider client, WP02 policy/approval boundary and the WP04 read-only
//! report loop.
//!
//! Only an explicit loopback `http` openai-compatible route is wired in this
//! slice. The provider boundary is either the synthetic loopback fixture
//! credential and consent gate or a WP02 broker credential source with a
//! caller-supplied WP03 runtime gate; a locked vault yields the existing
//! credential wait through the broker, and no live provider transport, vault
//! unlock flag or product-API write route is reachable from here. The verified report
//! read is recorded durably (step-2 checkpoint and confirmed journal receipt)
//! so an interrupted invocation resumes the same task without repeating it.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};
use synapbench_core::clock::Clock;
use synapbench_core::redaction::PayloadRedactor;
use synapbench_core::task::{ResumePolicy, TaskStatus, WaitReason};
use synapbench_providers::adapters::ProviderAdapter;
use synapbench_providers::capability::{
    ModelCapabilities, ProjectConstraints, ProviderRuntimeGate,
};
use synapbench_providers::client::{
    BrokerCredentialSource, CallContext, CredentialSource, CredentialState, ProviderClient,
    ProviderError, StaticCredentialSource,
};
use synapbench_providers::contract::{
    ErrorKind, Message, Modality, NormalizedEvent, ProviderKind, ProviderRequest, ResponseFormat,
    Role,
};
use synapbench_providers::transport::FixtureHttpTransport;
use synapbench_runtime::{
    ApprovalCheck, Citation, DispatchControls, Outcome, RunResult, ToolJob, run_report,
    run_report_continuation,
};
use synapbench_security::approvals::{
    ApprovalScope, ApprovalStore, ReauthProof, reject_model_authority,
};
use synapbench_security::broker::Broker;
use synapbench_security::policy::{PolicyEngine, RiskTier};
use synapbench_storage::{
    FinishOutcome, JournalEntry, JournalState, LeaseProof, NewEffect, StorageError, Task,
};
use thiserror::Error;

use crate::{CheckpointDraft, FinishRequest, Orchestrator, OrchestratorError, WaitRequest};

/// Version of the headless runner contract.
pub const RUNNER_CONTRACT_VERSION: u32 = 7;
/// Synthetic account id used by the loopback fixture route.
pub const RUNNER_LOOPBACK_ACCOUNT: &str = "loopback-fixture";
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
/// Fixed reason used when an unconfirmed dispatched read has no authoritative
/// read-back source on restart.
const READ_BACK_UNAVAILABLE: &str = "read_back_unavailable";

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
}

fn runner_capabilities() -> ModelCapabilities {
    ModelCapabilities {
        streaming: true,
        tools: true,
        modalities: vec![Modality::Text],
        ..ModelCapabilities::default()
    }
}

/// Explicit loopback provider route of one runner invocation.
#[derive(Debug, Clone)]
pub struct RunnerRoute<'a> {
    pub base_url: &'a str,
    pub model_id: &'a str,
    pub model_version: &'a str,
    pub max_output_tokens: Option<u32>,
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
        _ => "storage_error",
    }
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

fn valid_loopback_base_url(base_url: &str) -> Result<(), RunnerError> {
    let rest = base_url
        .strip_prefix("http://")
        .ok_or(RunnerError::InvalidInput("base_url"))?;
    if base_url.len() > MAX_MODEL_CHARS
        || !base_url.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b':' | b'/' | b'.' | b'_' | b'-' | b'[' | b']' | b'~')
        })
    {
        return Err(RunnerError::InvalidInput("base_url"));
    }
    let authority = rest.split('/').next().unwrap_or("");
    let (host, port) = if let Some(port) = authority.strip_prefix("[::1]:") {
        ("[::1]", port)
    } else {
        authority
            .rsplit_once(':')
            .ok_or(RunnerError::InvalidInput("base_url"))?
    };
    let port: u16 = port
        .parse()
        .map_err(|_| RunnerError::InvalidInput("base_url"))?;
    if port == 0 || !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return Err(RunnerError::InvalidInput("base_url"));
    }
    Ok(())
}

/// Canonical absolute project root bound into the approval scope. The
/// directory basename must equal the project id so an approved read cannot
/// silently target another project's directory.
fn canonical_project_root(request: &RunnerRequest<'_>) -> Result<String, RunnerError> {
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
    valid_loopback_base_url(request.route.base_url)?;
    valid_model_text("model_id", request.route.model_id)?;
    valid_model_text("model_version", request.route.model_version)?;
    if matches!(request.route.max_output_tokens, Some(0)) {
        return Err(RunnerError::InvalidInput("max_output_tokens"));
    }
    if let RunnerProviderAuth::Broker {
        account_id,
        credential_ref,
        ..
    } = &request.provider_auth
    {
        valid_token("provider_auth", account_id, MAX_TOKEN_CHARS)?;
        valid_token("provider_auth", credential_ref, MAX_TOKEN_CHARS)?;
    }
    Ok(())
}

fn redaction_would_change(redactor: &dyn PayloadRedactor, value: &Value) -> bool {
    match redactor.redact(value) {
        Ok(redacted) => &redacted != value,
        Err(_) => true,
    }
}

fn approval_scope(request: &RunnerRequest<'_>, project_root: &str) -> ApprovalScope {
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

fn provider_failure(err: &ProviderError) -> (ErrorKind, &'static str) {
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

/// Durable phase of one claimed task. `Continue` resumes the continuation
/// provider turn from a confirmed read receipt and its step-2 checkpoint;
/// `Finalize` only finishes a task whose step-3 completion checkpoint was
/// already saved.
enum Phase {
    Fresh,
    /// The read effect is `dispatched` without a receipt: claim the task first
    /// and then mark the unconfirmed effect uncertain under the claim.
    ReconcileUnconfirmed {
        idem_key: String,
    },
    Continue {
        citation: Citation,
    },
    Finalize {
        citation: Citation,
        checkpoint_version: u32,
    },
}

enum ResumeCheck {
    Phase(Phase),
    Outcome(RunnerOutcome),
}

fn runner_client(request: &RunnerRequest<'_>) -> (ProviderClient, CallContext) {
    let adapter = ProviderAdapter::openai_compatible(request.route.base_url);
    let (credentials, gate, context): (
        Arc<dyn CredentialSource>,
        Arc<dyn ProviderRuntimeGate>,
        CallContext,
    ) = match &request.provider_auth {
        RunnerProviderAuth::LoopbackFixture => (
            Arc::new(StaticCredentialSource::new(LOOPBACK_CREDENTIAL_VALUE)),
            Arc::new(LoopbackFixtureGate {
                model_id: request.route.model_id.to_string(),
                model_version: request.route.model_version.to_string(),
            }),
            CallContext {
                project_id: request.project_id.to_string(),
                task_id: request.task_id.to_string(),
                agent: "synapbench-runner".to_string(),
                tool: "provider".to_string(),
                operation: "generate".to_string(),
                account_id: RUNNER_LOOPBACK_ACCOUNT.to_string(),
                credential_ref: Some(LOOPBACK_CREDENTIAL_REF.to_string()),
                credential_state: CredentialState::Valid,
                workflow: None,
            },
        ),
        RunnerProviderAuth::Broker {
            broker,
            gate,
            account_id,
            credential_ref,
        } => (
            Arc::new(BrokerCredentialSource::new(Arc::clone(broker))),
            Arc::clone(gate),
            CallContext {
                project_id: request.project_id.to_string(),
                task_id: request.task_id.to_string(),
                agent: "synapbench-runner".to_string(),
                tool: "provider".to_string(),
                operation: "generate".to_string(),
                account_id: account_id.clone(),
                credential_ref: Some(credential_ref.clone()),
                credential_state: CredentialState::Valid,
                workflow: None,
            },
        ),
    };
    let client = ProviderClient::new(
        adapter,
        Arc::new(FixtureHttpTransport::default()),
        credentials,
        gate,
        runner_capabilities(),
    );
    (client, context)
}

fn provider_call(
    client: &ProviderClient,
    context: &CallContext,
    provider_request: &ProviderRequest,
    provider_turns: &Cell<u32>,
    provider_failure_label: &Cell<Option<&'static str>>,
) -> Vec<NormalizedEvent> {
    provider_turns.set(provider_turns.get() + 1);
    match client.call_with_cancel(context, provider_request, &|| false) {
        Ok(events) => events,
        Err(err) => {
            let (kind, label) = provider_failure(&err);
            provider_failure_label.set(Some(label));
            vec![NormalizedEvent::error(kind, None, None)]
        }
    }
}

fn provider_request(request: &RunnerRequest<'_>, messages: Vec<Message>) -> ProviderRequest {
    ProviderRequest {
        project_id: request.project_id.to_string(),
        task_id: request.task_id.to_string(),
        model_id: request.route.model_id.to_string(),
        model_version: request.route.model_version.to_string(),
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
    let idem_key = read_idem_key(request, task.attempt);
    let entry = match orch.database().get_journal(&idem_key) {
        Ok(entry) => entry,
        Err(StorageError::JournalNotFound { .. }) => {
            return Ok(ResumeCheck::Phase(Phase::Fresh));
        }
        Err(err) => return Err(RunnerError::Storage(err)),
    };
    if entry.project_id != request.project_id || entry.task_id != request.task_id {
        return Err(RunnerError::Storage(StorageError::JournalConflict {
            idem_key,
        }));
    }
    match entry.state {
        JournalState::Confirmed | JournalState::Reconciled => {
            let phase = resume_phase(&entry, request, orch)?;
            Ok(ResumeCheck::Phase(phase))
        }
        JournalState::Dispatched => {
            Ok(ResumeCheck::Phase(Phase::ReconcileUnconfirmed { idem_key }))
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
            Ok(ResumeCheck::Outcome(reconciliation_outcome(
                request,
                &task,
                "uncertain",
            )))
        }
        JournalState::Prepared => {
            if entry.payload.get("project").and_then(Value::as_str) != Some(request.project_id)
                || entry.payload.get("report").and_then(Value::as_str) != Some(request.report)
            {
                return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
            }
            Ok(ResumeCheck::Phase(Phase::Fresh))
        }
        JournalState::Rejected | JournalState::Compensated => {
            let mut out = RunnerOutcome::base(request);
            out.outcome = "failed";
            out.reason = Some("journal_conflict".to_string());
            out.status = Some(task.status.as_str().to_string());
            out.task_version = Some(task.version);
            out.journal_state = Some(entry.state.as_str());
            Ok(ResumeCheck::Outcome(out))
        }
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

/// Validates a confirmed read receipt and the retained checkpoint against the
/// request. Any mismatch fails closed before a claim.
fn resume_phase(
    entry: &JournalEntry,
    request: &RunnerRequest<'_>,
    orch: &Orchestrator,
) -> Result<Phase, RunnerError> {
    if entry.payload.get("project").and_then(Value::as_str) != Some(request.project_id)
        || entry.payload.get("report").and_then(Value::as_str) != Some(request.report)
    {
        return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
    }
    let Some(receipt_report) = entry
        .receipt
        .as_ref()
        .and_then(|receipt| receipt.get("report"))
    else {
        return Err(RunnerError::InvalidInput("resume_binding_mismatch"));
    };
    let bytes = serde_json::to_vec(receipt_report)
        .map_err(|_| RunnerError::InvalidInput("resume_binding_mismatch"))?;
    let citation =
        Citation::parse(&bytes).ok_or(RunnerError::InvalidInput("resume_binding_mismatch"))?;
    let checkpoint = orch
        .database()
        .latest_checkpoint_version(request.project_id, request.task_id)?
        .ok_or(RunnerError::InvalidInput("resume_checkpoint_missing"))?;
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
    if checkpoint.state.get("goal").and_then(Value::as_str) != Some(request.goal) {
        return Err(RunnerError::InvalidInput("resume_goal_mismatch"));
    }
    match checkpoint.step {
        2 => Ok(Phase::Continue { citation }),
        3 => Ok(Phase::Finalize {
            citation,
            checkpoint_version: checkpoint.version,
        }),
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
    validate_request(request)?;
    if redaction_would_change(redactor, &json!({"goal": request.goal})) {
        return Err(RunnerError::InvalidInput("redaction_failed"));
    }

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
                        out.journal_state = journal_state(
                            orch,
                            request.project_id,
                            request.task_id,
                            &read_idem_key(request, task.attempt),
                        );
                        return Ok(out);
                    }
                    orch.database_mut().reclaim_stale_lease(
                        request.project_id,
                        request.task_id,
                        clock.as_ref(),
                        redactor,
                    )?;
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

    let Some(claimed) = orch.claim_next(
        request.project_id,
        request.owner,
        request.lease_seconds,
        clock.as_ref(),
        redactor,
    )?
    else {
        let mut out = RunnerOutcome::base(request);
        out.outcome = "no_eligible_task";
        out.status = outcome_status(orch, request.project_id, request.task_id);
        return Ok(out);
    };

    if claimed.task.task_id != request.task_id {
        orch.block(
            request.project_id,
            &claimed.task.task_id,
            claimed.task.version,
            "queue_head_mismatch",
            clock.as_ref(),
            redactor,
        )?;
        let mut out = RunnerOutcome::base(request);
        out.reason = Some("queue_head_mismatch".to_string());
        out.status = outcome_status(orch, request.project_id, request.task_id);
        return Ok(out);
    }

    let lease_epoch = claimed.lease.lease_epoch;
    let attempt = claimed.attempt.attempt_number;
    let result = run_claimed(
        orch,
        request,
        job,
        clock.clone(),
        redactor,
        lease_epoch,
        attempt,
        phase,
    );
    if result.is_err()
        && let Ok(task) = orch
            .database()
            .get_task(request.project_id, request.task_id)
        && !task.status.is_terminal()
        && task.status != TaskStatus::Reconciling
    {
        let _ = orch.block(
            request.project_id,
            request.task_id,
            task.version,
            "runner_error",
            clock.as_ref(),
            redactor,
        );
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn run_claimed(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    job: ToolJob,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    lease_epoch: u32,
    attempt: u32,
    phase: Phase,
) -> Result<RunnerOutcome, RunnerError> {
    let proof = LeaseProof {
        owner: request.owner,
        lease_epoch,
    };
    let idem_key = read_idem_key(request, attempt);
    let mut out = RunnerOutcome::base(request);
    out.lease_epoch = Some(lease_epoch);
    match phase {
        Phase::Fresh => run_fresh(orch, request, job, clock, redactor, proof, idem_key, out),
        Phase::ReconcileUnconfirmed { idem_key } => {
            reconcile_unconfirmed(orch, request, clock, redactor, &idem_key, out)
        }
        Phase::Continue { citation } => run_continue(
            orch, request, clock, redactor, proof, idem_key, citation, out,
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
        ),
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
) -> Result<RunnerOutcome, RunnerError> {
    let effect_id = idem_key.clone();

    let (client, context) = runner_client(request);
    let initial = CheckpointDraft::minimal(
        1,
        request.goal,
        "read the bound test report and verify the citation",
    );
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
    let approvals = ApprovalStore::new(Box::new(ArcClock(clock.clone())));
    let scope = approval_scope(request, &project_root);
    let approval_id = approvals
        .submit(scope.clone(), None, true)
        .map_err(|_| RunnerError::Approval)?;
    if request.approve_read {
        let principal = reject_model_authority("owner").map_err(|_| RunnerError::Approval)?;
        let proof = ReauthProof::from_authenticated_session(
            &principal,
            "headless-owner-session",
            clock.now_unix_seconds(),
        );
        approvals
            .approve(&approval_id, &scope, "owner", Some(&proof))
            .map_err(|_| RunnerError::Approval)?;
    }
    let policy = PolicyEngine::new();

    let dispatched = Cell::new(false);
    let confirmed = Cell::new(false);
    let gate_failure: Cell<Option<&'static str>> = Cell::new(None);
    let provider_failure_label: Cell<Option<&'static str>> = Cell::new(None);
    let provider_turns = Cell::new(0u32);
    let payload = json!({"project": request.project_id, "report": request.report});
    let deadline = request
        .tool_deadline_seconds
        .map(|seconds| clock.now_unix_seconds() + i64::from(seconds));
    let clock_ref: Option<&dyn Clock> = deadline.map(|_| clock.as_ref());

    let provider = |provider_request: &ProviderRequest| {
        provider_call(
            &client,
            &context,
            provider_request,
            &provider_turns,
            &provider_failure_label,
        )
    };

    let project_id = request.project_id;
    let task_id = request.task_id;
    let goal = request.goal;
    let lease_seconds = request.lease_seconds;
    let idem_key_ref = idem_key.as_str();
    let effect_id_ref = effect_id.as_str();
    let payload_ref = &payload;
    let gate_clock = clock.clone();
    let orch_cell = RefCell::new(&mut *orch);
    let dispatched_ref = &dispatched;
    let confirmed_ref = &confirmed;
    let gate_failure_ref = &gate_failure;
    let saved_checkpoints_ref = &saved_checkpoints;
    let saved_checkpoint_version_ref = &saved_checkpoint_version;
    let dispatch_gate = {
        let orch_cell = &orch_cell;
        let gate_clock = gate_clock.clone();
        move || -> Result<(), &'static str> {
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
                gate_failure_ref.set(Some("lease_lost"));
                return Err("lease_lost");
            }
            if redaction_would_change(redactor, payload_ref) {
                gate_failure_ref.set(Some("redaction_failed"));
                return Err("redaction_failed");
            }
            let effect = NewEffect {
                project_id,
                task_id,
                idem_key: idem_key_ref,
                effect_id: effect_id_ref,
                payload: payload_ref,
            };
            if orch
                .database_mut()
                .prepare_effect(&effect, gate_clock.as_ref(), redactor)
                .is_err()
            {
                gate_failure_ref.set(Some("journal_prepare_failed"));
                return Err("journal_prepare_failed");
            }
            match orch.database_mut().try_mark_dispatched(
                idem_key_ref,
                gate_clock.as_ref(),
                redactor,
            ) {
                Ok(Some(_)) => {
                    dispatched_ref.set(true);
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

    let controls = DispatchControls {
        isolation_required: false,
        isolation_satisfied: true,
        approval: Some(ApprovalCheck {
            store: &approvals,
            approval_id: approval_id.as_str(),
            presented_scope: &scope,
        }),
        credential: None,
        dispatch_gate: Some(Box::new(dispatch_gate)),
        report_read: Some(Box::new(report_read)),
        deadline,
        clock: clock_ref,
    };
    let initial_request = provider_request(
        request,
        vec![Message {
            role: Role::User,
            content: request.goal.to_string(),
        }],
    );
    let result = run_report(initial_request, &policy, controls, provider, job, || false);

    out.provider_turns = provider_turns.get();
    out.tool_dispatched = dispatched.get();
    out.checkpoints = saved_checkpoints.get();
    out.checkpoint_version = saved_checkpoint_version.get();

    if result.outcome == Outcome::HookFailed {
        let label = result.denial_reason.unwrap_or("hook_failed");
        out.outcome = "failed";
        out.reason = Some(label.to_string());
        out.status = outcome_status(orch, request.project_id, request.task_id);
        out.journal_state = journal_state(orch, request.project_id, request.task_id, &idem_key);
        return Ok(out);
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
                &idem_key,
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
                &idem_key,
            );
        }
        return finish_completed(
            orch, request, answer, &idem_key, proof, out, clock, redactor,
        );
    }

    if result.outcome == Outcome::Waiting {
        if !confirmed.get() && dispatched.get() {
            let detail = result
                .provider_error
                .map(ErrorKind::as_str)
                .unwrap_or("provider");
            return finish_uncertain(orch, request, detail, out, clock, redactor, &idem_key);
        }
        return finish_waiting(orch, request, clock, redactor, &result, &idem_key, out);
    }

    if result.outcome == Outcome::ToolDenied {
        let label = gate_failure
            .get()
            .or(result.denial_reason)
            .unwrap_or("tool_denied");
        if label == "journal_conflict"
            && let Ok(entry) = orch.database().get_journal(&idem_key)
            && entry.project_id == request.project_id
            && entry.task_id == request.task_id
            && matches!(
                entry.state,
                JournalState::Dispatched | JournalState::Uncertain
            )
        {
            return finish_uncertain(orch, request, label, out, clock, redactor, &idem_key);
        }
        return finish_failed(orch, request, label, proof, out, clock, redactor, &idem_key);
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
            &idem_key,
        );
    }
    if dispatched.get() {
        return finish_uncertain(
            orch,
            request,
            failure_label,
            out,
            clock,
            redactor,
            &idem_key,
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
        &idem_key,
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

#[allow(clippy::too_many_arguments)]
fn run_continue(
    orch: &mut Orchestrator,
    request: &RunnerRequest<'_>,
    clock: Arc<dyn Clock>,
    redactor: &dyn PayloadRedactor,
    proof: LeaseProof<'_>,
    idem_key: String,
    citation: Citation,
    mut out: RunnerOutcome,
) -> Result<RunnerOutcome, RunnerError> {
    let (client, context) = runner_client(request);
    let provider_failure_label: Cell<Option<&'static str>> = Cell::new(None);
    let provider_turns = Cell::new(0u32);
    let provider = |provider_request: &ProviderRequest| {
        provider_call(
            &client,
            &context,
            provider_request,
            &provider_turns,
            &provider_failure_label,
        )
    };
    let tool_message = serde_json::to_string(&citation)
        .map_err(|_| RunnerError::InvalidInput("resume_binding_mismatch"))?;
    let request_message = provider_request(
        request,
        vec![
            Message {
                role: Role::User,
                content: request.goal.to_string(),
            },
            Message {
                role: Role::Tool,
                content: tool_message,
            },
        ],
    );
    let result = run_report_continuation(request_message, &citation, provider, || false);
    out.provider_turns = provider_turns.get();
    out.tool_dispatched = false;
    finish_continuation(
        orch,
        request,
        clock,
        redactor,
        proof,
        &idem_key,
        result,
        provider_failure_label.get(),
        out,
    )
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
) -> Result<RunnerOutcome, RunnerError> {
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
    out: RunnerOutcome,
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
        return finish_completed(orch, request, answer, idem_key, proof, out, clock, redactor);
    }
    if result.outcome == Outcome::Waiting {
        return finish_waiting(orch, request, clock, redactor, &result, idem_key, out);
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
) -> Result<RunnerOutcome, RunnerError> {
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
        result
            .reset_at
            .or_else(|| result.retry_after_s.map(|seconds| now + seconds as i64))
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
    let waited = orch.wait(
        &WaitRequest {
            project_id: request.project_id,
            task_id: request.task_id,
            expected_version: task_version(orch, request)?,
            reason: wait_reason,
            resume_policy,
            next_eligible_at,
        },
        clock.as_ref(),
        redactor,
    )?;
    out.outcome = "waiting";
    out.status = Some(waited.status.as_str().to_string());
    out.reason = Some(detail.to_string());
    out.wait_reason = Some(wait_reason.as_str().to_string());
    out.task_version = Some(waited.version);
    out.journal_state = journal_state(orch, request.project_id, request.task_id, idem_key);
    Ok(out)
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
) -> Result<RunnerOutcome, RunnerError> {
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
    draft.progress = vec!["report_read".into(), "citation_verified".into()];
    draft.verification = vec!["citation_verified".into()];
    draft.external_effects = vec![TOOL_NAME.into()];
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
        Err(error) => Err(RunnerError::Orchestrator(error)),
    }
}

fn is_lease_failure(error: &StorageError) -> bool {
    matches!(
        error,
        StorageError::StaleLease { .. } | StorageError::LeaseExpired { .. }
    )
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
        Err(error) => Err(RunnerError::Orchestrator(error)),
    }
}
