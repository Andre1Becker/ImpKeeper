use std::num::NonZeroU32;
mod support;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};

use impkeeper_context::pressure::{RotationReason, RotationResource};
use impkeeper_context::{CacheMeasurementInput, ProviderCacheReport};
use impkeeper_core::TELEMETRY_CONTRACT_VERSION;
use impkeeper_core::clock::Clock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::{
    FailureClass, MAX_TELEMETRY_COST_MICROS, ProjectPolicy, RouteMode, TelemetryLabel,
    TelemetryPricingRates, TelemetryTokens, ThresholdStage,
};
use impkeeper_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use impkeeper_core::task::{ResumePolicy, WaitReason};
use impkeeper_core::telemetry::{
    AnalyticsCategory, AnalyticsFilter, AnalyticsFilterDimension, AnalyticsMetricId,
    AnalyticsReadModel, AnalyticsRequest, AnalyticsWindow, MAX_TELEMETRY_DELEGATION_SLOT_CHARS,
    MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS, MAX_TELEMETRY_PRUNE_ROWS,
    MAX_TELEMETRY_RETENTION_AGE_SECONDS, MAX_TELEMETRY_SOURCE_REF_CHARS, MAX_TELEMETRY_TRACE_LIMIT,
    TELEMETRY_WAITING_REASONS, TelemetryRetentionPolicy, TracePhase, TraceSource, UsageReport,
    validate_telemetry_retention_policy,
};
use impkeeper_storage::{
    CacheObservationDraft, CompressionSignalDraft, ContextEntryDraft, ContextSnapshotDraft,
    CostEvidenceDraft, Database, DelegationFence, DelegationState, FailoverDecisionDraft,
    FinishOutcome, HandoverDraft, LeaseProof, MAX_ACTIVE_COMPRESSION_SIGNALS,
    MAX_COMPRESSION_SIGNALS_PER_TASK, NewEffect, PricingSnapshotDraft, ReplayOutcome,
    RotationDraft, StepKind, StepOutcomeInput, StorageError, WaitRequest,
};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const OTHER: &str = "project-b";
const TASK: &str = "trace-task";
const T: i64 = 1_767_225_600;
const CANARY: &str = "fixture-trace-usage-canary-wp10";

struct StepClock(AtomicI64);

impl StepClock {
    fn new(now: i64) -> Self {
        Self(AtomicI64::new(now))
    }

    fn at(&self, now: i64) {
        self.0.store(now, Ordering::SeqCst);
    }
}

impl Clock for StepClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct FailingRedactor;

impl PayloadRedactor for FailingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Err(RedactionError::Failed)
    }
}

fn open_db(path: &Path, clock: &StepClock) -> Database {
    let mut random = DeterministicRandom::new(42);
    let mut db = Database::open_migrated(path, clock, &mut random).expect("open migrated database");
    support::activate_setup(&mut db);
    db
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected storage refusal"),
        Err(StorageError::Quota(reason)) => reason,
        Err(StorageError::TaskNotFound { .. }) => "task_not_found",
        Err(StorageError::ProjectMismatch { .. }) => "project_mismatch",
        Err(_) => "other",
    }
}

fn eur_pricing() -> PricingSnapshotDraft<'static> {
    PricingSnapshotDraft {
        version: "pricing-2026-12",
        currency: "EUR",
        rates: TelemetryPricingRates {
            input_micros_per_million: 2_000_000,
            output_micros_per_million: 8_000_000,
            cache_read_micros_per_million: 500_000,
            cache_write_micros_per_million: 1_000_000,
        },
    }
}

fn usd_pricing() -> PricingSnapshotDraft<'static> {
    PricingSnapshotDraft {
        version: "pricing-usd",
        currency: "USD",
        rates: TelemetryPricingRates {
            input_micros_per_million: 1,
            output_micros_per_million: 1,
            cache_read_micros_per_million: 1,
            cache_write_micros_per_million: 1,
        },
    }
}

fn canary_absent_from_db(db_path: &Path, canary: &str) -> bool {
    for path in [
        db_path.to_path_buf(),
        PathBuf::from(format!("{}-wal", db_path.display())),
    ] {
        if let Ok(bytes) = std::fs::read(&path)
            && bytes
                .windows(canary.len())
                .any(|window| window == canary.as_bytes())
        {
            return false;
        }
    }
    true
}

/// Builds one synthetic fixture task across queue, execution, waiting
/// (approval), paused and handover phases with two subagent slots, step
/// outcomes, checkpoints, cache observations and labelled cost evidence.
fn build_fixture(dir: &tempfile::TempDir) -> (PathBuf, Database, StepClock) {
    let db_path = dir.path().join("trace-usage.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();

    // t0: queued task and initial attempt.
    clock.at(T);
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");

    // t1: claim, execution phase, attempt 1.
    clock.at(T + 10);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed task");

    // t2: tool call, failed step and compression outcome.
    clock.at(T + 20);
    for (kind, fingerprint, step) in [
        (StepKind::ToolCall, "fp-tool-1", 1),
        (StepKind::Failure, "fp-fail-1", 2),
        (StepKind::Compression, "fp-comp-1", 3),
    ] {
        let fence = DelegationFence::from_claim(&claim).expect("fence");
        let result = db
            .record_step_outcome(
                StepOutcomeInput {
                    fence,
                    kind,
                    fingerprint,
                    step,
                },
                &clock,
                &empty,
            )
            .expect("step outcome");
        assert!(result.stop.is_none());
    }

    // t3: two overlapping subagent slots (one nested under the other).
    clock.at(T + 30);
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.start_delegation(fence, "slot-a", true, &clock)
        .expect("start slot-a");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.start_nested_delegation(fence, "slot-a", "slot-a-child", false, &clock)
        .expect("start nested slot");

    // t4: child settles as optional failure; t5: required parent verifies.
    clock.at(T + 40);
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.settle_delegation(
        fence,
        "slot-a-child",
        DelegationState::OptionalFailed,
        &clock,
    )
    .expect("settle child");
    clock.at(T + 50);
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.settle_verified_delegation(
        fence,
        "slot-a",
        &[NonZeroU32::new(7).expect("evidence id")],
        &clock,
    )
    .expect("settle parent");

    // t6: checkpoint (also required before waiting and handover).
    clock.at(T + 60);
    db.save_checkpoint(
        PROJECT,
        TASK,
        2,
        &json!({"goal": "fixture task", "next_step": "finish"}),
        &clock,
        &empty,
    )
    .expect("checkpoint");

    // t7: waiting for approval; t8: requeued after 20 seconds.
    clock.at(T + 70);
    db.mark_waiting(
        &WaitRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: db.get_task(PROJECT, TASK).expect("task").version,
            reason: WaitReason::Approval,
            resume_policy: ResumePolicy::Auto,
            next_eligible_at: None,
        },
        &clock,
        &empty,
    )
    .expect("waiting");
    clock.at(T + 90);
    db.requeue_waiting(
        PROJECT,
        TASK,
        db.get_task(PROJECT, TASK).expect("task").version,
        &clock,
        &empty,
    )
    .expect("requeue waiting");

    // t9: claim again; t10: paused (owner pause).
    clock.at(T + 100);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed task");
    clock.at(T + 110);
    db.pause_task(
        PROJECT,
        TASK,
        db.get_task(PROJECT, TASK).expect("task").version,
        &clock,
        &empty,
    )
    .expect("pause");

    // t11..t13: labelled cost evidence.
    clock.at(T + 120);
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(1_000_000),
                output_tokens: Some(50_000),
                reasoning_tokens: Some(20_000),
                cache_read_tokens: Some(200_000),
                cache_write_tokens: Some(100_000),
                uncached_tokens: None,
            },
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(7_500_000),
            pricing: Some(eur_pricing()),
            note: Some("fixture provider report"),
        },
        &clock,
        &empty,
    )
    .expect("provider reported evidence");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(1_000_000),
                output_tokens: Some(1_000_000),
                reasoning_tokens: Some(500_000),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                uncached_tokens: None,
            },
            cost_label: TelemetryLabel::Calculated,
            cost_micros: None,
            pricing: Some(eur_pricing()),
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("calculated cost evidence");
    clock.at(T + 130);
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::Estimated,
            tokens: TelemetryTokens {
                input_tokens: Some(10),
                output_tokens: Some(5),
                reasoning_tokens: None,
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                uncached_tokens: None,
            },
            cost_label: TelemetryLabel::Estimated,
            cost_micros: Some(42),
            pricing: Some(eur_pricing()),
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("estimated evidence");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::Unknown,
            tokens: TelemetryTokens::default(),
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("unknown evidence");
    clock.at(T + 140);
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::Measured,
            tokens: TelemetryTokens {
                input_tokens: Some(100),
                output_tokens: Some(20),
                reasoning_tokens: None,
                cache_read_tokens: Some(10),
                cache_write_tokens: Some(0),
                uncached_tokens: None,
            },
            cost_label: TelemetryLabel::Measured,
            cost_micros: Some(5),
            pricing: Some(usd_pricing()),
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("measured evidence");

    // t14: provider-reported and estimated cache observations.
    clock.at(T + 150);
    let prefix = "a".repeat(64);
    db.record_cache_observation(
        CacheObservationDraft {
            project_id: PROJECT,
            task_id: TASK,
            actor: "owner",
            prefix_sha256: &prefix,
            measurement: CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: 60,
                    cache_write_tokens: 20,
                    uncached_input_tokens: 20,
                }),
                estimated_input_tokens: None,
            },
        },
        &clock,
        &empty,
    )
    .expect("reported cache observation");
    db.record_cache_observation(
        CacheObservationDraft {
            project_id: PROJECT,
            task_id: TASK,
            actor: "owner",
            prefix_sha256: &prefix,
            measurement: CacheMeasurementInput {
                reported: None,
                estimated_input_tokens: Some(400),
            },
        },
        &clock,
        &empty,
    )
    .expect("estimated cache observation");

    // t15: failover decision with the effective effort.
    clock.at(T + 160);
    db.record_failover_decision(
        FailoverDecisionDraft {
            project_id: PROJECT,
            task_id: TASK,
            failure_class: FailureClass::Quota,
            route_mode: RouteMode::Balanced,
            policy: ProjectPolicy::Standard,
            selected_provider: Some("anthropic"),
            selected_model: Some("claude-fixture"),
            selected_effort: Some("medium"),
            threshold_stage: ThresholdStage::Exhausted,
            paid_fallback_authorized: false,
            paid_fallback_billed: false,
            exclusions: &[],
            note: "fixture failover",
        },
        &clock,
        &empty,
    )
    .expect("failover decision");

    // t16: context snapshot; t17: handover to a new session and attempt.
    clock.at(T + 170);
    let entries = [ContextEntryDraft {
        kind: "instructions",
        content: "fixture context entry",
    }];
    db.record_context_snapshot(
        ContextSnapshotDraft {
            project_id: PROJECT,
            task_id: TASK,
            entries: &entries,
            loss_notes: &[],
        },
        &clock,
        &empty,
    )
    .expect("context snapshot");
    clock.at(T + 180);
    let handover = db
        .handover_task(
            HandoverDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: db.get_task(PROJECT, TASK).expect("task").version,
                kind: "provider_change",
                source_provider: "openai",
                source_model: "source-model",
                target_provider: "anthropic",
                target_model: "target-model",
                source_session: "host-session-a",
                target_session: "host-session-b",
                checkpoint_version: 1,
                context_version: 1,
                target_context_tokens: Some(8192),
                actor: "owner",
                note: "fixture handover",
            },
            &clock,
            &empty,
        )
        .expect("handover");
    assert_eq!(handover.attempt.attempt_number, 2);

    // t18: claim attempt 2; t19: complete the task.
    clock.at(T + 190);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed task");
    assert_eq!(claim.task.attempt, 2);
    clock.at(T + 200);
    let proof = LeaseProof {
        owner: "worker-1",
        lease_epoch: claim.lease.lease_epoch,
    };
    db.finish_task(
        PROJECT,
        TASK,
        claim.task.version,
        proof,
        FinishOutcome::Completed,
        &clock,
        &empty,
    )
    .expect("finish");

    (db_path, db, clock)
}

#[test]
fn fixture_trace_links_phases_and_subagents_with_stable_correlations() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_db_path, db, _clock) = build_fixture(&dir);

    let trace = db.task_trace(PROJECT, TASK, 256).expect("trace");
    assert_eq!(trace.contract_version, 9);
    assert_eq!(trace.project_id, PROJECT);
    assert_eq!(trace.task_id, TASK);
    assert_eq!(trace.limit, 256);
    assert!(!trace.truncated);
    assert_eq!(trace.entries.len(), 30);
    assert_eq!(
        trace
            .entries
            .iter()
            .filter(|entry| entry.source == TraceSource::Event)
            .count(),
        17
    );
    assert_eq!(
        trace
            .entries
            .iter()
            .filter(|entry| entry.source == TraceSource::Attempt)
            .count(),
        4
    );
    assert_eq!(
        trace
            .entries
            .iter()
            .filter(|entry| entry.source == TraceSource::Delegation)
            .count(),
        4
    );
    assert_eq!(
        trace
            .entries
            .iter()
            .filter(|entry| entry.source == TraceSource::CacheObservation)
            .count(),
        2
    );
    assert_eq!(
        trace
            .entries
            .iter()
            .filter(|entry| entry.source == TraceSource::StepOutcome)
            .count(),
        3
    );
    for (index, entry) in trace.entries.iter().enumerate() {
        assert_eq!(entry.ordinal, index as u64 + 1);
        assert_eq!(entry.correlation.project_id, PROJECT);
        assert_eq!(entry.correlation.task_id, TASK);
        assert!(entry.correlation.request.is_none());
        assert!(entry.correlation.workflow.is_none());
        if entry.source == TraceSource::CacheObservation {
            assert!(matches!(
                entry.label,
                TelemetryLabel::ProviderReported | TelemetryLabel::Estimated
            ));
        } else {
            assert_eq!(entry.label, TelemetryLabel::Measured);
        }
    }

    // First entry: task_created in queue, attempt 1, no session recorded yet.
    let first = &trace.entries[0];
    assert_eq!(first.kind, "task_created");
    assert_eq!(first.recorded_at, T);
    assert_eq!(first.state_version, Some(1));
    assert_eq!(first.correlation.phase, TracePhase::Queue);
    assert_eq!(first.correlation.attempt, Some(1));
    assert_eq!(first.correlation.session, None);

    // Attempt span entries.
    let opened = trace
        .entries
        .iter()
        .find(|entry| entry.source_ref == "attempt:2:opened")
        .expect("attempt 2 opened");
    assert_eq!(opened.kind, "attempt_opened");
    assert_eq!(opened.correlation.attempt, Some(2));
    assert_eq!(
        opened.correlation.session.as_deref(),
        Some("host-session-b")
    );
    assert_eq!(opened.recorded_at, T + 180);
    let closed = trace
        .entries
        .iter()
        .find(|entry| entry.source_ref == "attempt:1:closed")
        .expect("attempt 1 closed");
    assert_eq!(closed.kind, "attempt_closed");
    assert_eq!(closed.correlation.attempt, Some(1));
    assert_eq!(closed.recorded_at, T + 180);
    assert!(closed.state_version.is_none());

    // Tool call step outcome carries the fingerprint as the tool correlation.
    let tool = trace
        .entries
        .iter()
        .find(|entry| entry.source == TraceSource::StepOutcome && entry.kind == "tool_call")
        .expect("tool call entry");
    assert_eq!(tool.source_ref, "step:1:1");
    assert_eq!(tool.correlation.tool.as_deref(), Some("fp-tool-1"));
    assert_eq!(tool.correlation.attempt, Some(1));
    assert_eq!(tool.correlation.phase, TracePhase::Execution);
    assert_eq!(tool.correlation.subagent, None);

    // Subagent spans.
    let child_start = trace
        .entries
        .iter()
        .find(|entry| entry.source_ref == "subagent:slot-a-child:started")
        .expect("nested subagent started");
    assert_eq!(child_start.kind, "subagent_started");
    assert_eq!(
        child_start.correlation.subagent.as_deref(),
        Some("slot-a-child")
    );
    assert_eq!(child_start.recorded_at, T + 30);
    let parent_finish = trace
        .entries
        .iter()
        .find(|entry| entry.source_ref == "subagent:slot-a:finished")
        .expect("parent subagent finished");
    assert_eq!(parent_finish.kind, "subagent_finished");
    assert_eq!(parent_finish.recorded_at, T + 50);

    // Cache entries carry their measurement label and the waiting phase.
    let reported_cache = trace
        .entries
        .iter()
        .find(|entry| entry.kind == "cache_observation")
        .expect("cache entry");
    assert_eq!(reported_cache.label, TelemetryLabel::ProviderReported);
    assert_eq!(reported_cache.correlation.phase, TracePhase::Waiting);
    assert_eq!(reported_cache.correlation.attempt, Some(1));

    // Waiting and terminal phases follow the recorded status timeline.
    assert!(trace.entries.iter().any(|entry| {
        entry.kind == "task_status_changed"
            && entry.recorded_at == T + 70
            && entry.correlation.phase == TracePhase::Waiting
    }));
    assert!(trace.entries.iter().any(|entry| {
        entry.kind == "task_status_changed"
            && entry.recorded_at == T + 110
            && entry.correlation.phase == TracePhase::Waiting
    }));
    let terminal = trace
        .entries
        .iter()
        .find(|entry| {
            entry.kind == "task_status_changed"
                && entry.recorded_at == T + 200
                && entry.correlation.phase == TracePhase::Terminal
        })
        .expect("terminal status entry");
    assert_eq!(terminal.correlation.attempt, Some(2));
    assert_eq!(
        terminal.correlation.session.as_deref(),
        Some("host-session-b")
    );
    let last = trace.entries.last().expect("last entry");
    assert_eq!(last.kind, "attempt_closed");
    assert_eq!(last.recorded_at, T + 200);
    assert_eq!(last.correlation.attempt, Some(2));

    // Handover entries carry the target session; earlier entries keep none.
    let handover_entry = trace
        .entries
        .iter()
        .find(|entry| entry.kind == "task_handover_recorded")
        .expect("handover entry");
    assert_eq!(handover_entry.recorded_at, T + 180);
    assert_eq!(
        handover_entry.correlation.session.as_deref(),
        Some("host-session-b")
    );

    // Bounded listing truncates deterministically and the report is unaffected.
    let short = db.task_trace(PROJECT, TASK, 5).expect("short trace");
    assert!(short.truncated);
    assert_eq!(short.entries.len(), 5);
    assert_eq!(short.entries, trace.entries[..5].to_vec());
    let exact = db.task_trace(PROJECT, TASK, 30).expect("exact trace");
    assert!(!exact.truncated);
    assert_eq!(exact.entries, trace.entries);
    let report = db.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(report.elapsed_seconds.value, Some(200));

    // Complete hand-computed ordered trace: source_ref, kind, recorded_at,
    // phase, attempt, session, tool, subagent, state_version and label.
    type Row<'a> = (
        &'a str,
        &'a str,
        i64,
        TracePhase,
        Option<u32>,
        Option<&'a str>,
        Option<&'a str>,
        Option<&'a str>,
        Option<u32>,
        TelemetryLabel,
    );
    let expected: Vec<Row<'_>> = vec![
        (
            "event:1",
            "task_created",
            0,
            TracePhase::Queue,
            Some(1),
            None,
            None,
            None,
            Some(1),
            TelemetryLabel::Measured,
        ),
        (
            "attempt:1:opened",
            "attempt_opened",
            0,
            TracePhase::Queue,
            Some(1),
            None,
            None,
            None,
            None,
            TelemetryLabel::Measured,
        ),
        (
            "event:2",
            "task_status_changed",
            10,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            None,
            Some(2),
            TelemetryLabel::Measured,
        ),
        (
            "step:1:1",
            "tool_call",
            20,
            TracePhase::Execution,
            Some(1),
            None,
            Some("fp-tool-1"),
            None,
            None,
            TelemetryLabel::Measured,
        ),
        (
            "step:1:2",
            "failure",
            20,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            None,
            None,
            TelemetryLabel::Measured,
        ),
        (
            "step:1:3",
            "compression",
            20,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            None,
            None,
            TelemetryLabel::Measured,
        ),
        (
            "subagent:slot-a:started",
            "subagent_started",
            30,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            Some("slot-a"),
            None,
            TelemetryLabel::Measured,
        ),
        (
            "subagent:slot-a-child:started",
            "subagent_started",
            30,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            Some("slot-a-child"),
            None,
            TelemetryLabel::Measured,
        ),
        (
            "subagent:slot-a-child:finished",
            "subagent_finished",
            40,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            Some("slot-a-child"),
            None,
            TelemetryLabel::Measured,
        ),
        (
            "subagent:slot-a:finished",
            "subagent_finished",
            50,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            Some("slot-a"),
            None,
            TelemetryLabel::Measured,
        ),
        (
            "event:3",
            "checkpoint_saved",
            60,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            None,
            Some(3),
            TelemetryLabel::Measured,
        ),
        (
            "event:4",
            "task_status_changed",
            70,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            Some(4),
            TelemetryLabel::Measured,
        ),
        (
            "event:5",
            "task_status_changed",
            90,
            TracePhase::Queue,
            Some(1),
            None,
            None,
            None,
            Some(5),
            TelemetryLabel::Measured,
        ),
        (
            "event:6",
            "task_status_changed",
            100,
            TracePhase::Execution,
            Some(1),
            None,
            None,
            None,
            Some(6),
            TelemetryLabel::Measured,
        ),
        (
            "event:7",
            "task_status_changed",
            110,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            Some(7),
            TelemetryLabel::Measured,
        ),
        (
            "event:8",
            "cost_evidence_recorded",
            120,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            Some(7),
            TelemetryLabel::Measured,
        ),
        (
            "event:9",
            "cost_evidence_recorded",
            120,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            Some(7),
            TelemetryLabel::Measured,
        ),
        (
            "event:10",
            "cost_evidence_recorded",
            130,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            Some(7),
            TelemetryLabel::Measured,
        ),
        (
            "event:11",
            "cost_evidence_recorded",
            130,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            Some(7),
            TelemetryLabel::Measured,
        ),
        (
            "event:12",
            "cost_evidence_recorded",
            140,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            Some(7),
            TelemetryLabel::Measured,
        ),
        (
            "cache:1",
            "cache_observation",
            150,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            None,
            TelemetryLabel::ProviderReported,
        ),
        (
            "cache:2",
            "cache_observation",
            150,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            None,
            TelemetryLabel::Estimated,
        ),
        (
            "event:13",
            "failover_decision_recorded",
            160,
            TracePhase::Waiting,
            Some(1),
            None,
            None,
            None,
            Some(7),
            TelemetryLabel::Measured,
        ),
        (
            "event:14",
            "task_handover_recorded",
            180,
            TracePhase::Waiting,
            Some(2),
            Some("host-session-b"),
            None,
            None,
            Some(8),
            TelemetryLabel::Measured,
        ),
        (
            "event:15",
            "task_status_changed",
            180,
            TracePhase::Queue,
            Some(2),
            Some("host-session-b"),
            None,
            None,
            Some(8),
            TelemetryLabel::Measured,
        ),
        (
            "attempt:1:closed",
            "attempt_closed",
            180,
            TracePhase::Queue,
            Some(1),
            Some("host-session-b"),
            None,
            None,
            None,
            TelemetryLabel::Measured,
        ),
        (
            "attempt:2:opened",
            "attempt_opened",
            180,
            TracePhase::Queue,
            Some(2),
            Some("host-session-b"),
            None,
            None,
            None,
            TelemetryLabel::Measured,
        ),
        (
            "event:16",
            "task_status_changed",
            190,
            TracePhase::Execution,
            Some(2),
            Some("host-session-b"),
            None,
            None,
            Some(9),
            TelemetryLabel::Measured,
        ),
        (
            "event:17",
            "task_status_changed",
            200,
            TracePhase::Terminal,
            Some(2),
            Some("host-session-b"),
            None,
            None,
            Some(10),
            TelemetryLabel::Measured,
        ),
        (
            "attempt:2:closed",
            "attempt_closed",
            200,
            TracePhase::Terminal,
            Some(2),
            Some("host-session-b"),
            None,
            None,
            None,
            TelemetryLabel::Measured,
        ),
    ];
    let actual: Vec<Row<'_>> = trace
        .entries
        .iter()
        .map(|entry| {
            (
                entry.source_ref.as_str(),
                entry.kind.as_str(),
                entry.recorded_at - T,
                entry.correlation.phase,
                entry.correlation.attempt,
                entry.correlation.session.as_deref(),
                entry.correlation.tool.as_deref(),
                entry.correlation.subagent.as_deref(),
                entry.state_version,
                entry.label,
            )
        })
        .collect();
    assert_eq!(actual.len(), 30);
    assert_eq!(actual, expected);
}

#[test]
fn fixture_report_matches_hand_computed_totals_and_never_collapses_labels() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_db_path, db, _clock) = build_fixture(&dir);
    let report = db.task_usage_report(PROJECT, TASK).expect("report");

    assert_eq!(report.contract_version, 9);
    assert_eq!(report.project_id, PROJECT);
    assert_eq!(report.task_id, TASK);

    // Elapsed and waiting time by reason: approval 20 s (t70..t90) plus paused
    // 70 s (t110..t180) within a 200 s span.
    assert_eq!(report.elapsed_seconds.label, TelemetryLabel::Calculated);
    assert_eq!(report.elapsed_seconds.value, Some(200));
    assert_eq!(report.waiting_seconds.label, TelemetryLabel::Calculated);
    assert_eq!(report.waiting_seconds.value, Some(90));
    let reasons: Vec<(&str, Option<u64>)> = report
        .waiting_by_reason
        .iter()
        .map(|row| (row.reason.as_str(), row.seconds.value))
        .collect();
    assert_eq!(
        reasons,
        vec![
            ("input", Some(0)),
            ("approval", Some(20)),
            ("credential", Some(0)),
            ("quota", Some(0)),
            ("budget", Some(0)),
            ("dependency", Some(0)),
            ("resource", Some(0)),
            ("retry", Some(0)),
            ("paused", Some(70)),
            ("blocked", Some(0)),
        ]
    );
    assert_eq!(
        report
            .waiting_by_reason
            .iter()
            .map(|row| row.reason.as_str())
            .collect::<Vec<_>>(),
        TELEMETRY_WAITING_REASONS.to_vec()
    );

    // Per-label token totals; unknown rows never render zero.
    let token_row = |label: TelemetryLabel| {
        report
            .token_totals
            .iter()
            .find(|row| row.label == label)
            .expect("token label row")
    };
    let reported = token_row(TelemetryLabel::ProviderReported);
    assert_eq!(reported.records, 2);
    assert_eq!(reported.input_tokens, Some(2_000_000));
    assert_eq!(reported.output_tokens, Some(1_050_000));
    assert_eq!(reported.reasoning_tokens, Some(520_000));
    assert_eq!(reported.cache_read_tokens, Some(200_000));
    assert_eq!(reported.cache_write_tokens, Some(100_000));
    assert_eq!(reported.uncached_tokens, Some(1_800_000));
    let measured = token_row(TelemetryLabel::Measured);
    assert_eq!(measured.records, 1);
    assert_eq!(measured.input_tokens, Some(100));
    assert_eq!(measured.output_tokens, Some(20));
    assert_eq!(measured.reasoning_tokens, None);
    assert_eq!(measured.cache_read_tokens, Some(10));
    assert_eq!(measured.cache_write_tokens, Some(0));
    assert_eq!(measured.uncached_tokens, Some(90));
    let estimated = token_row(TelemetryLabel::Estimated);
    assert_eq!(estimated.records, 1);
    assert_eq!(estimated.input_tokens, Some(10));
    assert_eq!(estimated.output_tokens, Some(5));
    assert_eq!(estimated.reasoning_tokens, None);
    assert_eq!(estimated.cache_read_tokens, Some(0));
    assert_eq!(estimated.cache_write_tokens, Some(0));
    assert_eq!(estimated.uncached_tokens, Some(10));
    let calculated = token_row(TelemetryLabel::Calculated);
    assert_eq!(calculated.records, 0);
    assert_eq!(calculated.input_tokens, None);
    assert_eq!(calculated.uncached_tokens, None);
    let unknown = token_row(TelemetryLabel::Unknown);
    assert_eq!(unknown.records, 1);
    assert_eq!(unknown.input_tokens, None);
    assert_eq!(unknown.output_tokens, None);
    assert_eq!(unknown.reasoning_tokens, None);
    assert_eq!(unknown.cache_read_tokens, None);
    assert_eq!(unknown.cache_write_tokens, None);
    assert_eq!(unknown.uncached_tokens, None);

    // Cache observations stay separated by label and the hit rate is the
    // weighted calculated rate over provider-reported observations only.
    assert_eq!(report.cache_observations.len(), 2);
    let provider_cache = &report.cache_observations[0];
    assert_eq!(provider_cache.label, TelemetryLabel::ProviderReported);
    assert_eq!(provider_cache.records, 1);
    assert_eq!(provider_cache.cache_read_tokens, Some(60));
    assert_eq!(provider_cache.cache_write_tokens, Some(20));
    assert_eq!(provider_cache.uncached_input_tokens, Some(20));
    assert_eq!(provider_cache.estimated_input_tokens, None);
    let estimated_cache = &report.cache_observations[1];
    assert_eq!(estimated_cache.label, TelemetryLabel::Estimated);
    assert_eq!(estimated_cache.records, 1);
    assert_eq!(estimated_cache.estimated_input_tokens, Some(400));
    assert_eq!(estimated_cache.cache_read_tokens, None);
    assert_eq!(
        report.cache_hit_rate_percent.label,
        TelemetryLabel::Calculated
    );
    assert_eq!(report.cache_hit_rate_percent.value, Some(75));

    // Requested effort is not recorded; effective effort is the latest
    // recorded selection.
    assert_eq!(report.requested_effort.label, TelemetryLabel::Unknown);
    assert_eq!(report.requested_effort.value, None);
    assert_eq!(report.effective_effort.label, TelemetryLabel::Measured);
    assert_eq!(report.effective_effort.value.as_deref(), Some("medium"));

    // Cost buckets carry currency and pricing snapshot version and separate
    // measured, provider-reported, calculated and estimated values.
    let buckets: Vec<(&str, &str, TelemetryLabel, u64, u64)> = report
        .cost
        .buckets
        .iter()
        .map(|bucket| {
            (
                bucket.currency.as_str(),
                bucket.pricing_snapshot_version.as_str(),
                bucket.label,
                bucket.records,
                bucket.cost_micros,
            )
        })
        .collect();
    assert_eq!(
        buckets,
        vec![
            (
                "EUR",
                "pricing-2026-12",
                TelemetryLabel::ProviderReported,
                1,
                7_500_000
            ),
            (
                "EUR",
                "pricing-2026-12",
                TelemetryLabel::Calculated,
                1,
                10_000_000
            ),
            ("EUR", "pricing-2026-12", TelemetryLabel::Estimated, 1, 42),
            ("USD", "pricing-usd", TelemetryLabel::Measured, 1, 5),
        ]
    );
    let cost_counts: Vec<(TelemetryLabel, u64)> = report
        .cost
        .records_by_label
        .iter()
        .map(|row| (row.label, row.records))
        .collect();
    assert_eq!(
        cost_counts,
        vec![
            (TelemetryLabel::Measured, 1),
            (TelemetryLabel::ProviderReported, 1),
            (TelemetryLabel::Calculated, 1),
            (TelemetryLabel::Estimated, 1),
            (TelemetryLabel::Unknown, 1),
        ]
    );

    // Counts over recorded rows are calculated; zero is a recorded count.
    assert_eq!(report.task_outcome.label, TelemetryLabel::Measured);
    assert_eq!(report.task_outcome.value.as_deref(), Some("completed"));
    for (name, count, expected) in [
        ("attempts", &report.attempts, 2u64),
        ("retries", &report.retries, 0),
        ("restarts", &report.restarts, 0),
        ("tool_calls", &report.tool_calls, 1),
        ("errors", &report.errors, 1),
        ("timeouts", &report.timeouts, 0),
        ("compressions", &report.compressions, 1),
        ("checkpoints", &report.checkpoints, 1),
        ("rotations", &report.rotations, 0),
        ("failovers", &report.failovers, 1),
        ("confirmed_effects", &report.confirmed_effects, 0),
        ("rejected_effects", &report.rejected_effects, 0),
        ("uncertain_effects", &report.uncertain_effects, 0),
        ("subagent_spans", &report.subagent_spans, 2),
        ("subagent_open", &report.subagent_open, 0),
    ] {
        assert_eq!(count.label, TelemetryLabel::Calculated, "{name}");
        assert_eq!(count.value, Some(expected), "{name}");
    }
    // Subagents: 10 s (t30..t40) plus 20 s (t30..t50) aggregate, 20 s parallel.
    assert_eq!(
        report.subagent_aggregate_seconds.label,
        TelemetryLabel::Calculated
    );
    assert_eq!(report.subagent_aggregate_seconds.value, Some(30));
    assert_eq!(
        report.subagent_parallel_seconds.label,
        TelemetryLabel::Calculated
    );
    assert_eq!(report.subagent_parallel_seconds.value, Some(20));
}

#[test]
fn export_is_redacted_single_line_json_without_bodies_or_secrets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("export.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    let canary_redactor = Redactor::new([CANARY]).expect("redactor");
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    clock.at(T + 10);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.record_step_outcome(
        StepOutcomeInput {
            fence,
            kind: StepKind::ToolCall,
            fingerprint: "fp-tool-1",
            step: 1,
        },
        &clock,
        &empty,
    )
    .expect("step");
    clock.at(T + 20);
    // A canary in a note fails closed and writes no event.
    let refused = storage_label(db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(1_000),
                output_tokens: Some(10),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(7),
            pricing: Some(eur_pricing()),
            note: Some(CANARY),
        },
        &clock,
        &canary_redactor,
    ));
    assert_eq!(refused, "telemetry_redaction");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(1_000),
                output_tokens: Some(10),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(7),
            pricing: Some(eur_pricing()),
            note: Some("fixture provider report"),
        },
        &clock,
        &empty,
    )
    .expect("accepted evidence");

    let export = db
        .export_task_telemetry(PROJECT, TASK, 256, &canary_redactor)
        .expect("export");
    assert_eq!(export.contract_version, 9);
    assert_eq!(export.export_format.as_str(), "json");
    let serialized = serde_json::to_string(&export).expect("serialize");
    assert!(!serialized.contains('\n'));
    assert!(!serialized.contains(CANARY));
    assert!(!serialized.contains("raw prompt"));

    // Exact top-level export keys only.
    let value: Value = serde_json::from_str(&serialized).expect("json");
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "contract_version",
            "export_format",
            "project_id",
            "task_id",
            "trace",
            "usage_report"
        ]
    );
    // No forbidden key appears anywhere in the export tree.
    fn collect_keys<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map {
                    out.push(key.as_str());
                    collect_keys(inner, out);
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect_keys(item, out);
                }
            }
            _ => {}
        }
    }
    let mut all_keys = Vec::new();
    collect_keys(&value, &mut all_keys);
    for forbidden in [
        "prompt",
        "raw_output",
        "raw_outputs",
        "content",
        "reasoning",
        "reasoning_content",
        "chain_of_thought",
        "thoughts",
        "message",
        "messages",
        "tool_arguments",
        "request_body",
        "response_body",
        "body",
        "text",
        "note",
    ] {
        assert!(!all_keys.contains(&forbidden), "forbidden key {forbidden}");
    }
    assert!(
        canary_absent_from_db(&db_path, CANARY),
        "canary leaked into database or WAL"
    );
    // A redactor matching a token that is present in the export refuses it.
    let matching = Redactor::new([TASK]).expect("redactor");
    assert_eq!(
        storage_label(db.export_task_telemetry(PROJECT, TASK, 256, &matching)),
        "telemetry_redaction"
    );
    assert_eq!(
        storage_label(db.export_task_telemetry(PROJECT, TASK, 256, &FailingRedactor)),
        "telemetry_redaction"
    );
}

#[test]
fn bounds_identity_isolation_and_read_only_are_enforced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, mut db, _clock) = build_fixture(&dir);
    let before_task = db.get_task(PROJECT, TASK).expect("task before");
    let before_events = match db.replay(PROJECT, TASK, None).expect("replay before") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };

    assert_eq!(
        storage_label(db.task_trace("bad project!", TASK, 10)),
        "telemetry_identity"
    );
    assert_eq!(
        storage_label(db.task_usage_report(PROJECT, "")),
        "telemetry_identity"
    );
    assert_eq!(
        storage_label(db.task_trace(PROJECT, TASK, 0)),
        "telemetry_limit"
    );
    assert_eq!(
        storage_label(db.task_trace(PROJECT, TASK, MAX_TELEMETRY_TRACE_LIMIT + 1)),
        "telemetry_limit"
    );
    assert_eq!(
        storage_label(db.task_trace(PROJECT, "missing-task", 10)),
        "task_not_found"
    );
    assert_eq!(
        storage_label(db.task_trace(OTHER, TASK, 10)),
        "project_mismatch"
    );
    assert_eq!(
        storage_label(db.task_usage_report(OTHER, TASK)),
        "project_mismatch"
    );

    // Another project's rows never contribute to a project task report.
    let empty = Redactor::empty();
    let clock = StepClock::new(T);
    db.create_task(OTHER, "other-task", &clock, &empty)
        .expect("create other");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: OTHER,
            task_id: "other-task",
            token_label: TelemetryLabel::Measured,
            tokens: TelemetryTokens {
                input_tokens: Some(9_999),
                output_tokens: Some(1),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::Measured,
            cost_micros: Some(9_999),
            pricing: Some(usd_pricing()),
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("other evidence");
    let report = db.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(
        report
            .token_totals
            .iter()
            .find(|row| row.label == TelemetryLabel::Measured)
            .and_then(|row| row.input_tokens),
        Some(100)
    );
    assert_eq!(report.cost.buckets.len(), 4);

    // Reads change no task row and append no event.
    let after_task = db.get_task(PROJECT, TASK).expect("task after");
    assert_eq!(before_task, after_task);
    let after_events = match db.replay(PROJECT, TASK, None).expect("replay after") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert_eq!(before_events, after_events);

    // A database without the required schema fails closed.
    let raw_path = dir.path().join("raw.sqlite");
    let raw = Database::open(&raw_path).expect("raw open");
    assert_eq!(
        storage_label(raw.task_trace(PROJECT, TASK, 10)),
        "telemetry_schema"
    );
    assert_eq!(
        storage_label(raw.task_usage_report(PROJECT, TASK)),
        "telemetry_schema"
    );

    // Tampering with a stored status payload fails closed.
    let connection = rusqlite::Connection::open(&db_path).expect("second connection");
    let seq: i64 = connection
        .query_row(
            "SELECT seq FROM events WHERE project_id = ?1 AND task_id = ?2
             AND type = 'task_status_changed' ORDER BY seq ASC LIMIT 1",
            rusqlite::params![PROJECT, TASK],
            |row| row.get(0),
        )
        .expect("status event seq");
    let payload: String = connection
        .query_row(
            "SELECT payload_json FROM events WHERE seq = ?1",
            [seq],
            |row| row.get(0),
        )
        .expect("payload");
    let tampered = payload.replace("\"running\"", "\"bogus_status\"");
    assert_ne!(tampered, payload);
    connection
        .execute(
            "UPDATE events SET payload_json = ?1 WHERE seq = ?2",
            rusqlite::params![tampered, seq],
        )
        .expect("tamper status payload");
    assert_eq!(
        storage_label(db.task_usage_report(PROJECT, TASK)),
        "telemetry_payload"
    );
    assert_eq!(
        storage_label(db.task_trace(PROJECT, TASK, 10)),
        "telemetry_payload"
    );
}

#[test]
fn pruning_removes_events_and_evidence_without_reconstructing_totals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("prune.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    clock.at(T + 10);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    clock.at(T + 20);
    let first = db
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: TASK,
                token_label: TelemetryLabel::ProviderReported,
                tokens: TelemetryTokens {
                    input_tokens: Some(100),
                    output_tokens: Some(10),
                    cache_read_tokens: Some(0),
                    cache_write_tokens: Some(0),
                    ..Default::default()
                },
                cost_label: TelemetryLabel::ProviderReported,
                cost_micros: Some(500),
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &empty,
        )
        .expect("first evidence");
    clock.at(T + 30);
    let second = db
        .record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: TASK,
                token_label: TelemetryLabel::Estimated,
                tokens: TelemetryTokens {
                    input_tokens: Some(7),
                    output_tokens: Some(3),
                    cache_read_tokens: Some(0),
                    cache_write_tokens: Some(0),
                    ..Default::default()
                },
                cost_label: TelemetryLabel::Estimated,
                cost_micros: Some(9),
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &empty,
        )
        .expect("second evidence");

    let before = db.task_usage_report(PROJECT, TASK).expect("report before");
    assert_eq!(before.waiting_seconds.label, TelemetryLabel::Calculated);
    assert_eq!(before.waiting_seconds.value, Some(0));
    assert_eq!(before.cost.buckets.len(), 2);

    let pruned = db
        .prune_events_before(PROJECT, TASK, second.seq)
        .expect("prune");
    assert!(pruned > 0);
    assert!(first.seq < second.seq);

    let after = db.task_usage_report(PROJECT, TASK).expect("report after");
    // Pruned cost evidence disappears; the report only reflects retained rows.
    assert_eq!(after.cost.buckets.len(), 1);
    assert_eq!(after.cost.buckets[0].label, TelemetryLabel::Estimated);
    assert_eq!(after.cost.buckets[0].cost_micros, 9);
    assert_eq!(
        after
            .token_totals
            .iter()
            .find(|row| row.label == TelemetryLabel::ProviderReported)
            .map(|row| row.records),
        Some(0)
    );
    assert_eq!(
        after
            .token_totals
            .iter()
            .find(|row| row.label == TelemetryLabel::ProviderReported)
            .and_then(|row| row.input_tokens),
        None
    );
    // The pruned task_created event leaves the timeline incomplete: waiting
    // time is unknown, never reconstructed as zero.
    assert_eq!(after.waiting_seconds.label, TelemetryLabel::Unknown);
    assert_eq!(after.waiting_seconds.value, None);
    assert!(
        after
            .waiting_by_reason
            .iter()
            .all(|row| row.seconds.label == TelemetryLabel::Unknown && row.seconds.value.is_none())
    );
    // Elapsed time still spans the retained attempt and event rows.
    assert_eq!(after.elapsed_seconds.label, TelemetryLabel::Calculated);
    assert_eq!(after.elapsed_seconds.value, Some(30));

    let trace = db
        .task_trace(PROJECT, TASK, 256)
        .expect("trace after prune");
    assert!(
        !trace
            .entries
            .iter()
            .any(|entry| entry.kind == "task_created")
    );
    assert_eq!(
        trace
            .entries
            .iter()
            .filter(|entry| entry.kind == "cost_evidence_recorded")
            .count(),
        1
    );
    assert_eq!(
        trace
            .entries
            .iter()
            .filter(|entry| entry.source == TraceSource::Attempt)
            .count(),
        1
    );
}

#[test]
fn prune_task_telemetry_events_is_bounded_dry_run_default_and_dry_run_after_confirm() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("prune-cli.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    clock.at(T + 10);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    clock.at(T + 20);
    for (cost_micros, label) in [
        (500, TelemetryLabel::ProviderReported),
        (9, TelemetryLabel::Estimated),
    ] {
        db.record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: TASK,
                token_label: label,
                tokens: TelemetryTokens {
                    input_tokens: Some(100),
                    output_tokens: Some(10),
                    cache_read_tokens: Some(0),
                    cache_write_tokens: Some(0),
                    ..Default::default()
                },
                cost_label: label,
                cost_micros: Some(cost_micros),
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &empty,
        )
        .expect("cost evidence");
        clock.at(T + 30);
    }
    db.create_task(OTHER, "other-task", &clock, &empty)
        .expect("create other");

    let dry = db
        .prune_task_telemetry_events(PROJECT, TASK, T + 25, MAX_TELEMETRY_PRUNE_ROWS, false)
        .expect("dry run");
    assert!(dry.dry_run);
    assert!(dry.eligible_events > 0);
    assert_eq!(dry.pruned_events, 0);
    assert!(dry.retention_floor_min_seq.is_none());
    let floor_free = db
        .task_usage_report(PROJECT, TASK)
        .expect("report after dry");
    assert_eq!(floor_free.cost.buckets.len(), 2);

    let confirmed = db
        .prune_task_telemetry_events(PROJECT, TASK, T + 25, MAX_TELEMETRY_PRUNE_ROWS, true)
        .expect("confirmed prune");
    assert!(!confirmed.dry_run);
    assert_eq!(confirmed.pruned_events, confirmed.eligible_events);
    assert_eq!(confirmed.retention_floor_min_seq, confirmed.cutoff_seq);
    let floor = confirmed.retention_floor_min_seq.expect("floor");

    // A later dry-run with remaining eligible events reports the persisted
    // floor even though it is below the new cutoff, and deletes nothing.
    let later = db
        .prune_task_telemetry_events(PROJECT, TASK, T + 100, MAX_TELEMETRY_PRUNE_ROWS, false)
        .expect("dry run after confirmed prune");
    assert!(later.dry_run);
    assert!(later.eligible_events > 0);
    assert_eq!(later.pruned_events, 0);
    assert_eq!(later.retention_floor_min_seq, Some(floor));
    assert!(later.cutoff_seq.expect("cutoff") > floor);

    assert_eq!(
        storage_label(db.prune_task_telemetry_events(PROJECT, TASK, T + 100, 0, false)),
        "telemetry_prune_refused"
    );
    assert_eq!(
        storage_label(db.prune_task_telemetry_events(
            PROJECT,
            TASK,
            0,
            MAX_TELEMETRY_PRUNE_ROWS,
            false
        )),
        "telemetry_prune_refused"
    );
    assert_eq!(
        storage_label(db.prune_task_telemetry_events(
            PROJECT,
            TASK,
            T + 100,
            MAX_TELEMETRY_PRUNE_ROWS + 1,
            false
        )),
        "telemetry_limit"
    );
    let other_events: i64 = rusqlite::Connection::open(&db_path)
        .expect("probe")
        .query_row(
            "SELECT COUNT(*) FROM events WHERE project_id = ?1 AND task_id = 'other-task'",
            rusqlite::params![OTHER],
            |row| row.get(0),
        )
        .expect("count other events");
    assert_eq!(other_events, 1);
}

#[test]
fn task_scoped_extension_timeouts_are_counted_and_other_scopes_excluded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("timeouts.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    let connection = rusqlite::Connection::open(&db_path).expect("second connection");
    connection
        .execute(
            "INSERT INTO extension_installs
                (install_scope, project_id, extension_id, version, extension_type,
                 integrity_digest, permission_digest, origin_kind, state, manifest_json,
                 instruction_body, file_count, installed_by, installed_at)
             VALUES ('project', ?1, 'ext-alpha', '1.0.0', 'skill', ?2, ?2, 'manual',
                     'disabled', '{}', '', 0, 'owner', ?3)",
            rusqlite::params![PROJECT, "c".repeat(64), T],
        )
        .expect("insert extension install");
    let insert = |scope_kind: &str, scope_id: &str, outcome: &str| {
        connection
            .execute(
                "INSERT INTO extension_worker_runs
                    (project_id, install_seq, install_scope, extension_id, version, scope_kind,
                     scope_id, entry_point_kind, entry_point_path, input_names_json, input_digest,
                     env_names_json, credential_names_json, config_keys_json, timeout_seconds,
                     outcome, reason, worker_started, worker_stopped, output_digest,
                     output_size, actor, created_at)
                 VALUES (?6, 1, 'project', 'ext-alpha', '1.0.0', ?1, ?2, 'script', 'worker.py',
                         '[]', ?3, '[]', '[]', '[]', 30, ?4, 'fixture', 1, 1, '', 0,
                         'owner', ?5)",
                rusqlite::params![scope_kind, scope_id, "b".repeat(64), outcome, T, PROJECT],
            )
            .expect("insert worker run");
    };
    insert("task", TASK, "timeout");
    insert("task", "other-task", "timeout");
    insert("project", PROJECT, "timeout");
    insert("task", TASK, "ok");

    let report = db.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(report.timeouts.label, TelemetryLabel::Calculated);
    assert_eq!(report.timeouts.value, Some(1));
}

#[test]
fn long_delegation_slot_trace_and_export_succeed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("long-slot.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    clock.at(T + 10);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    let slot = "s".repeat(MAX_TELEMETRY_DELEGATION_SLOT_CHARS);
    clock.at(T + 20);
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.start_delegation(fence, &slot, false, &clock)
        .expect("start long slot");
    clock.at(T + 30);
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.settle_delegation(fence, &slot, DelegationState::OptionalFailed, &clock)
        .expect("settle long slot");

    let trace = db.task_trace(PROJECT, TASK, 256).expect("trace");
    let started = trace
        .entries
        .iter()
        .find(|entry| entry.kind == "subagent_started")
        .expect("started entry");
    assert_eq!(started.source_ref, format!("subagent:{slot}:started"));
    assert_eq!(
        started.source_ref.chars().count(),
        MAX_TELEMETRY_SOURCE_REF_CHARS - 1
    );
    assert_eq!(started.correlation.subagent.as_deref(), Some(slot.as_str()));
    let finished = trace
        .entries
        .iter()
        .find(|entry| entry.kind == "subagent_finished")
        .expect("finished entry");
    assert_eq!(finished.source_ref, format!("subagent:{slot}:finished"));
    assert_eq!(
        finished.source_ref.chars().count(),
        MAX_TELEMETRY_SOURCE_REF_CHARS
    );
    let export = db
        .export_task_telemetry(PROJECT, TASK, 256, &empty)
        .expect("export");
    assert_eq!(export.trace, trace);
    let report = db.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(report.subagent_spans.value, Some(1));
}

#[test]
fn cost_bucket_sums_may_exceed_the_per_record_bound() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("cost-sum.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    clock.at(T + 10);
    for _ in 0..2 {
        db.record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: TASK,
                token_label: TelemetryLabel::ProviderReported,
                tokens: TelemetryTokens {
                    input_tokens: Some(1),
                    output_tokens: Some(1),
                    cache_read_tokens: Some(0),
                    cache_write_tokens: Some(0),
                    ..Default::default()
                },
                cost_label: TelemetryLabel::ProviderReported,
                cost_micros: Some(MAX_TELEMETRY_COST_MICROS),
                pricing: Some(eur_pricing()),
                note: None,
            },
            &clock,
            &empty,
        )
        .expect("cost evidence");
    }
    let report = db.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(report.cost.buckets.len(), 1);
    assert_eq!(report.cost.buckets[0].records, 2);
    assert_eq!(
        report.cost.buckets[0].cost_micros,
        MAX_TELEMETRY_COST_MICROS * 2
    );
    let export = db
        .export_task_telemetry(PROJECT, TASK, 256, &empty)
        .expect("export");
    assert_eq!(export.usage_report, report);
}

/// Effective-clock writers (wait, failover, quota wait) can stamp an event
/// ahead of the raw clock of later events while the forward-only clock
/// watermark is ahead. Already stored rows with a decreasing `created_at`, a
/// status interval closed before it opened and a handover attempt whose close
/// precedes its opening stay readable; the status timeline uses a running
/// maximum timestamp so waiting intervals never overlap (ADR 0164).
#[test]
fn stored_out_of_order_event_timestamps_stay_readable_and_use_a_monotonic_timeline() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, db, _clock) = build_fixture(&dir);
    let connection = rusqlite::Connection::open(&db_path).expect("second connection");
    connection
        .execute(
            "UPDATE events SET created_at = ?1
             WHERE project_id = ?2 AND task_id = ?3 AND type = 'failover_decision_recorded'",
            rusqlite::params![T + 500, PROJECT, TASK],
        )
        .expect("stamp failover decision ahead");
    connection
        .execute(
            "UPDATE events SET created_at = ?1
             WHERE seq = (SELECT seq FROM events
                 WHERE project_id = ?2 AND task_id = ?3 AND type = 'task_status_changed'
                   AND payload_json LIKE '%\"to\":\"waiting\"%'
                 ORDER BY seq ASC LIMIT 1)",
            rusqlite::params![T + 300, PROJECT, TASK],
        )
        .expect("stamp waiting transition ahead of its successor");
    connection
        .execute(
            "UPDATE task_attempts SET created_at = ?1
             WHERE project_id = ?2 AND task_id = ?3 AND attempt_number = 2",
            rusqlite::params![T + 500, PROJECT, TASK],
        )
        .expect("stamp handover attempt ahead of its close");

    // Premises: the stored stream really decreases and the handover attempt
    // closes before its opening stamp.
    let stamps: Vec<i64> = connection
        .prepare(
            "SELECT created_at FROM events
             WHERE project_id = ?1 AND task_id = ?2 ORDER BY seq ASC",
        )
        .expect("event query")
        .query_map(rusqlite::params![PROJECT, TASK], |row| row.get(0))
        .expect("event rows")
        .collect::<Result<_, _>>()
        .expect("event stamps");
    assert!(
        stamps.windows(2).any(|pair| pair[1] < pair[0]),
        "expected a backward event timestamp: {stamps:?}"
    );
    let closed_before_open: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM task_attempts
             WHERE project_id = ?1 AND task_id = ?2 AND attempt_number = 2
               AND ended_at IS NOT NULL AND ended_at < created_at",
            rusqlite::params![PROJECT, TASK],
            |row| row.get(0),
        )
        .expect("attempt premise");
    assert_eq!(closed_before_open, 1);
    drop(connection);

    let report = db
        .task_usage_report(PROJECT, TASK)
        .expect("report readable");
    assert_eq!(report.elapsed_seconds.value, Some(500));
    // The running maximum at T+300 holds for the later raw-clock transitions,
    // so the waiting intervals collapse to zero instead of overlapping.
    assert_eq!(report.waiting_seconds.value, Some(0));
    let reason = |name: &str| {
        report
            .waiting_by_reason
            .iter()
            .find(|row| row.reason == name)
            .expect("reason row")
            .seconds
            .value
    };
    assert_eq!(reason("approval"), Some(0));
    assert_eq!(reason("paused"), Some(0));
    assert!(
        report.waiting_seconds.value <= report.elapsed_seconds.value,
        "waiting must never exceed elapsed: {report:?}"
    );

    let trace = db.task_trace(PROJECT, TASK, 256).expect("trace readable");
    // Attempt correlation keeps its documented timestamp rule: an event after
    // the handover sequence but stamped before the ahead handover attempt
    // correlates to attempt 1 (documented limitation).
    let completion = trace
        .entries
        .iter()
        .find(|entry| {
            entry.source == TraceSource::Event
                && entry.kind == "task_status_changed"
                && entry.recorded_at == T + 200
        })
        .expect("completion event entry");
    assert_eq!(completion.correlation.attempt, Some(1));
    // A non-event entry uses the highest-sequence transition at or before its
    // timestamp: the ahead-stamped attempt 2 entry opens at T+500 and sees the
    // final completed transition.
    let attempt_two = trace
        .entries
        .iter()
        .find(|entry| entry.source_ref == "attempt:2:opened")
        .expect("attempt 2 opened entry");
    assert_eq!(attempt_two.recorded_at, T + 500);
    assert_eq!(attempt_two.correlation.phase, TracePhase::Terminal);
    db.export_task_telemetry(PROJECT, TASK, 256, &Redactor::empty())
        .expect("export readable");
}

#[test]
fn out_of_order_status_transition_does_not_overlap_waiting_intervals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, db, _clock) = build_fixture(&dir);
    let connection = rusqlite::Connection::open(&db_path).expect("second connection");
    // Move the requeue (queued at T+90) after the pause (paused at T+110):
    // approval runs T+70..T+120 (50 s) and paused T+120..T+180 (60 s) under
    // the running maximum. A per-interval clamp would count paused from T+110
    // and report 120 s waiting for the same span.
    connection
        .execute(
            "UPDATE events SET created_at = ?1
             WHERE project_id = ?2 AND task_id = ?3
               AND type = 'task_status_changed' AND created_at = ?4",
            rusqlite::params![T + 120, PROJECT, TASK, T + 90],
        )
        .expect("stamp requeue after pause");
    drop(connection);

    let report = db
        .task_usage_report(PROJECT, TASK)
        .expect("report readable");
    assert_eq!(report.elapsed_seconds.value, Some(200));
    assert_eq!(report.waiting_seconds.value, Some(110));
    let reason = |name: &str| {
        report
            .waiting_by_reason
            .iter()
            .find(|row| row.reason == name)
            .expect("reason row")
            .seconds
            .value
    };
    assert_eq!(reason("approval"), Some(50));
    assert_eq!(reason("paused"), Some(60));
    assert!(
        report.waiting_seconds.value <= report.elapsed_seconds.value,
        "waiting must never exceed elapsed: {report:?}"
    );
}

#[test]
fn stored_row_tampering_fails_closed_with_telemetry_payload() {
    fn tamper_cost_payload(conn: &rusqlite::Connection) {
        let seq: i64 = conn
            .query_row(
                "SELECT seq FROM events WHERE project_id = ?1 AND task_id = ?2
                 AND type = 'cost_evidence_recorded' ORDER BY seq ASC LIMIT 1",
                rusqlite::params![PROJECT, TASK],
                |row| row.get(0),
            )
            .expect("cost seq");
        conn.execute(
            "UPDATE events SET payload_json = '{\"prompt\":\"canary\"}' WHERE seq = ?1",
            [seq],
        )
        .expect("tamper cost payload");
    }
    fn tamper_attempt_mode(conn: &rusqlite::Connection) {
        conn.execute("PRAGMA ignore_check_constraints = ON", [])
            .expect("ignore checks");
        conn.execute(
            "UPDATE task_attempts SET mode = 'bogus' WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper attempt mode");
    }
    fn tamper_step_kind(conn: &rusqlite::Connection) {
        conn.execute("PRAGMA ignore_check_constraints = ON", [])
            .expect("ignore checks");
        conn.execute(
            "UPDATE step_outcomes SET kind = 'bogus' WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper step kind");
    }
    fn tamper_cache_row(conn: &rusqlite::Connection) {
        conn.execute("PRAGMA ignore_check_constraints = ON", [])
            .expect("ignore checks");
        conn.execute(
            "UPDATE context_cache_observations SET label = 'bogus'
             WHERE project_id = ?1 AND task_id = ?2 AND label = 'provider_reported'",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper cache row");
    }
    fn tamper_negative_timestamp(conn: &rusqlite::Connection) {
        let seq: i64 = conn
            .query_row(
                "SELECT MAX(seq) FROM events WHERE project_id = ?1 AND task_id = ?2",
                rusqlite::params![PROJECT, TASK],
                |row| row.get(0),
            )
            .expect("max seq");
        conn.execute("UPDATE events SET created_at = -1 WHERE seq = ?1", [seq])
            .expect("tamper timestamp");
    }
    fn tamper_negative_attempt_created(conn: &rusqlite::Connection) {
        conn.execute("PRAGMA ignore_check_constraints = ON", [])
            .expect("ignore checks");
        conn.execute(
            "UPDATE task_attempts SET created_at = -1
             WHERE project_id = ?1 AND task_id = ?2 AND attempt_number = 1",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper attempt created_at");
    }
    fn tamper_negative_attempt_ended(conn: &rusqlite::Connection) {
        conn.execute("PRAGMA ignore_check_constraints = ON", [])
            .expect("ignore checks");
        conn.execute(
            "UPDATE task_attempts SET ended_at = -1
             WHERE project_id = ?1 AND task_id = ?2 AND ended_at IS NOT NULL",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper attempt ended_at");
    }
    fn tamper_delegation_order(conn: &rusqlite::Connection) {
        conn.execute("PRAGMA ignore_check_constraints = ON", [])
            .expect("ignore checks");
        conn.execute(
            "UPDATE task_delegations SET finished_at = started_at - 1
             WHERE project_id = ?1 AND task_id = ?2 AND slot = 'slot-a'",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper delegation order");
    }
    fn tamper_negative_seq(conn: &rusqlite::Connection) {
        let seq: i64 = conn
            .query_row(
                "SELECT seq FROM events WHERE project_id = ?1 AND task_id = ?2
                 AND type = 'checkpoint_saved' ORDER BY seq ASC LIMIT 1",
                rusqlite::params![PROJECT, TASK],
                |row| row.get(0),
            )
            .expect("checkpoint seq");
        conn.execute("UPDATE events SET seq = -1 WHERE seq = ?1", [seq])
            .expect("tamper seq");
    }
    fn tamper_effort(conn: &rusqlite::Connection) {
        conn.execute(
            "UPDATE failover_decisions SET selected_effort = 'bad effort!'
             WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper effort");
    }

    type TamperCase = (&'static str, fn(&rusqlite::Connection), bool);
    let cases: Vec<TamperCase> = vec![
        ("cost evidence payload", tamper_cost_payload, false),
        ("attempt mode", tamper_attempt_mode, true),
        ("step kind", tamper_step_kind, true),
        ("cache observation row", tamper_cache_row, true),
        ("negative event timestamp", tamper_negative_timestamp, true),
        (
            "negative attempt timestamp",
            tamper_negative_attempt_created,
            true,
        ),
        (
            "negative attempt end timestamp",
            tamper_negative_attempt_ended,
            true,
        ),
        (
            "delegation finish before start",
            tamper_delegation_order,
            true,
        ),
        ("negative event seq", tamper_negative_seq, true),
        ("selected effort", tamper_effort, false),
    ];
    for (name, tamper, trace_fails) in cases {
        let dir = tempfile::tempdir().expect("tempdir");
        let (db_path, db, _clock) = build_fixture(&dir);
        let connection = rusqlite::Connection::open(&db_path).expect("second connection");
        tamper(&connection);
        drop(connection);
        let empty = Redactor::empty();
        assert_eq!(
            storage_label(db.task_usage_report(PROJECT, TASK)),
            "telemetry_payload",
            "{name}"
        );
        assert_eq!(
            storage_label(db.export_task_telemetry(PROJECT, TASK, 256, &empty)),
            "telemetry_payload",
            "{name}"
        );
        if trace_fails {
            assert_eq!(
                storage_label(db.task_trace(PROJECT, TASK, 10)),
                "telemetry_payload",
                "{name}"
            );
        }
    }
}

#[test]
fn partial_task_schema_fails_closed_with_telemetry_schema() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, db, _clock) = build_fixture(&dir);
    let connection = rusqlite::Connection::open(&db_path).expect("second connection");
    connection
        .execute("ALTER TABLE tasks DROP COLUMN steering_version", [])
        .expect("drop task column");
    drop(connection);
    assert_eq!(
        storage_label(db.task_trace(PROJECT, TASK, 10)),
        "telemetry_schema"
    );
    assert_eq!(
        storage_label(db.task_usage_report(PROJECT, TASK)),
        "telemetry_schema"
    );
}

fn table_count(path: &Path, table: &str) -> i64 {
    rusqlite::Connection::open(path)
        .expect("probe connection")
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("count rows")
}

#[test]
fn retention_policy_round_trip_increments_version_and_read_never_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("policy.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    assert_eq!(db.telemetry_retention_policy(PROJECT).expect("read"), None);

    let first = db
        .set_telemetry_retention_policy(PROJECT, 3600, T)
        .expect("set");
    assert_eq!(
        first,
        TelemetryRetentionPolicy {
            contract_version: TELEMETRY_CONTRACT_VERSION,
            project_id: PROJECT.to_string(),
            max_event_age_seconds: 3600,
            policy_version: 1,
            updated_at: T,
        }
    );
    assert_eq!(validate_telemetry_retention_policy(&first), Ok(()));

    let second = db
        .set_telemetry_retention_policy(PROJECT, MAX_TELEMETRY_RETENTION_AGE_SECONDS, T + 5)
        .expect("re-set");
    assert_eq!(second.policy_version, 2);
    assert_eq!(
        second.max_event_age_seconds,
        MAX_TELEMETRY_RETENTION_AGE_SECONDS
    );
    assert_eq!(second.updated_at, T + 5);
    assert_eq!(table_count(&db_path, "telemetry_retention_policies"), 1);

    let events_before = table_count(&db_path, "events");
    let audit_before = table_count(&db_path, "audit_log");
    assert_eq!(
        db.telemetry_retention_policy(PROJECT).expect("read"),
        Some(second.clone())
    );
    assert_eq!(table_count(&db_path, "events"), events_before);
    assert_eq!(table_count(&db_path, "audit_log"), audit_before);

    // Project isolation and clear semantics.
    assert_eq!(db.telemetry_retention_policy(OTHER).expect("other"), None);
    assert!(db.clear_telemetry_retention_policy(PROJECT).expect("clear"));
    assert_eq!(db.telemetry_retention_policy(PROJECT).expect("read"), None);
    assert!(
        !db.clear_telemetry_retention_policy(PROJECT)
            .expect("re-clear")
    );
    assert_eq!(table_count(&db_path, "telemetry_retention_policies"), 0);
}

#[test]
fn retention_policy_upsert_rolls_back_atomically_on_failure() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("policy-rollback.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let initial = db
        .set_telemetry_retention_policy(PROJECT, 3600, T)
        .expect("set");
    assert_eq!(initial.policy_version, 1);

    // A failing update rolls back the whole immediate transaction, leaving the
    // existing row and version intact.
    let conn = rusqlite::Connection::open(&db_path).expect("trigger connection");
    conn.execute_batch(
        "CREATE TRIGGER fail_policy_upsert BEFORE UPDATE ON telemetry_retention_policies
         BEGIN SELECT RAISE(ABORT, 'forced policy upsert failure'); END;",
    )
    .expect("create update trigger");
    assert!(
        db.set_telemetry_retention_policy(PROJECT, 7200, T + 10)
            .is_err()
    );
    assert_eq!(
        db.telemetry_retention_policy(PROJECT).expect("read"),
        Some(initial.clone())
    );
    assert_eq!(table_count(&db_path, "telemetry_retention_policies"), 1);
    conn.execute_batch("DROP TRIGGER fail_policy_upsert;")
        .expect("drop update trigger");

    // A failing first insert leaves no row behind.
    conn.execute_batch(
        "CREATE TRIGGER fail_policy_insert BEFORE INSERT ON telemetry_retention_policies
         BEGIN SELECT RAISE(ABORT, 'forced policy insert failure'); END;",
    )
    .expect("create insert trigger");
    assert!(
        db.set_telemetry_retention_policy(OTHER, 7200, T + 20)
            .is_err()
    );
    assert_eq!(db.telemetry_retention_policy(OTHER).expect("read"), None);
    assert_eq!(table_count(&db_path, "telemetry_retention_policies"), 1);
    conn.execute_batch("DROP TRIGGER fail_policy_insert;")
        .expect("drop insert trigger");

    let next = db
        .set_telemetry_retention_policy(PROJECT, 7200, T + 30)
        .expect("set after rollback");
    assert_eq!(next.policy_version, 2);
    assert_eq!(next.max_event_age_seconds, 7200);
    assert_eq!(
        db.telemetry_retention_policy(PROJECT).expect("final"),
        Some(next)
    );
}

#[test]
fn retention_policy_refuses_invalid_identity_bounds_and_tampered_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("policy-refusals.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);

    assert_eq!(
        storage_label(db.telemetry_retention_policy("bad project!")),
        "telemetry_identity"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_policy("bad project!", 3600, T)),
        "telemetry_identity"
    );
    assert_eq!(
        storage_label(db.clear_telemetry_retention_policy("bad project!")),
        "telemetry_identity"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_policy(PROJECT, 0, T)),
        "telemetry_limit"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_policy(
            PROJECT,
            MAX_TELEMETRY_RETENTION_AGE_SECONDS + 1,
            T
        )),
        "telemetry_limit"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_policy(PROJECT, 3600, -1)),
        "telemetry_policy"
    );
    assert_eq!(db.telemetry_retention_policy(PROJECT).expect("none"), None);

    db.set_telemetry_retention_policy(PROJECT, 3600, T)
        .expect("set");
    // Out-of-band tampering past the table CHECK constraints fails closed.
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .expect("ignore checks");
        raw.execute(
            "UPDATE telemetry_retention_policies SET schema_version = 2 WHERE project_id = ?1",
            rusqlite::params![PROJECT],
        )
        .expect("tamper schema_version");
    }
    assert_eq!(
        storage_label(db.telemetry_retention_policy(PROJECT)),
        "telemetry_policy"
    );
    assert_eq!(
        storage_label(db.clear_telemetry_retention_policy(PROJECT)),
        "telemetry_policy"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_policy(PROJECT, 3600, T)),
        "telemetry_policy"
    );
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .expect("ignore checks");
        raw.execute(
            "UPDATE telemetry_retention_policies
             SET schema_version = 1, max_event_age_seconds = 0
             WHERE project_id = ?1",
            rusqlite::params![PROJECT],
        )
        .expect("tamper max_event_age_seconds");
    }
    assert_eq!(
        storage_label(db.telemetry_retention_policy(PROJECT)),
        "telemetry_policy"
    );
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .expect("ignore checks");
        raw.execute(
            "UPDATE telemetry_retention_policies
             SET max_event_age_seconds = 3600, policy_version = 0
             WHERE project_id = ?1",
            rusqlite::params![PROJECT],
        )
        .expect("tamper policy_version");
    }
    assert_eq!(
        storage_label(db.telemetry_retention_policy(PROJECT)),
        "telemetry_policy"
    );
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .expect("ignore checks");
        raw.execute(
            "UPDATE telemetry_retention_policies
             SET policy_version = 1, updated_at = -1
             WHERE project_id = ?1",
            rusqlite::params![PROJECT],
        )
        .expect("tamper updated_at");
    }
    assert_eq!(
        storage_label(db.telemetry_retention_policy(PROJECT)),
        "telemetry_policy"
    );
    let raw = rusqlite::Connection::open(&db_path).expect("raw");
    raw.execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .expect("restore checks");
}

#[test]
fn missing_policy_table_or_audit_log_fails_closed_with_telemetry_schema() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, mut db, _clock) = build_fixture(&dir);
    let connection = rusqlite::Connection::open(&db_path).expect("second connection");
    connection
        .execute("DROP TABLE telemetry_retention_policies", [])
        .expect("drop policy table");
    drop(connection);
    assert_eq!(
        storage_label(db.telemetry_retention_policy(PROJECT)),
        "telemetry_schema"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_policy(PROJECT, 10, T)),
        "telemetry_schema"
    );
    assert_eq!(
        storage_label(db.clear_telemetry_retention_policy(PROJECT)),
        "telemetry_schema"
    );
    assert_eq!(
        storage_label(db.task_trace(PROJECT, TASK, 10)),
        "telemetry_schema"
    );

    let dir2 = tempfile::tempdir().expect("tempdir");
    let (db_path2, mut db2, _clock2) = build_fixture(&dir2);
    let connection = rusqlite::Connection::open(&db_path2).expect("second connection");
    connection
        .execute_batch("DROP TABLE audit_log;")
        .expect("drop audit log");
    drop(connection);
    assert_eq!(
        storage_label(db2.telemetry_retention_policy(PROJECT)),
        "telemetry_schema"
    );
    assert_eq!(
        storage_label(db2.set_telemetry_retention_policy(PROJECT, 10, T)),
        "telemetry_schema"
    );
    assert_eq!(
        storage_label(db2.task_usage_report(PROJECT, TASK)),
        "telemetry_schema"
    );
}

#[test]
fn missing_compression_signal_tables_fail_closed_with_telemetry_schema() {
    for table in [
        "context_compression_signals",
        "context_compression_saturations",
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let (db_path, db, _clock) = build_fixture(&dir);
        let connection = rusqlite::Connection::open(&db_path).expect("second connection");
        connection
            .execute(&format!("DROP TABLE {table}"), [])
            .expect("drop signal table");
        drop(connection);
        assert_eq!(
            storage_label(db.task_usage_report(PROJECT, TASK)),
            "telemetry_schema",
            "{table}"
        );
        assert_eq!(
            storage_label(db.task_trace(PROJECT, TASK, 10)),
            "telemetry_schema",
            "{table}"
        );
    }
}

#[test]
fn schema_34_upgrade_adds_empty_policy_table_and_preserves_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("upgrade-34.sqlite");
    let clock = StepClock::new(T);
    let mut db = {
        let conn = rusqlite::Connection::open(&db_path).expect("open schema 34");
        conn.execute_batch(
            "CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at INTEGER NOT NULL
            );",
        )
        .expect("schema_migrations");
        for migration in impkeeper_storage::MIGRATIONS
            .iter()
            .take_while(|entry| entry.version <= 34)
        {
            conn.execute_batch(migration.sql).expect("apply migration");
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![migration.version, migration.name, T],
            )
            .expect("record migration");
        }
        drop(conn);
        let db = Database::open(&db_path).expect("open schema 34 write");
        assert_eq!(db.schema_version().expect("schema"), 34);
        db
    };
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create task on schema 34");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(100),
                output_tokens: Some(10),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(5),
            pricing: Some(eur_pricing()),
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("cost evidence on schema 34");
    // Before migration 35 the policy API fails closed.
    assert_eq!(
        storage_label(db.set_telemetry_retention_policy(PROJECT, 3600, T)),
        "telemetry_schema"
    );
    assert_eq!(
        storage_label(db.telemetry_retention_policy(PROJECT)),
        "telemetry_schema"
    );
    drop(db);

    let mut random = DeterministicRandom::new(9);
    let mut upgraded =
        Database::open_migrated(&db_path, &clock, &mut random).expect("upgrade to schema 39");
    assert_eq!(upgraded.schema_version().expect("schema"), 51);
    assert_eq!(
        upgraded.get_task(PROJECT, TASK).expect("task").task_id,
        TASK
    );
    assert_eq!(table_count(&db_path, "events"), 2);
    // No policy row is backfilled by the upgrade.
    assert_eq!(
        upgraded.telemetry_retention_policy(PROJECT).expect("read"),
        None
    );
    let policy = upgraded
        .set_telemetry_retention_policy(PROJECT, 3600, T + 1)
        .expect("set after upgrade");
    assert_eq!(policy.policy_version, 1);
}

fn analytics_request(
    start_at: i64,
    end_at: i64,
    comparison: Option<(i64, i64)>,
    statuses: &[&str],
) -> AnalyticsRequest {
    AnalyticsRequest {
        project_id: PROJECT.to_string(),
        captured_at: T + 10_000,
        window: AnalyticsWindow { start_at, end_at },
        comparison: comparison.map(|(start_at, end_at)| AnalyticsWindow { start_at, end_at }),
        filters: statuses
            .iter()
            .map(|status| AnalyticsFilter {
                dimension: AnalyticsFilterDimension::TaskStatus,
                value: (*status).to_string(),
            })
            .collect(),
    }
}

type Totals = Vec<(TelemetryLabel, Option<u64>)>;

fn metric_of(
    model: &AnalyticsReadModel,
    category: AnalyticsCategory,
    id: AnalyticsMetricId,
) -> Option<(Totals, Totals)> {
    let pairs = |totals: &[impkeeper_core::telemetry::LabelledCount]| {
        totals.iter().map(|t| (t.label, t.value)).collect()
    };
    model.categories[category as usize]
        .metrics
        .iter()
        .find(|metric| metric.id == id)
        .map(|metric| (pairs(&metric.totals), pairs(&metric.comparison)))
}

fn breakdown_of(
    model: &AnalyticsReadModel,
    category: AnalyticsCategory,
) -> Vec<(&str, Option<u64>)> {
    model.categories[category as usize]
        .breakdown
        .iter()
        .map(|row| (row.key.as_str(), row.value))
        .collect()
}

fn calculated(value: u64) -> Totals {
    vec![(TelemetryLabel::Calculated, Some(value))]
}

#[test]
fn analytics_aggregates_windows_labels_filters_and_breakdowns() {
    use AnalyticsCategory as Category;
    use AnalyticsMetricId as Id;
    use TelemetryLabel::{Estimated, Measured, ProviderReported, Unknown};

    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, mut db, clock) = build_fixture(&dir);
    let empty = Redactor::empty();

    // One manual rotation in the current window.
    clock.at(T + 210);
    db.rotate_context(
        RotationDraft {
            project_id: PROJECT,
            task_id: TASK,
            reason: RotationReason::Manual,
            actor: "owner",
            note: None,
            resource: RotationResource {
                tokens_before: 100,
                tokens_after: 50,
            },
        },
        &clock,
        &empty,
    )
    .expect("rotation");
    // A task that fails and is retried, and a zero-token evidence row in the
    // earlier window.
    clock.at(T + 220);
    db.create_task(PROJECT, "retry-task", &clock, &empty)
        .expect("create");
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    db.finish_task(
        PROJECT,
        "retry-task",
        claim.task.version,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: claim.lease.lease_epoch,
        },
        FinishOutcome::Failed { reason: "fixture" },
        &clock,
        &empty,
    )
    .expect("fail");
    let version = db.get_task(PROJECT, "retry-task").expect("task").version;
    db.retry_task(PROJECT, "retry-task", version, None, &clock, &empty)
        .expect("retry");
    clock.at(T - 500);
    db.create_task(PROJECT, "earlier-task", &clock, &empty)
        .expect("create");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "earlier-task",
            token_label: Estimated,
            tokens: TelemetryTokens {
                input_tokens: Some(1),
                output_tokens: Some(0),
                ..TelemetryTokens::default()
            },
            cost_label: Unknown,
            cost_micros: None,
            pricing: None,
            note: Some(CANARY),
        },
        &clock,
        &empty,
    )
    .expect("earlier evidence");
    // Another project never contributes.
    clock.at(T + 230);
    db.create_task(OTHER, "foreign-task", &clock, &empty)
        .expect("foreign");

    let request = analytics_request(T, T + 1000, Some((T - 1000, T)), &[]);
    let events = table_count(&db_path, "events");
    let audit = table_count(&db_path, "audit_log");
    let task = db.get_task(PROJECT, TASK).expect("task");
    let model = db.project_analytics_read_model(&request).expect("model");
    assert_eq!(table_count(&db_path, "events"), events);
    assert_eq!(table_count(&db_path, "audit_log"), audit);
    assert_eq!(db.get_task(PROJECT, TASK).expect("task"), task);
    assert_eq!(model.contract_version, 9);
    assert_eq!(model.validate(), Ok(()));
    let text = serde_json::to_string(&model).expect("json");
    assert!(!text.contains(CANARY) && !text.contains("foreign-task"));

    let records: i64 = rusqlite::Connection::open(&db_path)
        .expect("open")
        .query_row(
            "SELECT COUNT(*) FROM events WHERE project_id = ?1 AND created_at >= ?2",
            [PROJECT.to_string(), T.to_string()],
            |row| row.get(0),
        )
        .expect("count");
    for (category, id, current, earlier) in [
        (Category::Overview, Id::Records, records as u64, 2),
        (Category::Overview, Id::TasksCompleted, 1, 0),
        (Category::Tasks, Id::TasksFailed, 1, 0),
        (Category::Tasks, Id::Attempts, 4, 1),
        (Category::Tasks, Id::Retries, 1, 0),
        (Category::Context, Id::ContextRotations, 1, 0),
        (Category::Tools, Id::ToolCalls, 1, 0),
        (Category::Tools, Id::Errors, 1, 0),
    ] {
        assert_eq!(
            metric_of(&model, category, id),
            Some((calculated(current), calculated(earlier))),
            "{id:?}"
        );
    }
    let tokens = |measured, reported, estimated| {
        vec![
            (Measured, Some(measured)),
            (ProviderReported, Some(reported)),
            (Estimated, Some(estimated)),
            (Unknown, None),
        ]
    };
    assert_eq!(
        metric_of(&model, Category::Financial, Id::InputTokens),
        Some((tokens(100, 2_000_000, 10), vec![(Estimated, Some(1))]))
    );
    assert_eq!(
        metric_of(&model, Category::Financial, Id::OutputTokens),
        Some((tokens(20, 1_050_000, 5), vec![(Estimated, Some(0))]))
    );
    assert_eq!(
        metric_of(&model, Category::Financial, Id::CacheReadTokens),
        Some((tokens(10, 200_000, 0), vec![(Unknown, None)]))
    );
    // EUR and USD: no single-currency total, only the unvalued marker.
    assert_eq!(
        metric_of(&model, Category::Financial, Id::CostMicros),
        Some((vec![(Unknown, None)], vec![(Unknown, None)]))
    );
    assert_eq!(
        breakdown_of(&model, Category::Financial),
        vec![
            ("EUR:calculated", Some(10_000_000)),
            ("EUR:estimated", Some(42)),
            ("EUR:provider_reported", Some(7_500_000)),
            ("USD:measured", Some(5)),
        ]
    );
    assert_eq!(
        metric_of(&model, Category::Context, Id::CacheHitRatePercent),
        Some((calculated(10), vec![(Unknown, None)]))
    );
    assert_eq!(
        breakdown_of(&model, Category::Context),
        vec![("manual", Some(1))]
    );
    assert_eq!(
        breakdown_of(&model, Category::Models),
        vec![("claude-fixture", Some(1))]
    );
    assert_eq!(
        breakdown_of(&model, Category::Providers),
        vec![("anthropic", Some(1))]
    );
    for category in [
        Category::Agents,
        Category::Skills,
        Category::Optimization,
        Category::SystemResources,
    ] {
        let row = &model.categories[category as usize];
        assert!(row.metrics.is_empty() && row.breakdown.is_empty() && !row.truncated);
    }

    // The window end is exclusive.
    let cut = db
        .project_analytics_read_model(&analytics_request(T, T + 200, None, &[]))
        .expect("cut");
    assert_eq!(
        metric_of(&cut, Category::Tasks, Id::TasksCompleted),
        Some((calculated(0), Vec::new()))
    );

    // Status filter: latest transition at or before the window end.
    let completed = db
        .project_analytics_read_model(&analytics_request(
            T,
            T + 1000,
            Some((T - 1000, T)),
            &["completed"],
        ))
        .expect("completed");
    assert_eq!(
        breakdown_of(&completed, Category::Tasks)
            .iter()
            .map(|row| row.0)
            .collect::<Vec<_>>(),
        vec![TASK]
    );
    assert_eq!(
        metric_of(&completed, Category::Overview, Id::Records).map(|m| m.1),
        Some(calculated(0))
    );
    let queued = db
        .project_analytics_read_model(&analytics_request(T, T + 1000, None, &["queued"]))
        .expect("queued");
    assert_eq!(
        breakdown_of(&queued, Category::Tasks)
            .iter()
            .map(|row| row.0)
            .collect::<Vec<_>>(),
        vec!["retry-task"]
    );

    assert_eq!(
        storage_label(db.project_analytics_read_model(&analytics_request(T, T, None, &[]))),
        "telemetry_analytics"
    );
    assert_eq!(
        storage_label(db.project_analytics_read_model(&analytics_request(
            T,
            T + 1,
            None,
            &["nonsense"]
        ))),
        "telemetry_analytics_filter"
    );

    // More than 16 tasks truncate deterministically.
    clock.at(T + 300);
    for index in 0..17 {
        db.create_task(PROJECT, &format!("bulk-{index:02}"), &clock, &empty)
            .expect("bulk");
    }
    let many = db.project_analytics_read_model(&request).expect("many");
    let row = &many.categories[Category::Tasks as usize];
    assert!(row.truncated);
    assert_eq!(row.breakdown.len(), 16);
    assert_eq!(row.breakdown[0].key, "bulk-00");
    assert_eq!(row.breakdown[15].key, "bulk-15");

    // Checked sums fail closed, then a tampered row wins over the overflow.
    let conn = rusqlite::Connection::open(&db_path).expect("open");
    conn.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 18500)
         INSERT INTO events
            (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
         SELECT project_id, task_id, type,
                json_set(payload_json, '$.cost_micros', 1000000000000000),
                state_version, created_at, schema_version
         FROM (SELECT * FROM events
               WHERE type = 'cost_evidence_recorded'
                 AND json_extract(payload_json, '$.cost_label') = 'estimated'
               LIMIT 1), n",
        [],
    )
    .expect("bulk evidence");
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request)),
        "telemetry_overflow"
    );
    conn.execute(
        "UPDATE events SET payload_json = '{}' WHERE type = 'context_rotated'",
        [],
    )
    .expect("tamper");
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request)),
        "telemetry_payload"
    );
}

#[test]
fn analytics_model_provider_task_filters_comparison_and_route_tampering() {
    use AnalyticsCategory as Category;
    use AnalyticsMetricId as Id;

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("analytics-dimensions.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();

    // Earlier window [T, T+100): task-beta, task-alpha, task-beta2, task-beta3.
    // Primary window [T+100, T+200): task-gamma, task-delta, task-epsilon.
    for (task, at) in [
        ("task-beta", T + 10),
        ("task-alpha", T + 15),
        ("task-beta2", T + 30),
        ("task-beta3", T + 40),
        ("task-gamma", T + 120),
        ("task-delta", T + 130),
        ("task-epsilon", T + 140),
    ] {
        clock.at(at);
        db.create_task(PROJECT, task, &clock, &empty).expect("task");
    }
    clock.at(T + 145);
    db.create_task(OTHER, "foreign-task", &clock, &empty)
        .expect("foreign task");

    {
        let conn = rusqlite::Connection::open(&db_path).expect("open seed");
        let insert_route = |task: &str, seq: i64, provider: &str, model: &str, at: i64| {
            conn.execute(
                "INSERT INTO route_selection_explanations
                    (project_id, task_id, seq, stack_json, effective_json, selected_provider,
                     selected_model, selected_effort, evaluations_json, note, recorded_at)
                 VALUES (?1, ?2, ?3, '{}', '{\"route_mode\":\"balanced\"}', ?4, ?5, NULL, '[]', 'fixture', ?6)",
                rusqlite::params![PROJECT, task, seq, provider, model, at],
            )
            .expect("seed route explanation");
        };
        insert_route("task-beta", 1, "alpha-prov", "model-a", T + 10);
        // task-beta changes model inside the primary window; its earlier event
        // was recorded while it was attributed to model-a.
        insert_route("task-beta", 2, "alpha-prov", "model-c", T + 120);
        insert_route("task-alpha", 1, "alpha-prov", "model-a", T + 15);
        insert_route("task-beta2", 1, "alpha-prov", "model-a", T + 30);
        insert_route("task-beta3", 1, "alpha-prov", "model-a", T + 40);
        insert_route("task-gamma", 1, "alpha-prov", "model-a", T + 120);
        // task-delta has an explanation and a failover decision at the same
        // timestamp: the failover decision wins the attribution.
        insert_route("task-delta", 1, "alpha-prov", "model-a", T + 130);
    }
    let failover = |db: &mut Database,
                    project: &str,
                    task: &str,
                    at: i64,
                    provider: Option<&str>,
                    model: Option<&str>| {
        clock.at(at);
        db.record_failover_decision(
            FailoverDecisionDraft {
                project_id: project,
                task_id: task,
                failure_class: FailureClass::Quota,
                route_mode: RouteMode::Balanced,
                policy: ProjectPolicy::Standard,
                selected_provider: provider,
                selected_model: model,
                selected_effort: None,
                threshold_stage: ThresholdStage::Exhausted,
                paid_fallback_authorized: false,
                paid_fallback_billed: false,
                exclusions: &[],
                note: "fixture failover",
            },
            &clock,
            &empty,
        )
        .expect("failover decision");
    };
    failover(
        &mut db,
        PROJECT,
        "task-alpha",
        T + 150,
        Some("beta-prov"),
        Some("model-b"),
    );
    failover(
        &mut db,
        PROJECT,
        "task-delta",
        T + 130,
        Some("beta-prov"),
        Some("model-b"),
    );
    failover(&mut db, PROJECT, "task-epsilon", T + 140, None, None);
    failover(
        &mut db,
        OTHER,
        "foreign-task",
        T + 145,
        Some("foreign-prov"),
        Some("model-foreign"),
    );

    let request = |filters: Vec<AnalyticsFilter>| AnalyticsRequest {
        project_id: PROJECT.to_string(),
        captured_at: T + 300,
        window: AnalyticsWindow {
            start_at: T + 100,
            end_at: T + 200,
        },
        comparison: Some(AnalyticsWindow {
            start_at: T,
            end_at: T + 100,
        }),
        filters,
    };
    let rows = || -> i64 {
        rusqlite::Connection::open(&db_path)
            .expect("open count")
            .query_row(
                "SELECT (SELECT COUNT(*) FROM events) + (SELECT COUNT(*) FROM audit_log)
                        + (SELECT COUNT(*) FROM route_selection_explanations)
                        + (SELECT COUNT(*) FROM failover_decisions)",
                [],
                |row| row.get(0),
            )
            .expect("count rows")
    };
    let rows_before = rows();
    let unfiltered = db
        .project_analytics_read_model(&request(Vec::new()))
        .expect("model");
    assert_eq!(rows(), rows_before, "read writes no row");
    assert_eq!(unfiltered.contract_version, 9);
    assert_eq!(unfiltered.validate(), Ok(()));

    // Hand-computed: primary events are three task_created (gamma, delta,
    // epsilon) and three failover_decision_recorded (alpha, delta, epsilon) =
    // 6; comparison events are four task_created rows (beta, alpha, beta2,
    // beta3) = 4. The foreign project never contributes.
    assert_eq!(
        metric_of(&unfiltered, Category::Overview, Id::Records),
        Some((calculated(6), calculated(4)))
    );
    assert_eq!(
        breakdown_of(&unfiltered, Category::Models),
        vec![
            ("model-a", Some(3)),
            ("model-b", Some(2)),
            ("model-c", Some(1)),
        ]
    );
    assert_eq!(
        breakdown_of(&unfiltered, Category::Providers),
        vec![("alpha-prov", Some(4)), ("beta-prov", Some(2))]
    );
    let text = serde_json::to_string(&unfiltered).expect("json");
    assert!(
        !text.contains("foreign-task")
            && !text.contains("foreign-prov")
            && !text.contains("model-foreign")
    );

    let filter = |dimension: AnalyticsFilterDimension, value: &str| AnalyticsFilter {
        dimension,
        value: value.to_string(),
    };
    // Model filter at the primary end excludes task-beta (it changed to
    // model-c at T+120) even though its earlier event was recorded under
    // model-a: comparison counts only the selected task set's earlier events
    // (beta2 and beta3 = 2, not 3).
    let model_a = db
        .project_analytics_read_model(&request(vec![filter(
            AnalyticsFilterDimension::Model,
            "model-a",
        )]))
        .expect("model-a");
    assert_eq!(
        metric_of(&model_a, Category::Overview, Id::Records),
        Some((calculated(1), calculated(2)))
    );
    assert_eq!(
        breakdown_of(&model_a, Category::Tasks),
        vec![("task-gamma", Some(1))]
    );
    assert_eq!(
        breakdown_of(&model_a, Category::Models),
        vec![("model-a", Some(3))]
    );
    assert_eq!(
        breakdown_of(&model_a, Category::Providers),
        vec![("alpha-prov", Some(3))]
    );

    // Provider filter keeps task-beta (its provider stays alpha-prov) but not
    // task-alpha (it moved to beta-prov): three earlier events and one
    // primary event, models model-a 3 and model-c 1.
    let provider = db
        .project_analytics_read_model(&request(vec![filter(
            AnalyticsFilterDimension::Provider,
            "alpha-prov",
        )]))
        .expect("provider");
    assert_eq!(
        metric_of(&provider, Category::Overview, Id::Records),
        Some((calculated(1), calculated(3)))
    );
    assert_eq!(
        breakdown_of(&provider, Category::Models),
        vec![("model-a", Some(3)), ("model-c", Some(1))]
    );

    // Task filter: one task, its primary count is 0 and its comparison count
    // is its earlier event; the model breakdown still reports its primary-end
    // attribution (model-c).
    let task_beta = db
        .project_analytics_read_model(&request(vec![filter(
            AnalyticsFilterDimension::Task,
            "task-beta",
        )]))
        .expect("task-beta");
    assert_eq!(
        metric_of(&task_beta, Category::Overview, Id::Records),
        Some((calculated(0), calculated(1)))
    );
    assert!(breakdown_of(&task_beta, Category::Tasks).is_empty());
    assert_eq!(
        breakdown_of(&task_beta, Category::Models),
        vec![("model-c", Some(1))]
    );

    // model-b: task-alpha (failover at T+150) and task-delta (failover wins
    // the equal-timestamp tie at T+130); primary 3, comparison 1.
    let model_b = db
        .project_analytics_read_model(&request(vec![filter(
            AnalyticsFilterDimension::Model,
            "model-b",
        )]))
        .expect("model-b");
    assert_eq!(
        metric_of(&model_b, Category::Overview, Id::Records),
        Some((calculated(3), calculated(1)))
    );
    assert_eq!(
        breakdown_of(&model_b, Category::Tasks),
        vec![("task-alpha", Some(1)), ("task-delta", Some(2))]
    );
    assert_eq!(
        breakdown_of(&model_b, Category::Providers),
        vec![("beta-prov", Some(2))]
    );

    // Several rows are alternatives: model=model-a or task=task-beta selects
    // both sets and counts their earlier events together (3).
    let combined = db
        .project_analytics_read_model(&request(vec![
            filter(AnalyticsFilterDimension::Model, "model-a"),
            filter(AnalyticsFilterDimension::Task, "task-beta"),
        ]))
        .expect("combined");
    assert_eq!(
        metric_of(&combined, Category::Overview, Id::Records),
        Some((calculated(1), calculated(3)))
    );
    assert_eq!(
        breakdown_of(&combined, Category::Models),
        vec![("model-a", Some(3)), ("model-c", Some(1))]
    );

    // An unmatched status filter selects no task and writes no breakdown row.
    let completed = db
        .project_analytics_read_model(&request(vec![filter(
            AnalyticsFilterDimension::TaskStatus,
            "completed",
        )]))
        .expect("completed");
    assert!(breakdown_of(&completed, Category::Tasks).is_empty());
    assert!(breakdown_of(&completed, Category::Models).is_empty());

    // Refusals fail closed: unsupported dimensions and malformed values.
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request(vec![filter(
            AnalyticsFilterDimension::Agent,
            "agent-a",
        )]))),
        "telemetry_analytics_filter"
    );
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request(vec![filter(
            AnalyticsFilterDimension::Model,
            "vendor/model",
        )]))),
        "telemetry_analytics_filter"
    );
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request(vec![
            filter(AnalyticsFilterDimension::Task, "task-beta"),
            filter(AnalyticsFilterDimension::Model, "model-a"),
        ]))),
        "telemetry_analytics"
    );

    // A malformed stored route row fails closed with no partial model.
    let conn = rusqlite::Connection::open(&db_path).expect("open tamper");
    conn.execute(
        "UPDATE route_selection_explanations SET selected_model = 'bad model!'
         WHERE task_id = 'task-beta2'",
        [],
    )
    .expect("tamper model");
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request(Vec::new()))),
        "telemetry_payload"
    );
    conn.execute(
        "UPDATE route_selection_explanations SET selected_model = 'model-a',
             recorded_at = -1 WHERE task_id = 'task-beta2'",
        [],
    )
    .expect("tamper timestamp");
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request(Vec::new()))),
        "telemetry_payload"
    );
    conn.execute(
        "UPDATE route_selection_explanations SET selected_model = 'model-a',
             recorded_at = ?1 WHERE task_id = 'task-beta2'",
        [T + 30],
    )
    .expect("restore route row");
    assert!(
        db.project_analytics_read_model(&request(Vec::new()))
            .is_ok()
    );
    // A malformed failover row fails the unfiltered and a filtered request
    // over the tampered task alike, with no partial model.
    conn.execute(
        "UPDATE failover_decisions SET selected_provider = 'bad provider!'
         WHERE task_id = 'task-alpha'",
        [],
    )
    .expect("tamper failover provider");
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request(Vec::new()))),
        "telemetry_payload"
    );
    assert_eq!(
        storage_label(db.project_analytics_read_model(&request(vec![filter(
            AnalyticsFilterDimension::Task,
            "task-alpha",
        )]))),
        "telemetry_payload"
    );
}

#[test]
fn usage_report_counts_active_compression_signals_and_applying_markers_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = StepClock::new(T);
    let empty = Redactor::empty();
    let mut db = open_db(&dir.path().join("signals.sqlite"), &clock);
    db.create_task(PROJECT, "task-1", &clock, &empty)
        .expect("task-1");
    db.create_task(PROJECT, "task-2", &clock, &empty)
        .expect("task-2");
    db.create_task(OTHER, "task-3", &clock, &empty)
        .expect("task-3");
    let signals = |db: &Database, task: &str| {
        db.task_usage_report(PROJECT, task)
            .expect("report")
            .compression_signals
    };
    assert_eq!(
        signals(&db, "task-1"),
        impkeeper_core::telemetry::LabelledCount::calculated(0)
    );

    // One active signal and one cleared signal: only the active one counts and
    // it counts for every task of the project.
    fn signal<'a>(task: &'a str, model: &'a str, action: &'a str) -> CompressionSignalDraft<'a> {
        CompressionSignalDraft {
            project_id: PROJECT,
            task_id: task,
            model,
            action,
            actor: "host",
        }
    }
    db.report_compression_incompatibility(signal("task-1", "model-a", "run_tests"), &clock, &empty)
        .expect("active signal");
    db.report_compression_incompatibility(signal("task-1", "model-a", "read_file"), &clock, &empty)
        .expect("cleared signal");
    db.clear_compression_signal(PROJECT, "model-a", "read_file", "owner", &clock, &empty)
        .expect("clear signal");
    assert_eq!(signals(&db, "task-1").value, Some(1));
    assert_eq!(signals(&db, "task-2").value, Some(1));
    assert_eq!(
        db.task_usage_report(OTHER, "task-3")
            .expect("other report")
            .compression_signals
            .value,
        Some(0)
    );

    // Task saturation: the refused report stores the task marker, which
    // applies to that task only; project signals still count for both tasks.
    for index in 1..MAX_COMPRESSION_SIGNALS_PER_TASK {
        db.report_compression_incompatibility(
            signal("task-1", "model-a", &format!("action-{index}")),
            &clock,
            &empty,
        )
        .expect("task signal");
    }
    assert!(
        db.report_compression_incompatibility(
            signal("task-1", "model-a", "one-more"),
            &clock,
            &empty,
        )
        .is_err()
    );
    assert_eq!(
        signals(&db, "task-1").value,
        Some(u64::from(MAX_COMPRESSION_SIGNALS_PER_TASK) + 1)
    );
    assert_eq!(
        signals(&db, "task-2").value,
        Some(u64::from(MAX_COMPRESSION_SIGNALS_PER_TASK))
    );
    db.clear_compression_saturation(PROJECT, Some("task-1"), "owner", &clock, &empty)
        .expect("clear task marker");
    assert_eq!(
        signals(&db, "task-1").value,
        Some(u64::from(MAX_COMPRESSION_SIGNALS_PER_TASK))
    );

    // Project saturation: fill the project to its active-signal bound, then a
    // refused report stores the project marker, which counts for every task.
    let mut index = MAX_COMPRESSION_SIGNALS_PER_TASK;
    let mut task_index = 2;
    while index < MAX_ACTIVE_COMPRESSION_SIGNALS {
        let task = format!("fill-{task_index}");
        db.create_task(PROJECT, &task, &clock, &empty)
            .expect("fill task");
        for slot in 0..MAX_COMPRESSION_SIGNALS_PER_TASK {
            let action = format!("fill-{index}-{slot}");
            db.report_compression_incompatibility(
                CompressionSignalDraft {
                    project_id: PROJECT,
                    task_id: &task,
                    model: "model-b",
                    action: &action,
                    actor: "host",
                },
                &clock,
                &empty,
            )
            .expect("project signal");
            index += 1;
        }
        task_index += 1;
    }
    assert!(
        db.report_compression_incompatibility(
            signal("task-2", "model-b", "over-bound"),
            &clock,
            &empty,
        )
        .is_err()
    );
    assert_eq!(
        signals(&db, "task-2").value,
        Some(u64::from(MAX_ACTIVE_COMPRESSION_SIGNALS) + 1)
    );
    assert_eq!(
        db.task_usage_report(OTHER, "task-3")
            .expect("other report")
            .compression_signals
            .value,
        Some(0)
    );
    db.clear_compression_saturation(PROJECT, None, "owner", &clock, &empty)
        .expect("clear project marker");
    assert_eq!(
        signals(&db, "task-2").value,
        Some(u64::from(MAX_ACTIVE_COMPRESSION_SIGNALS))
    );
}

fn flag_value(report: &UsageReport, name: &str) -> u64 {
    report
        .missing_evidence
        .iter()
        .find(|row| row.flag == name)
        .unwrap_or_else(|| panic!("missing evidence flag {name}"))
        .count
        .value
        .expect("calculated flag count")
}

/// Beta D4: a fixture task across the WP03-09 boundaries with a tool/effect
/// path, a handover, a failed attempt and a retry recovery. Asserts trace and
/// report linkage from request evidence to effect and recovery, missing
/// evidence flags with positive and negative controls, the retry partition
/// without double counting, separate usage labels, read-only reads, project
/// isolation, canary absence and tampered-row refusal.
#[test]
fn trace_evidence_flags_retry_reconciliation_and_labels_are_derived_read_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("trace-evidence.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    let canary_redactor = Redactor::new([CANARY]).expect("canary redactor");

    // t0: queued task with the initial attempt.
    clock.at(T);
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create task");

    // t1: claim attempt 1 (WP05 execution boundary).
    clock.at(T + 10);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed task");
    assert_eq!(claim.task.attempt, 1);

    // t2: WP04 tool dispatch and a failed step outcome.
    clock.at(T + 20);
    for (kind, fingerprint, step) in [
        (StepKind::ToolCall, "fp-tool-1", 1),
        (StepKind::Failure, "fp-fail-1", 2),
    ] {
        let fence = DelegationFence::from_claim(&claim).expect("fence");
        let result = db
            .record_step_outcome(
                StepOutcomeInput {
                    fence,
                    kind,
                    fingerprint,
                    step,
                },
                &clock,
                &empty,
            )
            .expect("step outcome");
        assert!(result.stop.is_none());
    }

    // t3: two effects; effect-a is confirmed, effect-b stays without a result.
    clock.at(T + 30);
    let payload = json!({"target": "fixture-tool", "argument": "value"});
    for (idem_key, effect_id) in [("effect-a", "effect-a"), ("effect-b", "effect-b")] {
        db.prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key,
                effect_id,
                payload: &payload,
            },
            &clock,
            &empty,
        )
        .expect("prepare effect");
        db.mark_dispatched(idem_key, &clock, &empty)
            .expect("dispatch effect");
    }
    db.confirm_effect("effect-a", &json!({"status": "ok"}), &clock, &empty)
        .expect("confirm effect a");

    // t4: WP03/WP06 provider-reported token evidence and an unknown record.
    clock.at(T + 32);
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(1_000),
                output_tokens: Some(100),
                reasoning_tokens: Some(20),
                cache_read_tokens: Some(200),
                cache_write_tokens: Some(50),
                uncached_tokens: None,
            },
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(7_500),
            pricing: Some(eur_pricing()),
            note: Some("fixture provider report"),
        },
        &clock,
        &empty,
    )
    .expect("provider evidence");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::Unknown,
            tokens: TelemetryTokens::default(),
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("unknown evidence");
    // A canary in a note fails closed with the canary redactor and writes no
    // event; the stored bytes and the export stay canary-free.
    let canary_label = storage_label(db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(10),
                output_tokens: Some(1),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(7),
            pricing: Some(eur_pricing()),
            note: Some(CANARY),
        },
        &clock,
        &canary_redactor,
    ));
    assert_eq!(canary_label, "telemetry_redaction");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::Measured,
            tokens: TelemetryTokens {
                input_tokens: Some(100),
                output_tokens: Some(20),
                cache_read_tokens: Some(10),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::Measured,
            cost_micros: Some(5),
            pricing: Some(usd_pricing()),
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("measured evidence");

    // t4b: WP07 cache observation and WP06 failover decision boundary rows.
    clock.at(T + 35);
    let prefix = "a".repeat(64);
    db.record_cache_observation(
        CacheObservationDraft {
            project_id: PROJECT,
            task_id: TASK,
            actor: "owner",
            prefix_sha256: &prefix,
            measurement: CacheMeasurementInput {
                reported: Some(ProviderCacheReport {
                    cache_read_tokens: 60,
                    cache_write_tokens: 20,
                    uncached_input_tokens: 20,
                }),
                estimated_input_tokens: None,
            },
        },
        &clock,
        &empty,
    )
    .expect("cache observation");
    db.record_failover_decision(
        FailoverDecisionDraft {
            project_id: PROJECT,
            task_id: TASK,
            failure_class: FailureClass::Quota,
            route_mode: RouteMode::Balanced,
            policy: ProjectPolicy::Standard,
            selected_provider: Some("anthropic"),
            selected_model: Some("claude-fixture"),
            selected_effort: Some("medium"),
            threshold_stage: ThresholdStage::Exhausted,
            paid_fallback_authorized: false,
            paid_fallback_billed: false,
            exclusions: &[],
            note: "fixture failover",
        },
        &clock,
        &empty,
    )
    .expect("failover decision");

    // t5: pause, checkpoint, context snapshot and handover (WP05 recovery).
    clock.at(T + 40);
    db.pause_task(
        PROJECT,
        TASK,
        db.get_task(PROJECT, TASK).expect("task").version,
        &clock,
        &empty,
    )
    .expect("pause");
    clock.at(T + 50);
    let entries = [ContextEntryDraft {
        kind: "instructions",
        content: "fixture context entry",
    }];
    db.record_context_snapshot(
        ContextSnapshotDraft {
            project_id: PROJECT,
            task_id: TASK,
            entries: &entries,
            loss_notes: &[],
        },
        &clock,
        &empty,
    )
    .expect("context snapshot");
    db.save_checkpoint(
        PROJECT,
        TASK,
        2,
        &json!({"goal": "fixture task", "next_step": "finish"}),
        &clock,
        &empty,
    )
    .expect("checkpoint");
    clock.at(T + 60);
    let handover = db
        .handover_task(
            HandoverDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: db.get_task(PROJECT, TASK).expect("task").version,
                kind: "provider_change",
                source_provider: "openai",
                source_model: "source-model",
                target_provider: "anthropic",
                target_model: "target-model",
                source_session: "host-session-a",
                target_session: "host-session-b",
                checkpoint_version: 1,
                context_version: 1,
                target_context_tokens: Some(8192),
                actor: "owner",
                note: "fixture handover",
            },
            &clock,
            &empty,
        )
        .expect("handover");
    assert_eq!(handover.attempt.attempt_number, 2);

    // t6: claim attempt 2 and record one tool call.
    clock.at(T + 70);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed task");
    assert_eq!(claim.task.attempt, 2);
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.record_step_outcome(
        StepOutcomeInput {
            fence,
            kind: StepKind::ToolCall,
            fingerprint: "fp-tool-2",
            step: 1,
        },
        &clock,
        &empty,
    )
    .expect("step outcome 2");

    // Mid-run report: attempt 2 is open, the task has no terminal outcome yet
    // and effect-b has no recorded result.
    let mid_task_before = db.get_task(PROJECT, TASK).expect("task before");
    let mid_events_before = match db.replay(PROJECT, TASK, None).expect("replay before") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let running = db.task_usage_report(PROJECT, TASK).expect("running report");
    let trace = db.task_trace(PROJECT, TASK, 256).expect("trace");
    assert_eq!(
        db.get_task(PROJECT, TASK).expect("task after"),
        mid_task_before
    );
    let mid_events_after = match db.replay(PROJECT, TASK, None).expect("replay after") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert_eq!(mid_events_after, mid_events_before);
    assert_eq!(flag_value(&running, "attempt_without_close"), 1);
    assert_eq!(flag_value(&running, "attempt_without_step_outcome"), 0);
    assert_eq!(flag_value(&running, "effect_without_result"), 1);
    assert_eq!(flag_value(&running, "handover_attempt_without_record"), 0);
    assert_eq!(flag_value(&running, "handover_record_without_attempt"), 0);
    assert_eq!(flag_value(&running, "task_without_terminal_outcome"), 1);

    // Request -> effect -> recovery linkage in the trace.
    let cost_entries: Vec<_> = trace
        .entries
        .iter()
        .filter(|entry| entry.kind == "cost_evidence_recorded")
        .collect();
    assert_eq!(cost_entries.len(), 3);
    assert!(cost_entries.iter().all(|entry| {
        entry.correlation.attempt == Some(1)
            && entry.correlation.project_id == PROJECT
            && entry.correlation.task_id == TASK
            && entry.label == TelemetryLabel::Measured
    }));
    let confirmed = trace
        .entries
        .iter()
        .find(|entry| entry.kind == "effect_confirmed")
        .expect("effect confirmed entry");
    assert_eq!(confirmed.correlation.attempt, Some(1));
    let tool = trace
        .entries
        .iter()
        .find(|entry| entry.correlation.tool.as_deref() == Some("fp-tool-1"))
        .expect("tool entry");
    assert_eq!(tool.correlation.attempt, Some(1));
    assert!(trace.entries.iter().any(|entry| {
        entry.kind == "task_handover_recorded"
            && entry.correlation.session.as_deref() == Some("host-session-b")
    }));
    let attempt_two = trace
        .entries
        .iter()
        .find(|entry| entry.source_ref == "attempt:2:opened")
        .expect("attempt 2 opened entry");
    assert_eq!(attempt_two.correlation.attempt, Some(2));

    // Retry reconciliation mid-run: one initial and one handover attempt.
    assert_eq!(running.attempts.value, Some(2));
    assert_eq!(running.retry_reconciliation.attempts.value, Some(2));
    assert_eq!(running.retry_reconciliation.initial_attempts.value, Some(1));
    assert_eq!(running.retry_reconciliation.retry_attempts.value, Some(0));
    assert_eq!(running.retry_reconciliation.restart_attempts.value, Some(0));
    assert_eq!(
        running.retry_reconciliation.handover_attempts.value,
        Some(1)
    );
    assert_eq!(running.retry_reconciliation.handover_records.value, Some(1));
    assert_eq!(
        running.retry_reconciliation.failover_decisions.value,
        Some(1)
    );
    assert_eq!(running.retry_reconciliation.failure_outcomes.value, Some(1));
    assert_eq!(running.cache_hit_rate_percent.value, Some(75));

    // Usage labels stay separate: measured, provider-reported and unknown rows
    // exist side by side; unknown carries no sums and no cost bucket.
    let token_row = |label: TelemetryLabel| {
        running
            .token_totals
            .iter()
            .find(|row| row.label == label)
            .expect("token row")
    };
    assert_eq!(token_row(TelemetryLabel::ProviderReported).records, 1);
    assert_eq!(
        token_row(TelemetryLabel::ProviderReported).input_tokens,
        Some(1_000)
    );
    assert_eq!(token_row(TelemetryLabel::Unknown).records, 1);
    assert!(token_row(TelemetryLabel::Unknown).input_tokens.is_none());
    assert_eq!(token_row(TelemetryLabel::Measured).records, 1);
    assert_eq!(token_row(TelemetryLabel::Measured).input_tokens, Some(100));
    assert_eq!(
        running
            .cost
            .records_by_label
            .iter()
            .find(|row| row.label == TelemetryLabel::ProviderReported)
            .map(|row| row.records),
        Some(1)
    );
    assert_eq!(
        running
            .cost
            .records_by_label
            .iter()
            .find(|row| row.label == TelemetryLabel::Unknown)
            .map(|row| row.records),
        Some(1)
    );
    assert_eq!(running.cost.buckets.len(), 2);
    assert!(
        running
            .cost
            .buckets
            .iter()
            .all(|bucket| bucket.label != TelemetryLabel::Unknown)
    );

    // t7: fail attempt 2 and retry (recovery path), attempt 3 mode retry.
    clock.at(T + 80);
    db.finish_task(
        PROJECT,
        TASK,
        claim.task.version,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: claim.lease.lease_epoch,
        },
        FinishOutcome::Failed {
            reason: "fixture_failure",
        },
        &clock,
        &empty,
    )
    .expect("finish failed");
    clock.at(T + 90);
    let retried = db
        .retry_task(
            PROJECT,
            TASK,
            db.get_task(PROJECT, TASK).expect("task").version,
            None,
            &clock,
            &empty,
        )
        .expect("retry task");
    assert_eq!(retried.attempt, 3);
    let after_retry = db.task_usage_report(PROJECT, TASK).expect("retry report");
    assert_eq!(after_retry.attempts.value, Some(3));
    assert_eq!(after_retry.retries.value, Some(1));
    assert_eq!(after_retry.restarts.value, Some(0));
    assert_eq!(after_retry.retry_reconciliation.attempts.value, Some(3));
    assert_eq!(
        after_retry.retry_reconciliation.initial_attempts.value,
        Some(1)
    );
    assert_eq!(
        after_retry.retry_reconciliation.retry_attempts.value,
        Some(1)
    );
    assert_eq!(
        after_retry.retry_reconciliation.restart_attempts.value,
        Some(0)
    );
    assert_eq!(
        after_retry.retry_reconciliation.handover_attempts.value,
        Some(1)
    );
    assert_eq!(flag_value(&after_retry, "attempt_without_close"), 1);
    assert_eq!(flag_value(&after_retry, "attempt_without_step_outcome"), 1);
    assert_eq!(flag_value(&after_retry, "task_without_terminal_outcome"), 1);

    // t8: claim attempt 3 and complete the task.
    clock.at(T + 100);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed task");
    assert_eq!(claim.task.attempt, 3);
    clock.at(T + 110);
    db.finish_task(
        PROJECT,
        TASK,
        claim.task.version,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: claim.lease.lease_epoch,
        },
        FinishOutcome::Completed,
        &clock,
        &empty,
    )
    .expect("finish completed");

    let task_before = db.get_task(PROJECT, TASK).expect("task before final reads");
    let events_before = match db.replay(PROJECT, TASK, None).expect("replay before") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    let report = db.task_usage_report(PROJECT, TASK).expect("final report");
    assert_eq!(report.contract_version, 9);
    assert_eq!(report.task_outcome.label, TelemetryLabel::Measured);
    assert_eq!(report.task_outcome.value.as_deref(), Some("completed"));
    assert_eq!(report.attempts.value, Some(3));
    assert_eq!(report.retries.value, Some(1));
    assert_eq!(report.restarts.value, Some(0));
    assert_eq!(report.retry_reconciliation.attempts.value, Some(3));
    assert_eq!(report.retry_reconciliation.initial_attempts.value, Some(1));
    assert_eq!(report.retry_reconciliation.retry_attempts.value, Some(1));
    assert_eq!(report.retry_reconciliation.restart_attempts.value, Some(0));
    assert_eq!(report.retry_reconciliation.handover_attempts.value, Some(1));
    assert_eq!(report.retry_reconciliation.handover_records.value, Some(1));
    assert_eq!(
        report.retry_reconciliation.failover_decisions.value,
        Some(1)
    );
    assert_eq!(report.retry_reconciliation.failure_outcomes.value, Some(1));
    assert_eq!(
        report.retry_reconciliation.restart_recoveries.value,
        Some(0)
    );
    assert_eq!(
        report.retry_reconciliation.retrying_transitions.value,
        Some(0)
    );
    assert_eq!(flag_value(&report, "attempt_without_close"), 0);
    assert_eq!(flag_value(&report, "attempt_without_step_outcome"), 1);
    assert_eq!(flag_value(&report, "effect_without_result"), 1);
    assert_eq!(flag_value(&report, "handover_attempt_without_record"), 0);
    assert_eq!(flag_value(&report, "handover_record_without_attempt"), 0);
    assert_eq!(flag_value(&report, "task_without_terminal_outcome"), 0);
    assert_eq!(report.confirmed_effects.value, Some(1));
    assert!(
        report
            .missing_evidence
            .iter()
            .all(|row| row.count.label == TelemetryLabel::Calculated && row.count.value.is_some())
    );
    let final_trace = db.task_trace(PROJECT, TASK, 256).expect("final trace");
    assert!(
        final_trace
            .entries
            .iter()
            .any(|entry| entry.source_ref == "attempt:3:opened")
    );
    assert!(final_trace.entries.iter().any(|entry| {
        entry.kind == "task_status_changed" && entry.correlation.phase == TracePhase::Terminal
    }));

    // Reads are read-only: task row, replayed events and stored bytes unchanged.
    let export = db
        .export_task_telemetry(PROJECT, TASK, 256, &canary_redactor)
        .expect("export");
    let serialized = serde_json::to_string(&export).expect("serialize export");
    assert!(!serialized.contains('\n'));
    assert!(!serialized.contains(CANARY));
    let task_after = db.get_task(PROJECT, TASK).expect("task after");
    let events_after = match db.replay(PROJECT, TASK, None).expect("replay after") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    };
    assert_eq!(task_before, task_after);
    assert_eq!(events_before, events_after);
    assert!(canary_absent_from_db(&db_path, CANARY));

    // Project isolation: another project's evidence never contributes.
    db.create_task(OTHER, "other-task", &clock, &empty)
        .expect("create other");
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: OTHER,
            task_id: "other-task",
            token_label: TelemetryLabel::Measured,
            tokens: TelemetryTokens {
                input_tokens: Some(9_999),
                output_tokens: Some(1),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                ..Default::default()
            },
            cost_label: TelemetryLabel::Measured,
            cost_micros: Some(9_999),
            pricing: Some(usd_pricing()),
            note: None,
        },
        &clock,
        &empty,
    )
    .expect("other evidence");
    let isolated = db
        .task_usage_report(PROJECT, TASK)
        .expect("isolated report");
    assert_eq!(isolated, report);
    assert_eq!(
        storage_label(db.task_usage_report(OTHER, TASK)),
        "project_mismatch"
    );

    // Tampering with a stored row fails closed without a partial report.
    let connection = rusqlite::Connection::open(&db_path).expect("second connection");
    connection
        .execute("PRAGMA ignore_check_constraints = ON", [])
        .expect("ignore checks");
    connection
        .execute(
            "UPDATE task_attempts SET mode = 'bogus' WHERE project_id = ?1 AND task_id = ?2
             AND attempt_number = 3",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper attempt mode");
    assert_eq!(
        storage_label(db.task_usage_report(PROJECT, TASK)),
        "telemetry_payload"
    );
}

/// Opens a fixture task paused after attempt 1 with one context snapshot,
/// checkpoint and bounded handover (attempt 2, mode `handover`).
fn build_handover_fixture(dir: &tempfile::TempDir, name: &str) -> (PathBuf, Database) {
    let db_path = dir.path().join(name);
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    clock.at(T);
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create task");
    clock.at(T + 10);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed task");
    assert_eq!(claim.task.attempt, 1);
    clock.at(T + 20);
    db.pause_task(
        PROJECT,
        TASK,
        db.get_task(PROJECT, TASK).expect("task").version,
        &clock,
        &empty,
    )
    .expect("pause");
    clock.at(T + 30);
    let entries = [ContextEntryDraft {
        kind: "instructions",
        content: "fixture context entry",
    }];
    db.record_context_snapshot(
        ContextSnapshotDraft {
            project_id: PROJECT,
            task_id: TASK,
            entries: &entries,
            loss_notes: &[],
        },
        &clock,
        &empty,
    )
    .expect("context snapshot");
    db.save_checkpoint(
        PROJECT,
        TASK,
        2,
        &json!({"goal": "fixture task", "next_step": "finish"}),
        &clock,
        &empty,
    )
    .expect("checkpoint");
    clock.at(T + 40);
    let handover = db
        .handover_task(
            HandoverDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: db.get_task(PROJECT, TASK).expect("task").version,
                kind: "provider_change",
                source_provider: "openai",
                source_model: "source-model",
                target_provider: "anthropic",
                target_model: "target-model",
                source_session: "host-session-a",
                target_session: "host-session-b",
                checkpoint_version: 1,
                context_version: 1,
                target_context_tokens: Some(8192),
                actor: "owner",
                note: "fixture handover",
            },
            &clock,
            &empty,
        )
        .expect("handover");
    assert_eq!(handover.attempt.attempt_number, 2);
    (db_path, db)
}

/// Beta D4: deterministic triggers for `retrying_transitions`,
/// `restart_recoveries` and the two handover flags, each with a zero control.
/// `retry_later` writes the `retrying` transition; no writer emits
/// `restart_recovery_recorded` today, so one retained event row is inserted
/// directly; the handover flags are triggered by a controlled handover
/// record/attempt mismatch in both directions.
#[test]
fn trace_evidence_retrying_restart_and_handover_mismatch_triggers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let empty = Redactor::empty();

    // retry_later transition and a directly inserted restart recovery event.
    let retry_path = dir.path().join("retrying.sqlite");
    let retry_clock = StepClock::new(T);
    let mut retry_db = open_db(&retry_path, &retry_clock);
    retry_clock.at(T);
    retry_db
        .create_task(PROJECT, TASK, &retry_clock, &empty)
        .expect("create task");
    retry_clock.at(T + 10);
    retry_db
        .claim_next_task(PROJECT, "worker-1", 3600, &retry_clock, &empty)
        .expect("claim")
        .expect("claimed task");
    let control = retry_db
        .task_usage_report(PROJECT, TASK)
        .expect("control report");
    assert_eq!(
        control.retry_reconciliation.retrying_transitions.value,
        Some(0)
    );
    assert_eq!(
        control.retry_reconciliation.restart_recoveries.value,
        Some(0)
    );
    retry_clock.at(T + 20);
    let version = retry_db.get_task(PROJECT, TASK).expect("task").version;
    let delayed = retry_db
        .retry_later(PROJECT, TASK, version, Some(T + 60), &retry_clock, &empty)
        .expect("retry later");
    assert_eq!(delayed.status.as_str(), "retrying");
    let retrying_report = retry_db
        .task_usage_report(PROJECT, TASK)
        .expect("retrying report");
    assert_eq!(
        retrying_report
            .retry_reconciliation
            .retrying_transitions
            .value,
        Some(1)
    );
    assert_eq!(
        retrying_report
            .retry_reconciliation
            .restart_recoveries
            .value,
        Some(0)
    );
    assert_eq!(flag_value(&retrying_report, "attempt_without_close"), 1);

    let connection = rusqlite::Connection::open(&retry_path).expect("second connection");
    connection
        .execute(
            "INSERT INTO events
                (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
             VALUES (?1, ?2, 'restart_recovery_recorded', ?3, 1, ?4, 1)",
            rusqlite::params![
                PROJECT,
                TASK,
                json!({"project_id": PROJECT, "task_id": TASK}).to_string(),
                T + 30
            ],
        )
        .expect("insert restart recovery event");
    drop(connection);
    let restart_report = retry_db
        .task_usage_report(PROJECT, TASK)
        .expect("restart recovery report");
    assert_eq!(
        restart_report.retry_reconciliation.restart_recoveries.value,
        Some(1)
    );
    assert_eq!(
        restart_report
            .retry_reconciliation
            .retrying_transitions
            .value,
        Some(1)
    );
    let trace = retry_db.task_trace(PROJECT, TASK, 256).expect("trace");
    assert!(
        trace
            .entries
            .iter()
            .any(|entry| entry.kind == "restart_recovery_recorded")
    );

    // Handover attempt without a handover record.
    let (record_path, record_db) = build_handover_fixture(&dir, "handover-record-missing.sqlite");
    let control = record_db
        .task_usage_report(PROJECT, TASK)
        .expect("handover control report");
    assert_eq!(flag_value(&control, "handover_attempt_without_record"), 0);
    assert_eq!(flag_value(&control, "handover_record_without_attempt"), 0);
    let connection = rusqlite::Connection::open(&record_path).expect("second connection");
    connection
        .execute(
            "DELETE FROM task_handovers WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("delete handover record");
    drop(connection);
    let record_missing = record_db
        .task_usage_report(PROJECT, TASK)
        .expect("record-missing report");
    assert_eq!(
        record_missing.retry_reconciliation.handover_attempts.value,
        Some(1)
    );
    assert_eq!(
        record_missing.retry_reconciliation.handover_records.value,
        Some(0)
    );
    assert_eq!(
        flag_value(&record_missing, "handover_attempt_without_record"),
        1
    );
    assert_eq!(
        flag_value(&record_missing, "handover_record_without_attempt"),
        0
    );

    // Handover record without a handover attempt.
    let (attempt_path, attempt_db) =
        build_handover_fixture(&dir, "handover-attempt-missing.sqlite");
    let connection = rusqlite::Connection::open(&attempt_path).expect("second connection");
    connection
        .execute(
            "DELETE FROM task_attempts
             WHERE project_id = ?1 AND task_id = ?2 AND mode = 'handover'",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("delete handover attempt");
    drop(connection);
    let attempt_missing = attempt_db
        .task_usage_report(PROJECT, TASK)
        .expect("attempt-missing report");
    assert_eq!(
        attempt_missing.retry_reconciliation.handover_attempts.value,
        Some(0)
    );
    assert_eq!(
        attempt_missing.retry_reconciliation.handover_records.value,
        Some(1)
    );
    assert_eq!(
        flag_value(&attempt_missing, "handover_attempt_without_record"),
        0
    );
    assert_eq!(
        flag_value(&attempt_missing, "handover_record_without_attempt"),
        1
    );
}

// ---- D7: bounded non-event retention and opt-in schedule ----

const PREFIX64: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn tu(value: i64) -> u64 {
    u64::try_from(value).expect("non-negative u64")
}

fn seed_non_event_rows(db_path: &Path, project: &str, task: &str, base: i64) {
    let raw = rusqlite::Connection::open(db_path).expect("seed");
    raw.execute(
        "INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode,
             settings_json, created_at, ended_at, handover_seq)
         VALUES ('attempt-2', ?1, ?2, 2, 'retry', '{}', ?3, NULL, NULL)",
        rusqlite::params![project, task, base + 50],
    )
    .expect("seed attempt");
    raw.execute(
        "INSERT INTO task_delegations (task_id, slot, project_id, attempt, task_version,
             lease_epoch, lease_owner, required, state, started_at, finished_at, parent_slot, depth)
         VALUES (?1, 'slot-1', ?2, 2, 2, 1, 'worker-1', 0, 'verified', ?3, ?4, NULL, 1)",
        rusqlite::params![task, project, base + 60, base + 70],
    )
    .expect("seed delegation");
    raw.execute(
        "INSERT INTO delegation_receipts (project_id, task_id, slot, criterion_index, evidence_id)
         VALUES (?1, ?2, 'slot-1', 0, 1)",
        rusqlite::params![project, task],
    )
    .expect("seed receipt");
    raw.execute(
        "INSERT INTO checkpoint_history (project_id, task_id, version, step, state_json, event_seq, created_at)
         VALUES (?1, ?2, 1, 1, '{}', 1, ?3)",
        rusqlite::params![project, task, base + 65],
    )
    .expect("seed checkpoint");
    raw.execute(
        "INSERT INTO checkpoint_delegation_links (project_id, task_id, checkpoint_version, slot)
         VALUES (?1, ?2, 1, 'slot-1')",
        rusqlite::params![project, task],
    )
    .expect("seed link");
    raw.execute(
        "INSERT INTO task_handovers (project_id, task_id, handover_seq, kind, source_provider,
             source_model, target_provider, target_model, source_session, target_session, note,
             checkpoint_version, context_version, actor, recorded_at)
         VALUES (?1, ?2, 1, 'session_rotation', 'openai', 'model-a', 'openai', 'model-a',
                 'session-a', 'session-b', '', 1, 1, 'owner', ?3)",
        rusqlite::params![project, task, base + 80],
    )
    .expect("seed handover");
    raw.execute(
        "INSERT INTO step_outcomes (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at)
         VALUES (?1, ?2, 1, 1, 'tool_call', 'fp-old', 0, ?3),
                (?1, ?2, 1, 2, 'tool_call', 'fp-new', 1, ?4)",
        rusqlite::params![project, task, base + 90, base + 200],
    )
    .expect("seed step outcomes");
    raw.execute(
        "INSERT INTO context_cache_observations (project_id, task_id, observation_seq, label,
             cache_read_tokens, cache_write_tokens, uncached_input_tokens, estimated_input_tokens,
             cache_hit_rate_percent, prefix_sha256, actor, created_at)
         VALUES (?1, ?2, 1, 'provider_reported', 10, 5, 20, NULL, 33, ?3, 'owner', ?4)",
        rusqlite::params![project, task, PREFIX64, base + 100],
    )
    .expect("seed cache observation");
    raw.execute(
        "INSERT INTO route_selection_explanations (project_id, task_id, seq, stack_json,
             effective_json, selected_provider, selected_model, selected_effort, evaluations_json,
             note, recorded_at)
         VALUES (?1, ?2, 1, '[]', '{\"route_mode\":\"balanced\"}', 'openai', 'model-a',
                 'medium', '[]', '', ?3)",
        rusqlite::params![project, task, base + 110],
    )
    .expect("seed route explanation");
    raw.execute(
        "INSERT INTO failover_decisions (project_id, task_id, seq, failure_class, route_mode,
             policy, selected_provider, selected_model, selected_effort, threshold_stage,
             paid_fallback_authorized, paid_fallback_billed, exclusions_json, note, recorded_at)
         VALUES (?1, ?2, 1, 'quota', 'balanced', 'standard', 'openai', 'model-a', 'medium',
                 'normal', 0, 0, '[]', '', ?3)",
        rusqlite::params![project, task, base + 120],
    )
    .expect("seed failover decision");
    raw.execute(
        "INSERT INTO extension_installs (install_seq, install_scope, project_id, extension_id,
             version, extension_type, integrity_digest, permission_digest, origin_kind, state,
             manifest_json, instruction_body, file_count, installed_by, installed_at)
         VALUES (1, 'project', ?1, 'ext.alpha', '0.1.0', 'tool', ?2, ?2, 'manual',
                 'installed_disabled', '{}', '', 0, 'owner', ?3)",
        rusqlite::params![project, PREFIX64, base],
    )
    .expect("seed install");
    raw.execute(
        "INSERT INTO extension_worker_runs (project_id, install_seq, install_scope, extension_id,
             version, scope_kind, scope_id, entry_point_kind, entry_point_path, input_names_json,
             input_digest, env_names_json, credential_names_json, config_keys_json,
             timeout_seconds, outcome, reason, worker_started, worker_stopped, output_digest,
             output_size, actor, created_at)
         VALUES (?1, 1, 'project', 'ext.alpha', '0.1.0', 'task', ?2, 'script', 'run.sh', '[]',
                 ?3, '[]', '[]', '[]', 10, 'ok', 'ok', 1, 1, '', 0, 'owner', ?4),
                (?1, 1, 'project', 'ext.alpha', '0.1.0', 'project', 'project-a', 'script',
                 'run.sh', '[]', ?3, '[]', '[]', '[]', 10, 'ok', 'ok', 1, 1, '', 0, 'owner', ?5)",
        rusqlite::params![project, task, PREFIX64, base + 70, base + 75],
    )
    .expect("seed worker runs");
}

fn table_rows(db_path: &Path, sql: &str) -> i64 {
    rusqlite::Connection::open(db_path)
        .expect("probe")
        .query_row(sql, [], |row| row.get(0))
        .expect("count")
}

#[test]
fn non_event_prune_is_bounded_dry_run_default_isolated_and_reconciled() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("non-event-prune.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    db.create_task(PROJECT, "other-task", &clock, &empty)
        .expect("create other task");
    db.create_task(OTHER, "other-project-task", &clock, &empty)
        .expect("create other project task");
    clock.at(T + 10);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    seed_non_event_rows(&db_path, PROJECT, TASK, T);
    {
        let raw = rusqlite::Connection::open(&db_path).expect("seed other");
        for (project, task) in [(PROJECT, "other-task"), (OTHER, "other-project-task")] {
            raw.execute(
                "INSERT INTO step_outcomes (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at)
                 VALUES (?1, ?2, 1, 1, 'failure', 'fp-other', 0, ?3)",
                rusqlite::params![project, task, T + 20],
            )
            .expect("seed other step outcome");
        }
    }
    let events_before = table_rows(&db_path, "SELECT COUNT(*) FROM events");
    let before = T + 95;
    let dry = db
        .prune_task_non_event_telemetry(
            PROJECT,
            TASK,
            before,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            false,
        )
        .expect("dry run");
    assert!(dry.dry_run);
    assert_eq!(dry.pruned_rows, 0);
    let per_table: Vec<(&str, u64)> = dry
        .tables
        .iter()
        .map(|row| (row.table.as_str(), row.eligible))
        .collect();
    assert_eq!(
        per_table,
        vec![
            ("task_attempts", 2),
            ("task_delegations", 1),
            ("delegation_receipts", 1),
            ("checkpoint_delegation_links", 1),
            ("task_handovers", 1),
            ("step_outcomes", 1),
            ("context_cache_observations", 0),
            ("route_selection_explanations", 0),
            ("failover_decisions", 0),
            ("extension_worker_runs", 1),
        ]
    );
    assert_eq!(dry.eligible_rows, 8);
    assert!(dry.tables.iter().all(|row| row.pruned == 0));
    // Dry-run deleted nothing.
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_attempts"),
        4
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM step_outcomes"),
        4
    );

    // Refusals: zero bound, zero max rows, max rows above the fixed bound.
    assert_eq!(
        storage_label(db.prune_task_non_event_telemetry(
            PROJECT,
            TASK,
            0,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            false
        )),
        "telemetry_prune_refused"
    );
    assert_eq!(
        storage_label(db.prune_task_non_event_telemetry(PROJECT, TASK, before, 0, false)),
        "telemetry_prune_refused"
    );
    assert_eq!(
        storage_label(db.prune_task_non_event_telemetry(
            PROJECT,
            TASK,
            before,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS + 1,
            false
        )),
        "telemetry_limit"
    );
    assert_eq!(
        storage_label(db.prune_task_non_event_telemetry(
            "bad project!",
            TASK,
            before,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            false
        )),
        "telemetry_identity"
    );
    assert_eq!(
        storage_label(db.prune_task_non_event_telemetry(
            PROJECT,
            "missing-task",
            before,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            false
        )),
        "task_not_found"
    );

    // Interrupted transaction: a failing delete trigger rolls back every table.
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch(
            "CREATE TRIGGER fail_non_event_delete BEFORE DELETE ON step_outcomes
             BEGIN
                 SELECT RAISE(ABORT, 'non_event_interrupt');
             END;",
        )
        .expect("trigger");
    }
    assert!(
        db.prune_task_non_event_telemetry(
            PROJECT,
            TASK,
            before,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            true
        )
        .is_err()
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_attempts"),
        4
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_delegations"),
        1
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM step_outcomes"),
        4
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM extension_worker_runs"),
        2
    );
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch("DROP TRIGGER fail_non_event_delete;")
            .expect("drop trigger");
    }

    // Confirmed prune deletes exactly the eligible rows and leaves newer rows,
    // other tasks and other projects untouched.
    let confirmed = db
        .prune_task_non_event_telemetry(
            PROJECT,
            TASK,
            before,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            true,
        )
        .expect("confirmed");
    assert!(!confirmed.dry_run);
    assert_eq!(confirmed.eligible_rows, 8);
    assert_eq!(confirmed.pruned_rows, 8);
    assert!(
        confirmed
            .tables
            .iter()
            .all(|row| row.pruned == row.eligible)
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_attempts"),
        2
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_delegations"),
        0
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM delegation_receipts"),
        0
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM checkpoint_delegation_links"),
        0
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_handovers"),
        0
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM step_outcomes"),
        3
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM context_cache_observations"),
        1
    );
    assert_eq!(
        table_rows(
            &db_path,
            "SELECT COUNT(*) FROM route_selection_explanations"
        ),
        1
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM failover_decisions"),
        1
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM extension_worker_runs"),
        1
    );
    assert_eq!(
        table_rows(
            &db_path,
            "SELECT COUNT(*) FROM step_outcomes WHERE task_id = 'other-task' OR project_id = 'project-b'"
        ),
        2
    );
    // Events, FTS rows and the retention floor are untouched by a non-event prune.
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM events"),
        events_before
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM events_fts"),
        events_before
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM retention_floor"),
        0
    );

    // A later confirmed call deletes the remaining non-event rows; the report
    // and trace stay honest: counts over retained rows, lost effort unknown.
    let later = db
        .prune_task_non_event_telemetry(
            PROJECT,
            TASK,
            T + 1000,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            true,
        )
        .expect("later confirmed");
    assert_eq!(later.pruned_rows, 4);
    let report = db
        .task_usage_report(PROJECT, TASK)
        .expect("report after prune");
    assert_eq!(report.attempts.value, Some(0));
    assert_eq!(report.effective_effort.label, TelemetryLabel::Unknown);
    assert_eq!(report.effective_effort.value, None);
    assert_eq!(report.subagent_spans.value, Some(0));
    assert_eq!(report.tool_calls.value, Some(0));
    let missing = report
        .missing_evidence
        .iter()
        .find(|row| row.flag == "attempt_without_close")
        .expect("flag");
    assert_eq!(missing.count.value, Some(0));
    let trace = db
        .task_trace(PROJECT, TASK, 256)
        .expect("trace after prune");
    assert!(
        trace
            .entries
            .iter()
            .all(|entry| entry.source == TraceSource::Event)
    );
}

#[test]
fn non_event_prune_refuses_over_bound_boundary_and_counts_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("non-event-limit.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, "limit-task", &clock, &empty)
        .expect("create");
    clock.at(T + 10);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    {
        let raw = rusqlite::Connection::open(&db_path).expect("seed");
        let mut stmt = raw
            .prepare(
                "INSERT INTO step_outcomes (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at)
                 VALUES (?1, 'limit-task', 1, ?2, 'tool_call', 'fp', 0, ?3)",
            )
            .expect("prepare");
        // 257 rows under one cutoff: one above MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS.
        for seq in 1..=257 {
            stmt.execute(rusqlite::params![PROJECT, seq, T + 200])
                .expect("seed step outcome");
        }
    }
    assert_eq!(
        storage_label(db.prune_task_non_event_telemetry(
            PROJECT,
            "limit-task",
            T + 300,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            true
        )),
        "telemetry_limit"
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM step_outcomes"),
        257
    );
    // A lower cutoff within the bound is accepted and deletes exactly the row
    // below it (the initial attempt), leaving the 257 newer step outcomes.
    let partial = db
        .prune_task_non_event_telemetry(
            PROJECT,
            "limit-task",
            T + 30,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            true,
        )
        .expect("partial");
    assert_eq!(partial.tables[5].eligible, 0);
    assert_eq!(partial.tables[0].eligible, 1);
    assert_eq!(partial.pruned_rows, 1);
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM step_outcomes"),
        257
    );
    assert_eq!(
        table_rows(
            &db_path,
            "SELECT COUNT(*) FROM task_attempts WHERE task_id = 'limit-task'"
        ),
        0
    );

    // Boundary refusal: an attempt older than the cutoff with a delegation of
    // the task that is not older than the cutoff.
    db.create_task(PROJECT, "boundary-task", &clock, &empty)
        .expect("create boundary");
    clock.at(T + 40);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    {
        let raw = rusqlite::Connection::open(&db_path).expect("seed");
        raw.execute(
            "INSERT INTO task_delegations (task_id, slot, project_id, attempt, task_version,
                 lease_epoch, lease_owner, required, state, started_at, finished_at, parent_slot, depth)
             VALUES ('boundary-task', 'slot-new', ?1, 1, 1, 1, 'worker-1', 0, 'started', ?2, NULL, NULL, 1)",
            rusqlite::params![PROJECT, T + 500],
        )
        .expect("seed delegation");
    }
    assert_eq!(
        storage_label(db.prune_task_non_event_telemetry(
            PROJECT,
            "boundary-task",
            T + 100,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
            true
        )),
        "telemetry_prune_refused"
    );
    assert_eq!(
        table_rows(
            &db_path,
            "SELECT COUNT(*) FROM task_attempts WHERE task_id = 'boundary-task'"
        ),
        1
    );
}

#[test]
fn retention_schedule_is_disabled_by_default_and_ticks_one_bounded_cleanup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("schedule.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    clock.at(T + 10);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    seed_non_event_rows(&db_path, PROJECT, TASK, T);

    // Disabled by default: no schedule row, tick is a no-op with no writes.
    assert!(
        db.telemetry_retention_schedule(PROJECT, TASK)
            .expect("read")
            .is_none()
    );
    let disabled = db
        .tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 500,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
        )
        .expect("disabled tick");
    assert_eq!(disabled.status.as_str(), "disabled");
    assert_eq!(disabled.eligible_rows, 0);
    assert_eq!(disabled.pruned_rows, 0);
    assert!(disabled.next_due_at.is_none() && disabled.tick_count.is_none());
    assert!(
        db.telemetry_retention_schedule(PROJECT, TASK)
            .expect("read")
            .is_none()
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM step_outcomes"),
        2
    );

    // Schedule validation refusals.
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule("bad project!", TASK, 100, 60, T)),
        "telemetry_identity"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule(PROJECT, "bad task!", 100, 60, T)),
        "telemetry_identity"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule(PROJECT, TASK, 0, 60, T)),
        "telemetry_limit"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule(PROJECT, TASK, 100, 0, T)),
        "telemetry_limit"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule(
            PROJECT,
            TASK,
            MAX_TELEMETRY_RETENTION_AGE_SECONDS + 1,
            60,
            T
        )),
        "telemetry_limit"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule(PROJECT, TASK, 100, 60, -1)),
        "telemetry_schedule"
    );
    // The task must exist in the project: no schedule for an absent task.
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule(PROJECT, "missing-task", 100, 60, T)),
        "task_not_found"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule("project-b", TASK, 100, 60, T)),
        "project_mismatch"
    );
    assert!(
        db.telemetry_retention_schedule(PROJECT, TASK)
            .expect("read")
            .is_none()
    );

    // Set, re-set (version increment) and read.
    let schedule = db
        .set_telemetry_retention_schedule(PROJECT, TASK, 100, 60, T + 100)
        .expect("set");
    assert_eq!(schedule.schedule_version, 1);
    assert_eq!(schedule.next_due_at, tu(T + 160));
    assert_eq!(schedule.updated_at, tu(T + 100));
    assert!(schedule.last_tick_at.is_none());
    assert_eq!(schedule.tick_count, 0);
    let reset = db
        .set_telemetry_retention_schedule(PROJECT, TASK, 100, 60, T + 120)
        .expect("re-set");
    assert_eq!(reset.schedule_version, 2);
    assert_eq!(reset.next_due_at, tu(T + 180));

    // Before next_due_at: not due, no writes, no deletion.
    let not_due = db
        .tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 170,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
        )
        .expect("not due");
    assert_eq!(not_due.status.as_str(), "not_due");
    assert_eq!(not_due.next_due_at, Some(tu(T + 180)));
    assert_eq!(not_due.tick_count, Some(0));
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM step_outcomes"),
        2
    );

    // Make the schedule due and tick exactly one bounded cleanup.
    let due = db
        .set_telemetry_retention_schedule(PROJECT, TASK, 100, 60, T + 180)
        .expect("re-set due");
    assert_eq!(due.schedule_version, 3);
    assert_eq!(due.next_due_at, tu(T + 240));
    let ticked = db
        .tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 300,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
        )
        .expect("ticked");
    assert_eq!(ticked.status.as_str(), "ticked");
    assert_eq!(ticked.eligible_rows, 11);
    assert_eq!(ticked.pruned_rows, 11);
    assert_eq!(ticked.next_due_at, Some(tu(T + 360)));
    assert_eq!(ticked.tick_count, Some(1));
    let advanced = db
        .telemetry_retention_schedule(PROJECT, TASK)
        .expect("read")
        .expect("row");
    assert_eq!(advanced.last_tick_at, Some(tu(T + 300)));
    assert_eq!(advanced.next_due_at, tu(T + 360));
    assert_eq!(advanced.tick_count, 1);
    assert_eq!(advanced.schedule_version, 3);
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_attempts"),
        0
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM step_outcomes"),
        1
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM delegation_receipts"),
        0
    );
    // A second tick before the next due time is not due.
    let again = db
        .tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 320,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
        )
        .expect("not due after tick");
    assert_eq!(again.status.as_str(), "not_due");
    assert_eq!(again.next_due_at, Some(tu(T + 360)));
    // Clock before last_tick_at refuses.
    assert_eq!(
        storage_label(db.tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 290,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS
        )),
        "telemetry_schedule_refused"
    );

    // Overdue: one bounded cleanup with no catch-up loop.
    let overdue = db
        .tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 3_600,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
        )
        .expect("overdue tick");
    assert_eq!(overdue.status.as_str(), "ticked");
    assert_eq!(overdue.next_due_at, Some(tu(T + 3_660)));
    assert_eq!(overdue.tick_count, Some(2));

    // Clear and clear-when-absent.
    assert!(
        db.clear_telemetry_retention_schedule(PROJECT, TASK)
            .expect("clear")
    );
    assert!(
        !db.clear_telemetry_retention_schedule(PROJECT, TASK)
            .expect("clear absent")
    );
    assert!(
        db.telemetry_retention_schedule(PROJECT, TASK)
            .expect("read")
            .is_none()
    );

    // Out-of-band tampering past the table CHECK constraints fails closed.
    db.set_telemetry_retention_schedule(PROJECT, TASK, 100, 60, T)
        .expect("set for tamper");
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .expect("ignore checks");
        raw.execute(
            "UPDATE telemetry_retention_schedules SET schema_version = 2
             WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper schema_version");
    }
    assert_eq!(
        storage_label(db.telemetry_retention_schedule(PROJECT, TASK)),
        "telemetry_schedule"
    );
    assert_eq!(
        storage_label(db.tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 1_000,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS
        )),
        "telemetry_schedule"
    );
    assert_eq!(
        storage_label(db.set_telemetry_retention_schedule(PROJECT, TASK, 100, 60, T)),
        "telemetry_schedule"
    );
}

#[test]
fn retention_schedule_tick_interrupts_cleanly_and_retries() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("schedule-interrupt.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);
    let empty = Redactor::empty();
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");
    clock.at(T + 10);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    seed_non_event_rows(&db_path, PROJECT, TASK, T);
    let schedule = db
        .set_telemetry_retention_schedule(PROJECT, TASK, 100, 60, T + 100)
        .expect("set");
    assert_eq!(schedule.next_due_at, tu(T + 160));
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch(
            "CREATE TRIGGER fail_tick_delete BEFORE DELETE ON task_handovers
             BEGIN
                 SELECT RAISE(ABORT, 'tick_interrupt');
             END;",
        )
        .expect("trigger");
    }
    assert!(
        db.tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 500,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS
        )
        .is_err()
    );
    // Rows and schedule state are unchanged, so the same tick can be retried.
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_handovers"),
        1
    );
    assert_eq!(
        table_rows(&db_path, "SELECT COUNT(*) FROM task_attempts"),
        2
    );
    let unchanged = db
        .telemetry_retention_schedule(PROJECT, TASK)
        .expect("read")
        .expect("row");
    assert_eq!(unchanged.tick_count, 0);
    assert_eq!(unchanged.last_tick_at, None);
    assert_eq!(unchanged.next_due_at, tu(T + 160));
    {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute_batch("DROP TRIGGER fail_tick_delete;")
            .expect("drop trigger");
    }
    let retried = db
        .tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 500,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS,
        )
        .expect("retry tick");
    assert_eq!(retried.status.as_str(), "ticked");
    assert_eq!(retried.pruned_rows, retried.eligible_rows);
    assert!(retried.eligible_rows > 0);
    let advanced = db
        .telemetry_retention_schedule(PROJECT, TASK)
        .expect("read")
        .expect("row");
    assert_eq!(advanced.tick_count, 1);
    assert_eq!(advanced.last_tick_at, Some(tu(T + 500)));
    // A tick above the row bound refuses before any state change.
    for _ in 0..300 {
        let raw = rusqlite::Connection::open(&db_path).expect("raw");
        raw.execute(
            "INSERT INTO step_outcomes (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at)
             VALUES (?1, ?2, 1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM step_outcomes), 'tool_call', 'fp', 0, ?3)",
            rusqlite::params![PROJECT, TASK, T + 400],
        )
        .expect("seed");
    }
    assert_eq!(
        storage_label(db.tick_telemetry_retention_schedule(
            PROJECT,
            TASK,
            T + 2_000,
            MAX_TELEMETRY_NON_EVENT_PRUNE_ROWS
        )),
        "telemetry_limit"
    );
    let steady = db
        .telemetry_retention_schedule(PROJECT, TASK)
        .expect("read")
        .expect("row");
    assert_eq!(steady.tick_count, 1);
    assert_eq!(steady.next_due_at, tu(T + 560));
}
