use std::cell::Cell;
mod support;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{ResumePolicy, TaskStatus};
use impkeeper_orchestrator::{
    AuthorityStores, CheckpointDraft, ContextEntryDraft, ContextHandoverDraft,
    FailoverHandoverBuildFields, FailoverHandoverFields, FailoverResolution, FinishRequest,
    HandoverKind, LinkedCheckpointRequest, Orchestrator, OrchestratorError, ProviderFailureDraft,
    ProviderFailureInput, RecoveryAuthority, RotationReason, RotationResource, TaskAuthorityRefs,
    TaskRevalidation,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::contract::{Effort, ErrorKind, ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_security::approvals::{ApprovalScope, ApprovalStatus, ApprovalStore};
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, Grant, TargetRule};
use impkeeper_security::policy::RiskTier;
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{
    DelegationFence, EffectReceiver, FailoverActionDraft, FailoverApplyDraft,
    FailoverContextBuildDraft, FailoverDecisionDraft, FailoverHandoverDraft, FinishOutcome,
    JournalState, LeaseProof, NewEffect, ReadBack, ReceiverError, ReplayOutcome, StorageError,
};
use rusqlite::Connection;
use serde_json::{Value, json};

const PROJECT: &str = "project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-handover-continuity-canary-wp05";

struct SharedClock(Arc<FixedClock>);
impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

struct AppliedReceiver {
    dispatch: Cell<usize>,
    read_back: Cell<usize>,
}

impl AppliedReceiver {
    fn new() -> Self {
        Self {
            dispatch: Cell::new(0),
            read_back: Cell::new(0),
        }
    }
}

impl EffectReceiver for AppliedReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        _payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        self.dispatch.set(self.dispatch.get() + 1);
        Ok(json!({"ok": true}))
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        self.read_back.set(self.read_back.get() + 1);
        ReadBack::Applied {
            receipt: json!({"ok": true}),
        }
    }
}

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

/// Fails only when the value contains the canary, so decision-payload
/// redaction passes and the action-stage redaction paths are exercised.
struct SelectiveFailingRedactor;

impl PayloadRedactor for SelectiveFailingRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        if serde_json::to_string(value)
            .map(|text| text.contains(CANARY))
            .unwrap_or(true)
        {
            return Err(RedactionError::Failed);
        }
        Ok(value.clone())
    }
}

/// Replaces an `EXPAND` marker with 300 characters so a redacted loss note
/// expands beyond its recorded bound.
struct ExpandingRedactor;

fn expand_value(value: Value) -> Value {
    match value {
        Value::String(text) if text.contains("EXPAND") => Value::String("x".repeat(300)),
        Value::String(text) => Value::String(text),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| (key, expand_value(item)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(expand_value).collect()),
        other => other,
    }
}

impl PayloadRedactor for ExpandingRedactor {
    fn redact(&self, value: &Value) -> Result<Value, RedactionError> {
        Ok(expand_value(value.clone()))
    }
}

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create_task(orch: &mut Orchestrator, clock: &FixedClock, task: &str) {
    orch.database_mut()
        .create_task(PROJECT, task, clock, &Redactor::empty())
        .expect("create task");
}

fn version(orch: &Orchestrator, task: &str) -> u32 {
    orch.database()
        .get_task(PROJECT, task)
        .expect("task")
        .version
}

fn build_stores(dir: &Path, clock: &Arc<FixedClock>) -> (Arc<ApprovalStore>, Broker) {
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(clock.clone()));
    let audit = Arc::new(AuditLog::open(&dir.join("audit.sqlite"), clock_dyn.clone()).unwrap());
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(clock.clone()))));
    let mut random = DeterministicRandom::new(11);
    let kdf = KdfParams::fixture(&mut random).unwrap();
    let mut vault = Vault::create(
        &dir.join("vault.syn"),
        b"fixture-passphrase",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .unwrap();
    vault
        .put_secret(
            PROJECT,
            "cred-active",
            "api_key",
            "Fixture credential",
            b"fixture-secret",
        )
        .unwrap();
    let broker = Broker::new(
        vault,
        approvals.clone(),
        audit,
        clock_dyn,
        Redactor::empty(),
    );
    (approvals, broker)
}

fn grant(id: &str, task_id: Option<&str>) -> Grant {
    Grant {
        id: id.to_string(),
        credential_ref: "cred-active".to_string(),
        project_id: PROJECT.to_string(),
        agent: "fixture-agent".to_string(),
        tool: "fixture".to_string(),
        operation: "fixture_op".to_string(),
        target: TargetRule {
            allowed_hosts: vec!["api.fixture.test".to_string()],
            allowed_ports: vec![443],
            allowed_path_prefix: Some("/v1".to_string()),
            allowed_resolved_ips: vec!["203.0.113.10".to_string()],
        },
        task_id: task_id.map(str::to_string),
        workflow: None,
        expires_at: None,
        one_time: false,
        approval_id: None,
        created_at: NOW,
        revoked: false,
        consumed: false,
    }
}

fn task_scope(task_id: &str) -> ApprovalScope {
    ApprovalScope {
        project_id: PROJECT.to_string(),
        task_id: task_id.to_string(),
        tool: "fixture".to_string(),
        operation: "fixture_op".to_string(),
        target: "fixture-target".to_string(),
        parameters: json!({}),
        credential_scope: vec![],
        risk: RiskTier::R2Modify,
    }
}

fn candidate(provider: ProviderKind, account: &str, model: &str) -> RouteCandidate {
    RouteCandidate {
        provider,
        account_id: account.to_string(),
        model: model.to_string(),
        model_version: "v1".into(),
        effort: Some(Effort::Medium),
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: !provider.is_local(),
        consented: true,
        manual_selected: false,
        supports_tools: true,
        supports_structured: true,
        context_tokens: 200_000,
        quality_tier: 3,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::unknown(),
        cost_micros: 100,
        fallback_billed: false,
        disclosure_refused: false,
    }
}

fn events(orch: &Orchestrator, task: &str) -> Vec<impkeeper_core::event::EventEnvelope> {
    match orch
        .database()
        .replay(PROJECT, task, None)
        .expect("replay events")
    {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn storage_label<T>(result: Result<T, StorageError>) -> String {
    match result {
        Ok(_) => panic!("expected storage refusal"),
        Err(StorageError::InvalidInput(reason)) => reason,
        Err(StorageError::Quota(reason))
        | Err(StorageError::Handover(reason))
        | Err(StorageError::Context(reason)) => reason.to_string(),
        Err(other) => format!("other: {other:?}"),
    }
}

fn provider_build<'a>(
    entries: &'a [ContextEntryDraft<'a>],
    semantic: &'a [ContextEntryDraft<'a>],
    notes: &'a [&'a str],
    resource: RotationResource,
) -> FailoverContextBuildDraft<'a> {
    FailoverContextBuildDraft {
        rotation_reason: RotationReason::ProviderChange,
        resource,
        authority_entries: entries,
        semantic_entries: semantic,
        loss_notes: notes,
    }
}

fn decision_draft<'a>(
    provider: Option<&'a str>,
    model: Option<&'a str>,
) -> FailoverDecisionDraft<'a> {
    decision_for(PROJECT, "fail-build", provider, model)
}

fn decision_for<'a>(
    project_id: &'a str,
    task_id: &'a str,
    provider: Option<&'a str>,
    model: Option<&'a str>,
) -> FailoverDecisionDraft<'a> {
    FailoverDecisionDraft {
        project_id,
        task_id,
        failure_class: impkeeper_core::quota::FailureClass::Quota,
        route_mode: impkeeper_orchestrator::RouteMode::Automatic,
        policy: impkeeper_orchestrator::ProjectPolicy::Standard,
        selected_provider: provider,
        selected_model: model,
        selected_effort: None,
        threshold_stage: impkeeper_orchestrator::ThresholdStage::Normal,
        paid_fallback_authorized: false,
        paid_fallback_billed: false,
        exclusions: &[],
        note: "failover build",
    }
}

fn handover_draft<'a>(
    checkpoint_version: u32,
    context_version: u32,
    target_provider: &'a str,
    target_model: &'a str,
    build: Option<FailoverContextBuildDraft<'a>>,
) -> FailoverHandoverDraft<'a> {
    FailoverHandoverDraft {
        source_provider: "openai",
        source_model: "gpt",
        target_provider,
        target_model,
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version,
        context_version,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "failover handover",
        build,
    }
}

fn db_contains(path: &Path, needle: &str) -> bool {
    let bytes = needle.as_bytes();
    for suffix in ["", "-wal", "-shm"] {
        let candidate = PathBuf::from(format!("{}{}", path.display(), suffix));
        if let Ok(data) = std::fs::read(&candidate)
            && data.windows(bytes.len()).any(|window| window == bytes)
        {
            return true;
        }
    }
    false
}

/// Paused task `fail-build` with one retained checkpoint.
fn paused_task(path: &Path, clock: &FixedClock) -> (Orchestrator, u32) {
    let mut orch = open_orch(path, clock);
    create_task(&mut orch, clock, "fail-build");
    let claim = orch
        .claim_next(PROJECT, "worker", 600, clock, &Redactor::empty())
        .expect("claim")
        .expect("claimed");
    orch.pause(
        PROJECT,
        "fail-build",
        claim.task.version,
        &CheckpointDraft::minimal(1, "failover goal", "continue on target"),
        clock,
        &Redactor::empty(),
    )
    .expect("pause");
    let checkpoint_version = orch
        .database()
        .latest_checkpoint_version(PROJECT, "fail-build")
        .expect("checkpoint")
        .expect("latest checkpoint")
        .version;
    (orch, checkpoint_version)
}

#[test]
fn failover_build_commits_canonical_context_handover_and_continuation() {
    assert_eq!(impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION, 54);
    assert_eq!(impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION, 7);
    assert_eq!(impkeeper_core::QUOTA_FAILOVER_CONTRACT_VERSION, 9);
    assert_eq!(impkeeper_core::SESSION_HANDOVER_CONTRACT_VERSION, 1);
    assert_eq!(impkeeper_core::DB_SCHEMA_VERSION, 51);

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("failover-build.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let redactor = Redactor::empty();
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    broker
        .store_grant(grant("g-live", None))
        .expect("store grant");

    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, "fail-build");
    let claim = orch
        .claim_next(PROJECT, "worker", 600, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "fail-build",
                idem_key: "idem-conf",
                effect_id: "effect-conf",
                payload: &json!({"step": "confirmed"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare confirmed");
    orch.database_mut()
        .try_mark_dispatched("idem-conf", &clock, &redactor)
        .expect("dispatch confirmed");
    orch.database_mut()
        .confirm_effect("idem-conf", &json!({"ok": true}), &clock, &redactor)
        .expect("confirm confirmed");
    orch.pause(
        PROJECT,
        "fail-build",
        claim.task.version,
        &CheckpointDraft::minimal(1, "failover goal", "continue on target"),
        &clock,
        &redactor,
    )
    .expect("pause");
    let checkpoint_version = orch
        .database()
        .latest_checkpoint_version(PROJECT, "fail-build")
        .expect("checkpoint")
        .expect("latest checkpoint")
        .version;
    let paused = orch
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task");

    let objective = format!("finish failover task {CANARY}");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: objective.as_str(),
    }];
    let semantic_entries = [ContextEntryDraft {
        kind: "semantic.plan",
        content: "verify on target provider",
    }];
    let loss_note = format!("provider cache {CANARY} omitted");
    let loss_notes = [loss_note.as_str()];
    let note = format!("failover {CANARY}");
    let build = FailoverHandoverBuildFields {
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 900,
            tokens_after: 300,
        },
        authority_entries: &authority_entries,
        semantic_entries: &semantic_entries,
        loss_notes: &loss_notes,
    };
    let handover_fields = FailoverHandoverFields {
        source_provider: "openai",
        source_model: "gpt",
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version,
        context_version: 0,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: &note,
        build: Some(build),
    };
    let breaker_key =
        impkeeper_orchestrator::route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");
    let candidates = [candidate(ProviderKind::Anthropic, "acct-b", "claude")];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let refs = TaskAuthorityRefs {
        grant_ids: vec!["g-live".to_string()],
        ..TaskAuthorityRefs::default()
    };
    let events_before = events(&orch, "fail-build").len();
    let mut random = DeterministicRandom::new(5);
    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                breaker_key: &breaker_key,
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: Some(&handover_fields),
                decision_note: "provider failover",
                authority: Some(&authority),
                authority_refs: &refs,
            },
            &clock,
            &mut random,
            &canary_redactor,
        )
        .expect("failover handover");
    let FailoverResolution::Handover { decision, outcome } = resolution else {
        panic!("expected failover handover");
    };
    assert_eq!(decision.selected_provider.as_deref(), Some("anthropic"));
    assert_eq!(decision.selected_model.as_deref(), Some("claude"));
    assert_eq!(outcome.handover.kind, HandoverKind::Failover);
    assert_eq!(outcome.handover.handover_seq, 1);
    assert_eq!(outcome.handover.context_version, 1);
    assert_eq!(outcome.handover.checkpoint_version, checkpoint_version);
    assert_eq!(outcome.handover.target_provider, "anthropic");
    assert_eq!(outcome.task.status, TaskStatus::Queued);
    assert_eq!(outcome.task.attempt, 2);
    assert_eq!(
        outcome.attempt.settings,
        json!({"handover_seq": 1, "checkpoint_version": checkpoint_version, "context_version": 1})
    );
    assert_eq!(
        outcome.attempt.mode,
        impkeeper_storage::AttemptMode::Handover
    );
    assert_eq!(outcome.attempt.handover_seq, Some(1));
    assert!(!outcome.handover.note.contains(CANARY));
    assert!(outcome.handover.note.contains("[REDACTED]"));

    // Snapshot built in the recorded deterministic order with redacted content.
    let snapshot = orch
        .context_snapshot(PROJECT, "fail-build", 1)
        .expect("snapshot")
        .expect("snapshot row");
    let kinds: Vec<&str> = snapshot.entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec!["task_status", "checkpoint", "objective", "semantic.plan"]
    );
    assert!(snapshot.entries[2].content.contains("[REDACTED]"));
    assert!(!snapshot.entries[2].content.contains(CANARY));
    assert_eq!(snapshot.loss_notes.len(), 1);
    assert!(snapshot.loss_notes[0].contains("[REDACTED]"));
    assert!(!snapshot.loss_notes[0].contains(CANARY));
    assert_eq!(snapshot.entries[1].content, "version=1;step=1");

    let rotations = orch
        .list_context_rotations(PROJECT, "fail-build")
        .expect("rotations");
    assert_eq!(rotations.len(), 1);
    assert_eq!(rotations[0].reason, RotationReason::ProviderChange);
    assert_eq!(rotations[0].rotation_seq, 1);
    assert_eq!(rotations[0].compression_requests, 0);
    assert_eq!(rotations[0].tokens_before, 900);
    assert_eq!(rotations[0].tokens_after, 300);
    assert_eq!(
        orch.compression_request_state(PROJECT, "fail-build")
            .expect("state"),
        0
    );
    assert!(!format!("{rotations:?}").contains(CANARY));

    // Fixed event order after the pre-failure history: decision at the old
    // version, then context rotation, handover and status change at the new one.
    let after = &events(&orch, "fail-build")[events_before..];
    let names: Vec<EventType> = after.iter().map(|event| event.event_type).collect();
    assert_eq!(
        names,
        vec![
            EventType::FailoverDecisionRecorded,
            EventType::ContextRotated,
            EventType::TaskHandoverRecorded,
            EventType::TaskStatusChanged,
        ]
    );
    assert_eq!(after[0].state_version, paused.version);
    assert_eq!(after[1].state_version, paused.version + 1);
    assert_eq!(after[2].state_version, paused.version + 1);
    assert_eq!(after[3].state_version, paused.version + 1);

    // Continuation serves the built snapshot with no provider cache or handle.
    let continuation = orch
        .context_continuation(PROJECT, "fail-build", "anthropic", "claude", Some(100_000))
        .expect("continuation");
    assert_eq!(continuation.handover_seq, 1);
    assert_eq!(continuation.kind, HandoverKind::Failover);
    assert_eq!(continuation.context_version, 1);
    assert_eq!(continuation.entries, snapshot.entries);
    assert_eq!(continuation.loss_notes, snapshot.loss_notes);
    assert_eq!(
        continuation.protected_context_floor,
        impkeeper_orchestrator::protected_context_floor(&snapshot.entries)
    );
    let rendered = format!("{continuation:?}");
    assert!(!rendered.contains(CANARY));
    for forbidden in [
        "provider_session_id",
        "session_id",
        "cache_key",
        "reasoning_handle",
        "hidden_reasoning",
    ] {
        assert!(!rendered.contains(forbidden), "forbidden {forbidden}");
    }

    // Reopen and replay reproduce the same records.
    drop(orch);
    let reopened = open_orch(&path, &clock);
    assert_eq!(
        reopened
            .context_snapshot(PROJECT, "fail-build", 1)
            .expect("snapshot")
            .expect("snapshot row"),
        snapshot
    );
    assert_eq!(
        reopened
            .list_context_rotations(PROJECT, "fail-build")
            .expect("rotations"),
        rotations
    );
    assert_eq!(
        reopened
            .list_handovers(PROJECT, "fail-build")
            .expect("handovers")[0]
            .context_version,
        1
    );
    assert!(!db_contains(&path, CANARY));
    assert_eq!(
        reopened
            .database()
            .get_journal("idem-conf")
            .expect("journal")
            .state,
        JournalState::Confirmed
    );

    // A retry or fresh attempt after the failover build handover never repeats
    // the confirmed operation.
    let mut reopened = reopened;
    let claimed = reopened
        .claim_next(PROJECT, "worker-3", 60, &clock, &redactor)
        .expect("claim")
        .expect("claimed replacement attempt");
    assert_eq!(claimed.attempt.attempt_number, 2);
    let failed = reopened
        .finish(
            &FinishRequest {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                outcome: FinishOutcome::Failed {
                    reason: "fixture_failure",
                },
            },
            &clock,
            &redactor,
        )
        .expect("fail replacement attempt");
    let restarted = reopened
        .restart(
            PROJECT,
            "fail-build",
            failed.version,
            &json!({"model": "claude"}),
            &clock,
            &redactor,
        )
        .expect("restart after failover build");
    assert_eq!(restarted.attempt, 3);
    let restart_attempt = reopened
        .database()
        .list_attempts(PROJECT, "fail-build")
        .expect("attempts")
        .into_iter()
        .find(|attempt| attempt.attempt_number == 3)
        .expect("restart attempt");
    assert_eq!(
        restart_attempt.mode,
        impkeeper_storage::AttemptMode::Restart
    );
    let existing = reopened
        .database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "fail-build",
                idem_key: "idem-conf",
                effect_id: "effect-conf",
                payload: &json!({"step": "confirmed"}),
            },
            &clock,
            &redactor,
        )
        .expect("idempotent prepare after restart");
    assert_eq!(existing.state, JournalState::Confirmed);
    assert!(
        reopened
            .database_mut()
            .try_mark_dispatched("idem-conf", &clock, &redactor)
            .expect("dispatch check")
            .is_none()
    );
}

#[test]
fn failover_build_validation_order_refuses_without_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("failover-build-refusals.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let (mut orch, checkpoint_version) = paused_task(&path, &clock);
    let paused = orch
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task");
    let baseline_events = events(&orch, "fail-build").len();

    let ok_authority = [ContextEntryDraft {
        kind: "objective",
        content: "finish",
    }];
    let ok_semantic = [ContextEntryDraft {
        kind: "semantic.plan",
        content: "verify",
    }];
    let ok_loss_notes: [&str; 0] = [];
    let bad_kind_entry = [ContextEntryDraft {
        kind: "task_status",
        content: "forged",
    }];
    let duplicate_entry = [
        ContextEntryDraft {
            kind: "objective",
            content: "one",
        },
        ContextEntryDraft {
            kind: "objective",
            content: "two",
        },
    ];
    let bad_semantic = [ContextEntryDraft {
        kind: "plan",
        content: "not semantic prefixed",
    }];
    let too_many_notes = ["a"; 17];
    let resource = RotationResource {
        tokens_before: 100,
        tokens_after: 50,
    };

    let cases: Vec<(&str, FailoverHandoverDraft<'_>)> = vec![
        (
            "failover_handover_context",
            handover_draft(
                checkpoint_version,
                1,
                "anthropic",
                "claude",
                Some(provider_build(
                    &ok_authority,
                    &ok_semantic,
                    &ok_loss_notes,
                    resource,
                )),
            ),
        ),
        (
            "failover_handover_context",
            handover_draft(checkpoint_version, 0, "anthropic", "claude", None),
        ),
        (
            "context_handover_rotation",
            handover_draft(
                checkpoint_version,
                0,
                "anthropic",
                "claude",
                Some(FailoverContextBuildDraft {
                    rotation_reason: RotationReason::Manual,
                    resource,
                    authority_entries: &ok_authority,
                    semantic_entries: &ok_semantic,
                    loss_notes: &ok_loss_notes,
                }),
            ),
        ),
        (
            "context_rotation",
            handover_draft(
                checkpoint_version,
                0,
                "anthropic",
                "claude",
                Some(FailoverContextBuildDraft {
                    rotation_reason: RotationReason::ProviderChange,
                    resource: RotationResource {
                        tokens_before: u64::MAX,
                        tokens_after: 0,
                    },
                    authority_entries: &ok_authority,
                    semantic_entries: &ok_semantic,
                    loss_notes: &ok_loss_notes,
                }),
            ),
        ),
        (
            "context_handover_authority",
            handover_draft(
                checkpoint_version,
                0,
                "anthropic",
                "claude",
                Some(provider_build(
                    &bad_kind_entry,
                    &ok_semantic,
                    &ok_loss_notes,
                    resource,
                )),
            ),
        ),
        (
            "context_handover_authority",
            handover_draft(
                checkpoint_version,
                0,
                "anthropic",
                "claude",
                Some(provider_build(
                    &duplicate_entry,
                    &ok_semantic,
                    &ok_loss_notes,
                    resource,
                )),
            ),
        ),
        (
            "context_handover_authority",
            handover_draft(
                checkpoint_version,
                0,
                "anthropic",
                "claude",
                Some(provider_build(
                    &ok_authority,
                    &bad_semantic,
                    &ok_loss_notes,
                    resource,
                )),
            ),
        ),
        (
            "handover_context",
            handover_draft(
                checkpoint_version,
                0,
                "anthropic",
                "claude",
                Some(provider_build(
                    &ok_authority,
                    &ok_semantic,
                    &too_many_notes,
                    resource,
                )),
            ),
        ),
        (
            "handover_context_too_small",
            FailoverHandoverDraft {
                target_context_tokens: Some(1),
                ..handover_draft(
                    checkpoint_version,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(&ok_authority, &ok_semantic, &[], resource)),
                )
            },
        ),
        (
            "handover_checkpoint_missing",
            handover_draft(
                99,
                0,
                "anthropic",
                "claude",
                Some(provider_build(
                    &ok_authority,
                    &ok_semantic,
                    &ok_loss_notes,
                    resource,
                )),
            ),
        ),
        (
            "failover_handover_mismatch",
            handover_draft(
                checkpoint_version,
                0,
                "openai",
                "gpt",
                Some(provider_build(
                    &ok_authority,
                    &ok_semantic,
                    &ok_loss_notes,
                    resource,
                )),
            ),
        ),
    ];

    for (expected, draft) in cases {
        let error = orch
            .database_mut()
            .apply_failover(
                FailoverApplyDraft {
                    project_id: PROJECT,
                    task_id: "fail-build",
                    expected_task_version: paused.version,
                    decision: decision_draft(Some("anthropic"), Some("claude")),
                    action: FailoverActionDraft::Handover(draft),
                },
                &clock,
                &redactor,
            )
            .expect_err("expected refusal");
        assert_eq!(storage_label::<()>(Err(error)), expected);
        assert_eq!(
            orch.database()
                .get_task(PROJECT, "fail-build")
                .expect("task"),
            paused
        );
        assert!(
            orch.context_snapshot(PROJECT, "fail-build", 1)
                .expect("snapshot")
                .is_none()
        );
        assert!(
            orch.list_context_rotations(PROJECT, "fail-build")
                .expect("rotations")
                .is_empty()
        );
        assert!(
            orch.list_handovers(PROJECT, "fail-build")
                .expect("handovers")
                .is_empty()
        );
        assert_eq!(
            orch.database()
                .list_attempts(PROJECT, "fail-build")
                .expect("attempts")
                .len(),
            1
        );
        assert!(
            orch.list_failover_decisions(PROJECT, "fail-build")
                .expect("decisions")
                .is_empty()
        );
        assert_eq!(events(&orch, "fail-build").len(), baseline_events);
    }

    // A failing redactor refuses fail-closed before any write; the build
    // path's identity redaction check runs first and yields context_redaction.
    let failing = FailingRedactor;
    let error = orch
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(FailoverHandoverDraft {
                    note: "failover handover with note",
                    ..handover_draft(
                        checkpoint_version,
                        0,
                        "anthropic",
                        "claude",
                        Some(provider_build(
                            &ok_authority,
                            &ok_semantic,
                            &ok_loss_notes,
                            resource,
                        )),
                    )
                }),
            },
            &clock,
            &failing,
        )
        .expect_err("redaction failure");
    assert_eq!(storage_label::<()>(Err(error)), "context_redaction");
    assert!(
        orch.list_handovers(PROJECT, "fail-build")
            .expect("handovers")
            .is_empty()
    );
    assert!(
        orch.context_snapshot(PROJECT, "fail-build", 1)
            .expect("snapshot")
            .is_none()
    );

    // Direct build success with a dispatched journal effect includes one
    // `uncertain_effect` entry sorted after the authority entry.
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "fail-build",
                idem_key: "idem-disp",
                effect_id: "effect-disp",
                payload: &json!({"step": "dispatched"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare dispatched");
    orch.database_mut()
        .try_mark_dispatched("idem-disp", &clock, &redactor)
        .expect("dispatch");
    let applied = orch
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(handover_draft(
                    checkpoint_version,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &ok_authority,
                        &ok_semantic,
                        &ok_loss_notes,
                        resource,
                    )),
                )),
            },
            &clock,
            &redactor,
        )
        .expect("direct build failover");
    let impkeeper_storage::FailoverAppliedAction::Handover(outcome) = applied.action else {
        panic!("expected handover action");
    };
    assert_eq!(outcome.handover.kind, HandoverKind::Failover);
    assert_eq!(outcome.handover.context_version, 1);
    let snapshot = orch
        .context_snapshot(PROJECT, "fail-build", 1)
        .expect("snapshot")
        .expect("snapshot row");
    let kinds: Vec<&str> = snapshot.entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec![
            "task_status",
            "checkpoint",
            "objective",
            "uncertain_effect",
            "semantic.plan"
        ]
    );
    assert_eq!(
        snapshot.entries[3].content,
        "idem=idem-disp;effect=effect-disp;state=dispatched"
    );
    assert_eq!(
        orch.database()
            .get_journal("idem-disp")
            .expect("journal")
            .state,
        JournalState::Dispatched
    );
}

#[test]
fn failover_build_late_trigger_rolls_back_everything() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("failover-build-rollback.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let redactor = Redactor::empty();
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    broker
        .store_grant(grant("g-live", None))
        .expect("store grant");
    let (mut orch, checkpoint_version) = paused_task(&path, &clock);
    let paused = orch
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task");

    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: "finish",
    }];
    let semantic_entries = [ContextEntryDraft {
        kind: "semantic.plan",
        content: "verify",
    }];
    let loss_notes = ["loss note"];
    let build = FailoverHandoverBuildFields {
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 900,
            tokens_after: 300,
        },
        authority_entries: &authority_entries,
        semantic_entries: &semantic_entries,
        loss_notes: &loss_notes,
    };
    let handover_fields = FailoverHandoverFields {
        source_provider: "openai",
        source_model: "gpt",
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version,
        context_version: 0,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "failover",
        build: Some(build),
    };
    let breaker_key =
        impkeeper_orchestrator::route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");
    let candidates = [candidate(ProviderKind::Anthropic, "acct-b", "claude")];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let authority = AuthorityStores {
        approvals: approvals.as_ref(),
        broker: &broker,
    };
    let refs = TaskAuthorityRefs {
        grant_ids: vec!["g-live".to_string()],
        ..TaskAuthorityRefs::default()
    };
    let raw = Connection::open(&path).expect("raw");
    raw.execute_batch(
        "CREATE TRIGGER fail_handover_insert BEFORE INSERT ON task_handovers
         BEGIN SELECT RAISE(ABORT, 'late failure'); END;",
    )
    .expect("trigger");
    let events_before = events(&orch, "fail-build").len();
    let mut random = DeterministicRandom::new(5);
    let error = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                breaker_key: &breaker_key,
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: Some(&handover_fields),
                decision_note: "provider failover",
                authority: Some(&authority),
                authority_refs: &refs,
            },
            &clock,
            &mut random,
            &redactor,
        )
        .expect_err("late failure");
    assert!(matches!(error, OrchestratorError::Storage(_)));
    raw.execute_batch("DROP TRIGGER fail_handover_insert;")
        .expect("drop trigger");

    assert_eq!(
        orch.database()
            .get_task(PROJECT, "fail-build")
            .expect("task"),
        paused
    );
    assert!(
        orch.context_snapshot(PROJECT, "fail-build", 1)
            .expect("snapshot")
            .is_none()
    );
    assert!(
        orch.list_context_rotations(PROJECT, "fail-build")
            .expect("rotations")
            .is_empty()
    );
    assert!(
        orch.list_handovers(PROJECT, "fail-build")
            .expect("handovers")
            .is_empty()
    );
    assert_eq!(
        orch.database()
            .list_attempts(PROJECT, "fail-build")
            .expect("attempts")
            .len(),
        1
    );
    assert!(
        orch.list_failover_decisions(PROJECT, "fail-build")
            .expect("decisions")
            .is_empty()
    );
    assert_eq!(events(&orch, "fail-build").len(), events_before);
    assert_eq!(
        orch.compression_request_state(PROJECT, "fail-build")
            .expect("state"),
        0
    );
}

#[test]
fn cross_package_handover_preserves_evidence_blocks_revoked_grant_and_keeps_effects_single() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("handover-continuity.sqlite");
    let clock = FixedClock::new(NOW);
    let clock_arc = Arc::new(FixedClock::new(NOW));
    let redactor = Redactor::empty();
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let (approvals, broker) = build_stores(dir.path(), &clock_arc);
    broker
        .store_grant(grant("g-live", None))
        .expect("store grant");
    let pending_scope = task_scope("handover-task");
    let pending_id = approvals
        .submit(pending_scope.clone(), None, false)
        .expect("pending approval");

    let mut orch = open_orch(&path, &clock);
    create_task(&mut orch, &clock, "handover-task");
    let claim = orch
        .claim_next(PROJECT, "worker", 60, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    orch.database_mut()
        .start_delegation(fence, "slot-1", true, &clock)
        .expect("start delegation");
    orch.database_mut()
        .settle_verified_delegation(
            fence,
            "slot-1",
            &[NonZeroU32::new(41).expect("receipt")],
            &clock,
        )
        .expect("settle verified");
    let linked_draft = CheckpointDraft::minimal(1, "handover goal", "continue");
    orch.checkpoint_with_evidence(
        LinkedCheckpointRequest {
            project_id: PROJECT,
            task_id: "handover-task",
            expected_task_version: claim.task.version,
            draft: &linked_draft,
            slots: &["slot-1"],
        },
        &clock,
        &redactor,
    )
    .expect("checkpoint with evidence");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "handover-task",
                idem_key: "idem-conf",
                effect_id: "effect-conf",
                payload: &json!({"step": "confirmed"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare confirmed");
    orch.database_mut()
        .try_mark_dispatched("idem-conf", &clock, &redactor)
        .expect("dispatch confirmed");
    orch.database_mut()
        .confirm_effect("idem-conf", &json!({"ok": true}), &clock, &redactor)
        .expect("confirm confirmed");
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "handover-task",
                idem_key: "idem-disp",
                effect_id: "effect-disp",
                payload: &json!({"step": "dispatched"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare dispatched");
    orch.database_mut()
        .try_mark_dispatched("idem-disp", &clock, &redactor)
        .expect("dispatch");

    let version_before = version(&orch, "handover-task");
    orch.pause(
        PROJECT,
        "handover-task",
        version_before,
        &CheckpointDraft::minimal(2, "handover goal", "continue via rotation"),
        &clock,
        &redactor,
    )
    .expect("pause");
    let checkpoint_version = orch
        .database()
        .latest_checkpoint_version(PROJECT, "handover-task")
        .expect("checkpoint")
        .expect("latest checkpoint")
        .version;

    // WP05/WP07 combined rotation + canonical snapshot + handover.
    let objective = format!("keep the goal {CANARY}");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: objective.as_str(),
    }];
    let semantic_entries = [ContextEntryDraft {
        kind: "semantic.notes",
        content: "rotate session only",
    }];
    let loss_note = format!("dropped cache {CANARY}");
    let loss_notes = [loss_note.as_str()];
    let note = format!("rotate session {CANARY}");
    let paused = orch
        .database()
        .get_task(PROJECT, "handover-task")
        .expect("task");
    let outcome = orch
        .context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: "handover-task",
                expected_task_version: paused.version,
                kind: "session_rotation",
                source_provider: "openai",
                source_model: "gpt",
                target_provider: "openai",
                target_model: "gpt",
                source_session: "session-old",
                target_session: "session-new",
                checkpoint_version,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: &note,
                rotation_reason: RotationReason::Manual,
                resource: RotationResource {
                    tokens_before: 800,
                    tokens_after: 400,
                },
                authority_entries: &authority_entries,
                semantic_entries: &semantic_entries,
                loss_notes: &loss_notes,
            },
            &clock,
            &canary_redactor,
        )
        .expect("context handover");
    assert_eq!(outcome.handover.kind, HandoverKind::SessionRotation);
    assert_eq!(outcome.handover.context_version, 1);
    assert_eq!(outcome.rotation.reason, RotationReason::Manual);
    assert_eq!(outcome.task.attempt, 2);
    assert_eq!(outcome.attempt.handover_seq, Some(1));
    assert!(!format!("{:?}", outcome.snapshot).contains(CANARY));
    let kinds: Vec<&str> = outcome
        .snapshot
        .entries
        .iter()
        .map(|e| e.kind.as_str())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "task_status",
            "checkpoint",
            "objective",
            "uncertain_effect",
            "semantic.notes"
        ]
    );

    // Evidence, pending approval and journal states survive the handover.
    let linked = orch
        .read_checkpoint_with_evidence(PROJECT, "handover-task", 1)
        .expect("linked")
        .expect("linked checkpoint");
    assert_eq!(linked.links.len(), 1);
    assert_eq!(linked.links[0].slot, "slot-1");
    assert_eq!(
        orch.list_delegation_receipts(PROJECT, "handover-task", "slot-1")
            .expect("receipts")
            .len(),
        1
    );
    assert_eq!(
        approvals.get(&pending_id).expect("approval").status,
        ApprovalStatus::Pending
    );
    assert_eq!(
        orch.database()
            .get_journal("idem-conf")
            .expect("journal")
            .state,
        JournalState::Confirmed
    );
    assert_eq!(
        orch.database()
            .get_journal("idem-disp")
            .expect("journal")
            .state,
        JournalState::Dispatched
    );

    // Reopen: the replacement attempt blocks on the pending approval before
    // any reconciliation; after approval and resume a dispatched effect
    // reconciles by read-back with zero new dispatch.
    drop(orch);
    let mut orch = open_orch(&path, &clock);
    let mut checks = HashMap::new();
    checks.insert("handover-task".to_string(), TaskRevalidation::all_clear());
    let mut refs = HashMap::new();
    refs.insert(
        "handover-task".to_string(),
        TaskAuthorityRefs {
            approval_ids: vec![pending_id.clone()],
            grant_ids: vec!["g-live".to_string()],
            credential_id: None,
        },
    );
    let authority = RecoveryAuthority {
        stores: AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        },
        refs: &refs,
    };
    let mut receiver = AppliedReceiver::new();
    let blocked = orch
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            Some(&authority),
            &clock,
            &redactor,
        )
        .expect("recover pending");
    assert!(blocked.resumed.is_empty());
    assert!(
        blocked
            .blocked
            .iter()
            .any(|entry| entry.task_id == "handover-task" && entry.reason == "approval_pending")
    );
    assert_eq!((receiver.dispatch.get(), receiver.read_back.get()), (0, 0));
    assert_eq!(
        orch.database()
            .get_journal("idem-disp")
            .expect("journal")
            .state,
        JournalState::Dispatched
    );
    assert_eq!(
        approvals.get(&pending_id).expect("approval").status,
        ApprovalStatus::Pending
    );

    approvals
        .approve(&pending_id, &pending_scope, "owner", None)
        .expect("approve");
    let blocked_version = version(&orch, "handover-task");
    orch.resume(PROJECT, "handover-task", blocked_version, &clock, &redactor)
        .expect("resume after approval");
    let recovered = orch
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            Some(&authority),
            &clock,
            &redactor,
        )
        .expect("recover clear");
    assert!(recovered.blocked.is_empty());
    assert_eq!(recovered.resumed.len(), 1);
    assert_eq!(recovered.resumed[0].task_id, "handover-task");
    assert_eq!((receiver.dispatch.get(), receiver.read_back.get()), (0, 1));
    assert_eq!(
        orch.database()
            .get_journal("idem-disp")
            .expect("journal")
            .state,
        JournalState::Reconciled
    );

    // Retry and restart after a failed replacement attempt never repeat the
    // confirmed operation: the same idempotency key returns the existing row.
    let claimed = orch
        .claim_next(PROJECT, "worker-2", 60, &clock, &redactor)
        .expect("claim")
        .expect("claimed replacement attempt");
    assert_eq!(claimed.task.task_id, "handover-task");
    assert_eq!(claimed.attempt.attempt_number, 2);
    assert_eq!(
        claimed.attempt.mode,
        impkeeper_storage::AttemptMode::Handover
    );
    let failed = orch
        .finish(
            &FinishRequest {
                project_id: PROJECT,
                task_id: "handover-task",
                expected_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                outcome: FinishOutcome::Failed {
                    reason: "fixture_failure",
                },
            },
            &clock,
            &redactor,
        )
        .expect("fail task");
    let retried = orch
        .retry(
            PROJECT,
            "handover-task",
            failed.version,
            None,
            &clock,
            &redactor,
        )
        .expect("retry");
    assert_eq!(retried.attempt, 3);
    let retry_attempt = orch
        .database()
        .list_attempts(PROJECT, "handover-task")
        .expect("attempts")
        .into_iter()
        .find(|attempt| attempt.attempt_number == 3)
        .expect("retry attempt");
    assert_eq!(retry_attempt.mode, impkeeper_storage::AttemptMode::Retry);
    let existing = orch
        .database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "handover-task",
                idem_key: "idem-conf",
                effect_id: "effect-conf",
                payload: &json!({"step": "confirmed"}),
            },
            &clock,
            &redactor,
        )
        .expect("idempotent prepare");
    assert_eq!(existing.state, JournalState::Confirmed);
    let none = orch
        .database_mut()
        .try_mark_dispatched("idem-conf", &clock, &redactor)
        .expect("dispatch check");
    assert!(none.is_none());

    let claimed_retry = orch
        .claim_next(PROJECT, "worker-3", 60, &clock, &redactor)
        .expect("claim")
        .expect("claimed retry attempt");
    assert_eq!(claimed_retry.attempt.attempt_number, 3);
    let retry_failed = orch
        .finish(
            &FinishRequest {
                project_id: PROJECT,
                task_id: "handover-task",
                expected_version: claimed_retry.task.version,
                proof: LeaseProof {
                    owner: &claimed_retry.lease.owner,
                    lease_epoch: claimed_retry.lease.lease_epoch,
                },
                outcome: FinishOutcome::Failed {
                    reason: "fixture_failure",
                },
            },
            &clock,
            &redactor,
        )
        .expect("fail retry attempt");
    let restarted = orch
        .restart(
            PROJECT,
            "handover-task",
            retry_failed.version,
            &json!({"model": "claude"}),
            &clock,
            &redactor,
        )
        .expect("restart");
    assert_eq!(restarted.attempt, 4);
    let restart_attempt = orch
        .database()
        .list_attempts(PROJECT, "handover-task")
        .expect("attempts")
        .into_iter()
        .find(|attempt| attempt.attempt_number == 4)
        .expect("restart attempt");
    assert_eq!(
        restart_attempt.mode,
        impkeeper_storage::AttemptMode::Restart
    );
    assert_eq!(
        orch.database()
            .get_journal("idem-conf")
            .expect("journal")
            .state,
        JournalState::Confirmed
    );
    assert_eq!(receiver.dispatch.get(), 0);

    // A grant revoked between sessions is never restored by the handover or
    // the new attempts; recovery blocks with the fixed authority label.
    broker.revoke_grant("g-live").expect("revoke");
    drop(orch);
    let mut orch = open_orch(&path, &clock);
    let mut report_checks = HashMap::new();
    report_checks.insert("handover-task".to_string(), TaskRevalidation::all_clear());
    let mut refs = HashMap::new();
    refs.insert(
        "handover-task".to_string(),
        TaskAuthorityRefs {
            approval_ids: Vec::new(),
            grant_ids: vec!["g-live".to_string()],
            credential_id: None,
        },
    );
    let authority = RecoveryAuthority {
        stores: AuthorityStores {
            approvals: approvals.as_ref(),
            broker: &broker,
        },
        refs: &refs,
    };
    let mut receiver = AppliedReceiver::new();
    let recovered = orch
        .recover(
            PROJECT,
            &mut receiver,
            &report_checks,
            Some(&authority),
            &clock,
            &redactor,
        )
        .expect("recover revoked");
    assert!(
        recovered
            .blocked
            .iter()
            .any(|entry| entry.task_id == "handover-task" && entry.reason == "grant_revoked")
    );
    assert!(recovered.resumed.is_empty());
    assert_eq!(receiver.dispatch.get(), 0);
    let grants = broker.list_grants().expect("list grants");
    assert!(
        grants
            .iter()
            .find(|g| g.id == "g-live")
            .expect("grant")
            .revoked
    );
    assert!(!db_contains(&path, CANARY));
}

#[test]
fn failover_build_schema_identity_and_redaction_precedence_fail_closed() {
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let resource = RotationResource {
        tokens_before: 10,
        tokens_after: 5,
    };
    let objective = [ContextEntryDraft {
        kind: "objective",
        content: "finish",
    }];
    let empty_sem: [ContextEntryDraft<'_>; 0] = [];
    let empty_notes: [&str; 0] = [];

    // Schema gates follow the recorded order on a partial schema.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("schema-order.sqlite");
    let (mut orch, cp) = paused_task(&path, &clock);
    let paused = orch
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task");
    let raw = Connection::open(&path).expect("raw");
    raw.execute_batch("DROP TABLE context_rotations;")
        .expect("drop context table");
    let context_label = storage_label::<()>(Err(orch
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(handover_draft(
                    cp,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &objective,
                        &empty_sem,
                        &empty_notes,
                        resource,
                    )),
                )),
            },
            &clock,
            &redactor,
        )
        .expect_err("context schema")));
    assert_eq!(context_label, "context_schema");
    raw.execute_batch("DROP TABLE task_handovers;")
        .expect("drop handover table");
    let handover_label = storage_label::<()>(Err(orch
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(handover_draft(
                    cp,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &objective,
                        &empty_sem,
                        &empty_notes,
                        resource,
                    )),
                )),
            },
            &clock,
            &redactor,
        )
        .expect_err("handover schema")));
    assert_eq!(handover_label, "session_handover_schema");
    raw.execute_batch("DROP TABLE failover_decisions;")
        .expect("drop quota table");
    let quota_label = storage_label::<()>(Err(orch
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(handover_draft(
                    cp,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &objective,
                        &empty_sem,
                        &empty_notes,
                        resource,
                    )),
                )),
            },
            &clock,
            &redactor,
        )
        .expect_err("quota schema")));
    assert_eq!(quota_label, "quota_failover_schema");

    // A canary-shaped task identity fails closed in build mode before writes.
    let dir_id = tempfile::tempdir().expect("tempdir");
    let path_id = dir_id.path().join("identity.sqlite");
    let mut orch_id = open_orch(&path_id, &clock);
    let canary_task = format!("task-{CANARY}");
    orch_id
        .database_mut()
        .create_task(PROJECT, &canary_task, &clock, &redactor)
        .expect("create canary task");
    let claim = orch_id
        .claim_next(PROJECT, "worker", 600, &clock, &redactor)
        .expect("claim")
        .expect("claimed");
    orch_id
        .pause(
            PROJECT,
            &canary_task,
            claim.task.version,
            &CheckpointDraft::minimal(1, "goal", "next"),
            &clock,
            &redactor,
        )
        .expect("pause");
    let canary_cp = orch_id
        .database()
        .latest_checkpoint_version(PROJECT, &canary_task)
        .expect("checkpoint")
        .expect("checkpoint")
        .version;
    let canary_version = orch_id
        .database()
        .get_task(PROJECT, &canary_task)
        .expect("task")
        .version;
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    let identity_label = storage_label::<()>(Err(orch_id
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: &canary_task,
                expected_task_version: canary_version,
                decision: decision_for(PROJECT, &canary_task, Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(handover_draft(
                    canary_cp,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &objective,
                        &empty_sem,
                        &empty_notes,
                        resource,
                    )),
                )),
            },
            &clock,
            &canary_redactor,
        )
        .expect_err("identity redaction")));
    assert_eq!(identity_label, "context_redaction");
    assert!(
        orch_id
            .list_handovers(PROJECT, &canary_task)
            .expect("handovers")
            .is_empty()
    );
    assert!(
        orch_id
            .list_failover_decisions(PROJECT, &canary_task)
            .expect("decisions")
            .is_empty()
    );

    // Multiple defects follow the recorded precedence: rotation reason before
    // resource bounds, authority entries before the protected floor.
    let dir_prec = tempfile::tempdir().expect("tempdir");
    let path_prec = dir_prec.path().join("precedence.sqlite");
    let (mut orch_prec, cp_prec) = paused_task(&path_prec, &clock);
    let paused_prec = orch_prec
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task");
    let both_label = storage_label::<()>(Err(orch_prec
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused_prec.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(handover_draft(
                    cp_prec,
                    0,
                    "anthropic",
                    "claude",
                    Some(FailoverContextBuildDraft {
                        rotation_reason: RotationReason::Manual,
                        resource: RotationResource {
                            tokens_before: u64::MAX,
                            tokens_after: 0,
                        },
                        authority_entries: &objective,
                        semantic_entries: &empty_sem,
                        loss_notes: &empty_notes,
                    }),
                )),
            },
            &clock,
            &redactor,
        )
        .expect_err("precedence")));
    assert_eq!(both_label, "context_handover_rotation");
    let bad_kind = [ContextEntryDraft {
        kind: "task_status",
        content: "forged",
    }];
    let authority_floor_label = storage_label::<()>(Err(orch_prec
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused_prec.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(FailoverHandoverDraft {
                    target_context_tokens: Some(1),
                    ..handover_draft(
                        cp_prec,
                        0,
                        "anthropic",
                        "claude",
                        Some(provider_build(
                            &bad_kind,
                            &empty_sem,
                            &empty_notes,
                            resource,
                        )),
                    )
                }),
            },
            &clock,
            &redactor,
        )
        .expect_err("precedence")));
    assert_eq!(authority_floor_label, "context_handover_authority");

    // A selective redactor failing at entry redaction and a redactor expanding
    // a loss note past its bound both refuse after decision validation with no
    // decision, snapshot, rotation, attempt, version or event written.
    let dir_red = tempfile::tempdir().expect("tempdir");
    let path_red = dir_red.path().join("selective-redaction.sqlite");
    let (mut orch_red, cp_red) = paused_task(&path_red, &clock);
    let paused_red = orch_red
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task");
    let events_before = events(&orch_red, "fail-build").len();
    let canary_entry = format!("entry {CANARY}");
    let canary_entries = [ContextEntryDraft {
        kind: "objective",
        content: canary_entry.as_str(),
    }];
    let selective = SelectiveFailingRedactor;
    let selective_label = storage_label::<()>(Err(orch_red
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused_red.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(handover_draft(
                    cp_red,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &canary_entries,
                        &empty_sem,
                        &empty_notes,
                        resource,
                    )),
                )),
            },
            &clock,
            &selective,
        )
        .expect_err("selective redactor")));
    assert_eq!(selective_label, "handover_redaction");
    let expanding = ExpandingRedactor;
    let expanding_label = storage_label::<()>(Err(orch_red
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused_red.version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(handover_draft(
                    cp_red,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &objective,
                        &empty_sem,
                        &["EXPAND"],
                        resource,
                    )),
                )),
            },
            &clock,
            &expanding,
        )
        .expect_err("expanding redactor")));
    assert_eq!(expanding_label, "handover_redaction");
    assert_eq!(
        orch_red
            .database()
            .get_task(PROJECT, "fail-build")
            .expect("task"),
        paused_red
    );
    assert!(
        orch_red
            .list_failover_decisions(PROJECT, "fail-build")
            .expect("decisions")
            .is_empty()
    );
    assert!(
        orch_red
            .context_snapshot(PROJECT, "fail-build", 1)
            .expect("snapshot")
            .is_none()
    );
    assert!(
        orch_red
            .list_context_rotations(PROJECT, "fail-build")
            .expect("rotations")
            .is_empty()
    );
    assert!(
        orch_red
            .list_handovers(PROJECT, "fail-build")
            .expect("handovers")
            .is_empty()
    );
    assert_eq!(
        orch_red
            .database()
            .list_attempts(PROJECT, "fail-build")
            .expect("attempts")
            .len(),
        1
    );
    assert_eq!(events(&orch_red, "fail-build").len(), events_before);
}

#[test]
fn failover_build_floor_entry_loop_stop_status_and_cross_project_boundaries() {
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let resource = RotationResource {
        tokens_before: 100,
        tokens_after: 50,
    };
    let objective = [ContextEntryDraft {
        kind: "objective",
        content: "finish",
    }];
    let empty_sem: [ContextEntryDraft<'_>; 0] = [];
    let empty_notes: [&str; 0] = [];
    let build_call = |orch: &mut Orchestrator,
                      version: u32,
                      cp: u32,
                      targets: Option<u64>,
                      build: FailoverContextBuildDraft<'_>| {
        orch.database_mut().apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: version,
                decision: decision_draft(Some("anthropic"), Some("claude")),
                action: FailoverActionDraft::Handover(FailoverHandoverDraft {
                    target_context_tokens: targets,
                    ..handover_draft(cp, 0, "anthropic", "claude", Some(build))
                }),
            },
            &clock,
            &redactor,
        )
    };

    // Deterministic floor from a successful build with identical setup.
    let dir_ref = tempfile::tempdir().expect("tempdir");
    let path_ref = dir_ref.path().join("floor-reference.sqlite");
    let (mut orch_ref, cp_ref) = paused_task(&path_ref, &clock);
    let version_ref = orch_ref
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task")
        .version;
    build_call(
        &mut orch_ref,
        version_ref,
        cp_ref,
        Some(100_000),
        provider_build(&objective, &empty_sem, &empty_notes, resource),
    )
    .expect("reference build");
    let reference = orch_ref
        .context_snapshot(PROJECT, "fail-build", 1)
        .expect("snapshot")
        .expect("snapshot");
    let floor = impkeeper_orchestrator::protected_context_floor(&reference.entries);

    let dir_floor = tempfile::tempdir().expect("tempdir");
    let path_floor = dir_floor.path().join("floor.sqlite");
    let (mut orch_floor, cp_floor) = paused_task(&path_floor, &clock);
    let version_floor = orch_floor
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task")
        .version;
    let floor_label = storage_label::<()>(Err(build_call(
        &mut orch_floor,
        version_floor,
        cp_floor,
        Some(floor - 1),
        provider_build(&objective, &empty_sem, &empty_notes, resource),
    )
    .expect_err("floor-1 refused")));
    assert_eq!(floor_label, "handover_context_too_small");
    build_call(
        &mut orch_floor,
        version_floor,
        cp_floor,
        Some(floor),
        provider_build(&objective, &empty_sem, &empty_notes, resource),
    )
    .expect("floor boundary accepted");

    // 16 canonical entries are accepted; a 17th entry refuses.
    let semantic_owned: Vec<(String, String)> = (0..15)
        .map(|index| (format!("semantic.s{index}"), format!("value {index}")))
        .collect();
    let semantic_all: Vec<ContextEntryDraft<'_>> = semantic_owned
        .iter()
        .map(|(kind, content)| ContextEntryDraft {
            kind: kind.as_str(),
            content: content.as_str(),
        })
        .collect();
    let dir_max = tempfile::tempdir().expect("tempdir");
    let path_max = dir_max.path().join("max-entries.sqlite");
    let (mut orch_max, cp_max) = paused_task(&path_max, &clock);
    let version_max = orch_max
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task")
        .version;
    let over_label = storage_label::<()>(Err(build_call(
        &mut orch_max,
        version_max,
        cp_max,
        Some(100_000),
        provider_build(&[], &semantic_all, &empty_notes, resource),
    )
    .expect_err("17 entries refused")));
    assert_eq!(over_label, "handover_context");
    build_call(
        &mut orch_max,
        version_max,
        cp_max,
        Some(100_000),
        provider_build(&[], &semantic_all[..14], &empty_notes, resource),
    )
    .expect("16 entries accepted");
    let max_snapshot = orch_max
        .context_snapshot(PROJECT, "fail-build", 1)
        .expect("snapshot")
        .expect("snapshot");
    assert_eq!(max_snapshot.entries.len(), 16);

    // A loop stop entry sorts after uncertain effects and before semantic entries.
    let dir_loop = tempfile::tempdir().expect("tempdir");
    let path_loop = dir_loop.path().join("loop-stop.sqlite");
    let (mut orch_loop, cp_loop) = paused_task(&path_loop, &clock);
    orch_loop
        .database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: "fail-build",
                idem_key: "idem-disp",
                effect_id: "effect-disp",
                payload: &json!({"step": "dispatched"}),
            },
            &clock,
            &redactor,
        )
        .expect("prepare dispatched");
    orch_loop
        .database_mut()
        .try_mark_dispatched("idem-disp", &clock, &redactor)
        .expect("dispatch");
    let raw_loop = Connection::open(&path_loop).expect("raw");
    raw_loop
        .execute(
            "INSERT INTO loop_stops (project_id, task_id, attempt, ordinal, trigger, created_at)
             VALUES (?1, 'fail-build', 1, 1, 'repeated_failure', ?2)",
            rusqlite::params![PROJECT, NOW],
        )
        .expect("insert loop stop");
    let version_loop = orch_loop
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task")
        .version;
    let semantic_note = [ContextEntryDraft {
        kind: "semantic.note",
        content: "after loop stop",
    }];
    build_call(
        &mut orch_loop,
        version_loop,
        cp_loop,
        Some(100_000),
        provider_build(&objective, &semantic_note, &empty_notes, resource),
    )
    .expect("loop stop build");
    let loop_snapshot = orch_loop
        .context_snapshot(PROJECT, "fail-build", 1)
        .expect("snapshot")
        .expect("snapshot");
    let kinds: Vec<&str> = loop_snapshot
        .entries
        .iter()
        .map(|entry| entry.kind.as_str())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "task_status",
            "checkpoint",
            "objective",
            "uncertain_effect",
            "loop_stop",
            "semantic.note"
        ]
    );
    assert_eq!(
        loop_snapshot.entries[4].content,
        "ordinal=1;attempt=1;trigger=repeated_failure"
    );

    // Status eligibility and cross-project identity refusals.
    let dir_status = tempfile::tempdir().expect("tempdir");
    let path_status = dir_status.path().join("status.sqlite");
    let mut orch_status = open_orch(&path_status, &clock);
    create_task(&mut orch_status, &clock, "fail-build");
    let queued = orch_status
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task");
    let state_label = storage_label::<()>(Err(build_call(
        &mut orch_status,
        queued.version,
        1,
        Some(100_000),
        provider_build(&objective, &empty_sem, &empty_notes, resource),
    )
    .expect_err("queued task refused")));
    assert_eq!(state_label, "handover_task_state");
    let dir_cross = tempfile::tempdir().expect("tempdir");
    let path_cross = dir_cross.path().join("cross.sqlite");
    let (mut orch_cross, cp_cross) = paused_task(&path_cross, &clock);
    let paused_cross = orch_cross
        .database()
        .get_task(PROJECT, "fail-build")
        .expect("task");
    let identity_label = storage_label::<()>(Err(orch_cross
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: PROJECT,
                task_id: "fail-build",
                expected_task_version: paused_cross.version,
                decision: decision_for(
                    "other-project",
                    "fail-build",
                    Some("anthropic"),
                    Some("claude"),
                ),
                action: FailoverActionDraft::Handover(handover_draft(
                    cp_cross,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &objective,
                        &empty_sem,
                        &empty_notes,
                        resource,
                    )),
                )),
            },
            &clock,
            &redactor,
        )
        .expect_err("identity mismatch")));
    assert_eq!(identity_label, "failover_identity");
    let missing = orch_cross
        .database_mut()
        .apply_failover(
            FailoverApplyDraft {
                project_id: "other-project",
                task_id: "fail-build",
                expected_task_version: paused_cross.version,
                decision: decision_for(
                    "other-project",
                    "fail-build",
                    Some("anthropic"),
                    Some("claude"),
                ),
                action: FailoverActionDraft::Handover(handover_draft(
                    cp_cross,
                    0,
                    "anthropic",
                    "claude",
                    Some(provider_build(
                        &objective,
                        &empty_sem,
                        &empty_notes,
                        resource,
                    )),
                )),
            },
            &clock,
            &redactor,
        )
        .expect_err("cross-project task missing");
    assert!(matches!(missing, StorageError::ProjectMismatch { .. }));
}
