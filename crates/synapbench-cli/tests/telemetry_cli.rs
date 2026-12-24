use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicI64, Ordering};

use rusqlite::Connection;
use serde_json::{Value, json};
use synapbench_context::{CacheMeasurementInput, ProviderCacheReport};
use synapbench_core::clock::Clock;
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::quota::{
    FailureClass, ProjectPolicy, RouteMode, TelemetryLabel, TelemetryPricingRates, TelemetryTokens,
    ThresholdStage,
};
use synapbench_core::redaction::Redactor;
use synapbench_core::task::{ResumePolicy, WaitReason};
use synapbench_storage::{
    CacheObservationDraft, ContextEntryDraft, ContextSnapshotDraft, CostEvidenceDraft, Database,
    DelegationFence, DelegationState, FailoverDecisionDraft, FinishOutcome, HandoverDraft,
    LeaseProof, PricingSnapshotDraft, StepKind, StepOutcomeInput, StorageError, WaitRequest,
};

const PROJECT: &str = "project-a";
const TASK: &str = "trace-task";
const T: i64 = 1_767_225_600;
const CANARY: &str = "fixture-trace-usage-canary-wp10";

const USAGE_REPORT_KEYS: [&str; 30] = [
    "contract_version",
    "project_id",
    "task_id",
    "elapsed_seconds",
    "waiting_seconds",
    "waiting_by_reason",
    "token_totals",
    "cache_observations",
    "cache_hit_rate_percent",
    "requested_effort",
    "effective_effort",
    "cost",
    "task_outcome",
    "attempts",
    "retries",
    "restarts",
    "tool_calls",
    "errors",
    "timeouts",
    "compressions",
    "checkpoints",
    "rotations",
    "failovers",
    "confirmed_effects",
    "rejected_effects",
    "uncertain_effects",
    "subagent_spans",
    "subagent_open",
    "subagent_aggregate_seconds",
    "subagent_parallel_seconds",
];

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

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_synapbench"));
    command
        .env_remove("SYNAPBENCH_ALLOW_LIVE_CALLS")
        .env_remove("SYNAPBENCH_LIVE_ROUTES")
        .env_remove("SYNAPBENCH_COST_CEILING_EUR");
    command
}

fn run(args: &[&str]) -> Output {
    cli().args(args).output().expect("run synapbench")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("utf8 stdout")
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("utf8 stderr")
}

fn json_stdout(output: &Output) -> Value {
    assert_eq!(
        output.status.code(),
        Some(0),
        "cli failed: {}",
        stderr_text(output)
    );
    serde_json::from_slice(&output.stdout).expect("json stdout")
}

fn assert_failure(output: &Output, label: &str) {
    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout: {} stderr: {}",
        stdout_text(output),
        stderr_text(output)
    );
    assert_eq!(stderr_text(output).trim(), format!("error: {label}"));
}

fn sorted_keys(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
    keys.sort();
    keys
}

fn expected_keys(keys: &[&str]) -> Vec<String> {
    let mut keys: Vec<String> = keys.iter().map(|key| key.to_string()).collect();
    keys.sort();
    keys
}

fn contains_bytes(path: &Path, needle: &str) -> bool {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|error| panic!("scan file {} missing: {error}", path.display()));
    bytes
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(StorageError::Quota(label)) => label,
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

/// Builds one migrated synthetic fixture database with a complete task across
/// queue, execution, waiting, paused and handover phases, labelled cost
/// evidence, cache observations, a failover decision, step outcomes and two
/// overlapping delegation slots. A canary write is refused fail-closed.
fn build_fixture(dir: &tempfile::TempDir) -> PathBuf {
    let db_path = dir.path().join("telemetry-fixture.sqlite");
    let clock = StepClock::new(T);
    let mut random = DeterministicRandom::new(42);
    let mut db = Database::open_migrated(&db_path, &clock, &mut random).expect("open migrated");
    let empty = Redactor::empty();
    let canary_redactor = Redactor::new([CANARY]).expect("canary redactor");

    clock.at(T);
    db.create_task(PROJECT, TASK, &clock, &empty)
        .expect("create");

    clock.at(T + 10);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");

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

    clock.at(T + 30);
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.start_delegation(fence, "slot-a", true, &clock)
        .expect("start slot-a");
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    db.start_nested_delegation(fence, "slot-a", "slot-a-child", false, &clock)
        .expect("start nested slot");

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

    clock.at(T + 100);
    db.claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    clock.at(T + 110);
    db.pause_task(
        PROJECT,
        TASK,
        db.get_task(PROJECT, TASK).expect("task").version,
        &clock,
        &empty,
    )
    .expect("pause");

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
    db.handover_task(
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

    clock.at(T + 190);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    clock.at(T + 200);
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
    .expect("finish");

    drop(db);
    db_path
}

fn build_sparse_fixture(dir: &tempfile::TempDir) -> PathBuf {
    let db_path = dir.path().join("sparse.sqlite");
    let clock = StepClock::new(T);
    let mut random = DeterministicRandom::new(9);
    let mut db = Database::open_migrated(&db_path, &clock, &mut random).expect("open migrated");
    db.create_task(PROJECT, "only-task", &clock, &Redactor::empty())
        .expect("create");
    drop(db);
    db_path
}

#[test]
fn usage_report_json_and_human_render_labels_costs_and_unknowns_read_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let events_before: i64 = Connection::open(&db_path)
        .expect("open probe")
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("count events");

    let output = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--json",
    ]);
    let report = json_stdout(&output);
    assert_eq!(sorted_keys(&report), expected_keys(&USAGE_REPORT_KEYS));
    assert_eq!(report["contract_version"], 2);
    assert_eq!(report["project_id"], PROJECT);
    assert_eq!(report["task_id"], TASK);
    assert_eq!(
        report["elapsed_seconds"],
        json!({"label": "calculated", "value": 200})
    );
    assert_eq!(
        report["waiting_seconds"],
        json!({"label": "calculated", "value": 90})
    );
    let reasons: Vec<(&str, &Value)> = report["waiting_by_reason"]
        .as_array()
        .expect("reasons")
        .iter()
        .map(|row| (row["reason"].as_str().expect("reason"), &row["seconds"]))
        .collect();
    assert_eq!(reasons.len(), 10);
    assert_eq!(reasons[1].0, "approval");
    assert_eq!(*reasons[1].1, json!({"label": "calculated", "value": 20}));
    assert_eq!(reasons[8].0, "paused");
    assert_eq!(*reasons[8].1, json!({"label": "calculated", "value": 70}));

    let token_totals = report["token_totals"].as_array().expect("tokens");
    assert_eq!(token_totals.len(), 5);
    let labels: Vec<&str> = token_totals
        .iter()
        .map(|row| row["label"].as_str().expect("label"))
        .collect();
    assert_eq!(
        labels,
        vec![
            "measured",
            "provider_reported",
            "calculated",
            "estimated",
            "unknown"
        ]
    );
    let provider = &token_totals[1];
    assert_eq!(provider["records"], 2);
    assert_eq!(provider["input_tokens"], 2_000_000);
    assert_eq!(provider["output_tokens"], 1_050_000);
    assert_eq!(provider["reasoning_tokens"], 520_000);
    assert_eq!(provider["cache_read_tokens"], 200_000);
    assert_eq!(provider["cache_write_tokens"], 100_000);
    assert_eq!(provider["uncached_tokens"], 1_800_000);
    let unknown = &token_totals[4];
    assert_eq!(unknown["records"], 1);
    for key in [
        "input_tokens",
        "output_tokens",
        "reasoning_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
        "uncached_tokens",
    ] {
        assert!(unknown[key].is_null(), "{key} must stay null");
    }
    let calculated = &token_totals[2];
    assert_eq!(calculated["records"], 0);
    assert!(calculated["input_tokens"].is_null());

    assert_eq!(
        report["cache_hit_rate_percent"],
        json!({"label": "calculated", "value": 75})
    );
    assert_eq!(
        report["requested_effort"],
        json!({"label": "unknown", "value": null})
    );
    assert_eq!(
        report["effective_effort"],
        json!({"label": "measured", "value": "medium"})
    );
    assert_eq!(
        report["task_outcome"],
        json!({"label": "measured", "value": "completed"})
    );

    let buckets = report["cost"]["buckets"].as_array().expect("buckets");
    assert_eq!(buckets.len(), 4);
    assert_eq!(buckets[0]["currency"], "EUR");
    assert_eq!(buckets[0]["pricing_snapshot_version"], "pricing-2026-12");
    assert_eq!(buckets[0]["label"], "provider_reported");
    assert_eq!(buckets[0]["cost_micros"], 7_500_000);
    assert_eq!(buckets[1]["label"], "calculated");
    assert_eq!(buckets[1]["cost_micros"], 10_000_000);
    assert_eq!(buckets[2]["label"], "estimated");
    assert_eq!(buckets[2]["cost_micros"], 42);
    assert_eq!(buckets[3]["currency"], "USD");
    assert_eq!(buckets[3]["pricing_snapshot_version"], "pricing-usd");
    assert_eq!(buckets[3]["label"], "measured");
    assert_eq!(buckets[3]["cost_micros"], 5);
    let cost_counts = report["cost"]["records_by_label"]
        .as_array()
        .expect("counts");
    assert_eq!(cost_counts.len(), 5);
    assert_eq!(cost_counts[4]["label"], "unknown");
    assert_eq!(cost_counts[4]["records"], 1);
    assert_eq!(report["attempts"]["value"], 2);
    assert_eq!(report["tool_calls"]["value"], 1);
    assert_eq!(report["errors"]["value"], 1);
    assert_eq!(report["compressions"]["value"], 1);
    assert_eq!(report["checkpoints"]["value"], 1);
    assert_eq!(report["failovers"]["value"], 1);
    assert_eq!(report["timeouts"]["value"], 0);
    assert_eq!(report["subagent_spans"]["value"], 2);
    assert_eq!(report["subagent_aggregate_seconds"]["value"], 30);
    assert_eq!(report["subagent_parallel_seconds"]["value"], 20);

    let human = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
    ]);
    assert_eq!(human.status.code(), Some(0));
    let text = stdout_text(&human);
    assert!(text.contains("synapbench usage report (telemetry contract 2)"));
    assert!(text.contains("elapsed_seconds: calculated=200"));
    assert!(text.contains("requested_effort: unknown"));
    assert!(!text.contains("requested_effort: 0"));
    assert!(text.contains("  unknown: records=1 input=unknown output=unknown"));
    assert!(text.contains("EUR pricing-2026-12 provider_reported records=1 cost_micros=7500000"));
    assert!(text.contains("USD pricing-usd measured records=1 cost_micros=5"));
    assert!(text.contains("task_outcome: measured=completed"));

    // Pure projection: no event row was written and no side files were created.
    let events_after: i64 = Connection::open(&db_path)
        .expect("open probe")
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("count events");
    assert_eq!(events_before, events_after);
    assert!(!db_path.with_extension("sqlite-shm").exists());
}

#[test]
fn usage_report_unknown_values_are_never_rendered_as_zero() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_sparse_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let report = json_stdout(&run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        "only-task",
        "--json",
    ]));
    assert_eq!(
        report["task_outcome"],
        json!({"label": "unknown", "value": null})
    );
    assert_eq!(
        report["requested_effort"],
        json!({"label": "unknown", "value": null})
    );
    assert_eq!(
        report["effective_effort"],
        json!({"label": "unknown", "value": null})
    );
    assert_eq!(
        report["cache_hit_rate_percent"],
        json!({"label": "unknown", "value": null})
    );
    assert_eq!(
        report["subagent_aggregate_seconds"],
        json!({"label": "unknown", "value": null})
    );
    assert_eq!(
        report["subagent_parallel_seconds"],
        json!({"label": "unknown", "value": null})
    );
    assert!(
        report["cost"]["buckets"]
            .as_array()
            .expect("buckets")
            .is_empty()
    );
    for row in report["token_totals"].as_array().expect("token rows") {
        for key in [
            "input_tokens",
            "output_tokens",
            "reasoning_tokens",
            "cache_read_tokens",
            "cache_write_tokens",
            "uncached_tokens",
        ] {
            assert!(
                row[key].is_null(),
                "{key} must stay null for {}",
                row["label"]
            );
        }
    }
    let human = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        "only-task",
    ]);
    assert_eq!(human.status.code(), Some(0));
    let text = stdout_text(&human);
    for line in [
        "requested_effort: unknown",
        "effective_effort: unknown",
        "task_outcome: unknown",
        "cache_hit_rate_percent: unknown",
        "subagent_aggregate_seconds: unknown",
        "subagent_parallel_seconds: unknown",
    ] {
        assert!(text.contains(line), "missing human line {line}");
    }
    assert!(!text.contains("task_outcome: 0"));
    assert!(!text.contains("subagent_aggregate_seconds: calculated=0"));
}

#[test]
fn trace_json_and_human_are_ordered_and_bounded_by_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let trace = json_stdout(&run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--trace",
        "--json",
    ]));
    assert_eq!(trace["contract_version"], 2);
    assert_eq!(trace["limit"], 256);
    assert_eq!(trace["truncated"], false);
    let entries = trace["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 30);
    assert_eq!(entries[0]["ordinal"], 1);
    assert_eq!(entries[0]["source_ref"], "event:1");
    assert_eq!(entries[0]["kind"], "task_created");
    assert_eq!(entries[0]["label"], "measured");
    assert_eq!(entries[0]["correlation"]["phase"], "queue");
    let tool_entry = entries
        .iter()
        .find(|entry| entry["kind"] == "tool_call")
        .expect("tool entry");
    assert_eq!(tool_entry["correlation"]["tool"], "fp-tool-1");
    assert_eq!(tool_entry["source_ref"], "step:1:1");
    let delegation = entries
        .iter()
        .find(|entry| entry["source_ref"] == "subagent:slot-a:started")
        .expect("delegation");
    assert_eq!(delegation["correlation"]["subagent"], "slot-a");
    assert_eq!(delegation["correlation"]["attempt"], 1);
    let cache_entry = entries
        .iter()
        .find(|entry| entry["source"] == "cache_observation")
        .expect("cache entry");
    assert_eq!(cache_entry["label"], "provider_reported");
    assert!(entries.iter().all(|entry| {
        entry["correlation"]["request"].is_null() && entry["correlation"]["workflow"].is_null()
    }));
    assert!(
        entries
            .iter()
            .all(|entry| { entry["label"] != "calculated" && entry["label"] != "unknown" })
    );

    let bounded = json_stdout(&run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--trace",
        "--json",
        "--limit",
        "5",
    ]));
    assert_eq!(bounded["limit"], 5);
    assert_eq!(bounded["truncated"], true);
    assert_eq!(
        bounded["entries"].as_array().expect("bounded entries"),
        &entries[..5]
    );

    let human = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--trace",
    ]);
    assert_eq!(human.status.code(), Some(0));
    let text = stdout_text(&human);
    assert!(text.contains("synapbench task trace (telemetry contract 2)"));
    assert!(text.contains("entries: 30"));
    assert!(text.contains("truncated: false"));
    assert!(text.contains("phase=waiting"));
    assert!(text.contains("subagent=slot-a"));
    assert!(text.contains("tool=fp-tool-1"));
}

#[test]
fn export_writes_contract_single_line_json_and_fails_closed_without_leaks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let export_path = dir.path().join("export.json");
    let export_arg = export_path.to_str().expect("export path");

    // Store a canary in a separate task's checkpoint through the supplied
    // redactor: the database and its WAL therefore carry the redacted form, so
    // the byte scan below would catch an unredacted or missing redaction.
    let clock = StepClock::new(T + 300);
    let canary_redactor = Redactor::new([CANARY]).expect("canary redactor");
    let mut db = Database::open(&db_path).expect("open write");
    db.create_task(PROJECT, "canary-task", &clock, &canary_redactor)
        .expect("create canary task");
    clock.at(T + 310);
    db.save_checkpoint(
        PROJECT,
        "canary-task",
        1,
        &json!({"goal": "canary task", "note": CANARY}),
        &clock,
        &canary_redactor,
    )
    .expect("redacted canary checkpoint");
    {
        let probe = Connection::open(&db_path).expect("probe");
        let stored: String = probe
            .query_row(
                "SELECT state_json FROM checkpoints WHERE task_id = 'canary-task'",
                [],
                |row| row.get(0),
            )
            .expect("stored checkpoint state");
        assert!(
            stored.contains("[REDACTED]"),
            "stored checkpoint must be redacted: {stored}"
        );
        assert!(!stored.contains(CANARY));
        let history: i64 = probe
            .query_row(
                "SELECT COUNT(*) FROM checkpoint_history
                 WHERE task_id = 'canary-task' AND state_json LIKE '%[REDACTED]%'",
                [],
                |row| row.get(0),
            )
            .expect("redacted history rows");
        assert_eq!(history, 1);
    }
    let wal_path = PathBuf::from(format!("{}-wal", db_path.display()));
    assert!(wal_path.is_file(), "expected WAL file for byte scan");
    // Keep the writer connection open so the WAL file persists for the scan.
    let _wal_holder = db;

    let output = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--json",
        "--export",
        export_arg,
        "--canary",
        CANARY,
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr_text(&output));
    let report = json_stdout(&output);
    assert_eq!(report["contract_version"], 2);

    let bytes = std::fs::read(&export_path).expect("export file");
    assert!(!bytes.is_empty());
    assert!(!bytes.contains(&b'\n'));
    assert!(!bytes.ends_with(b"\n"));
    let export: Value = serde_json::from_slice(&bytes).expect("export json");
    assert_eq!(
        sorted_keys(&export),
        expected_keys(&[
            "contract_version",
            "export_format",
            "project_id",
            "task_id",
            "trace",
            "usage_report"
        ])
    );
    assert_eq!(export["contract_version"], 2);
    assert_eq!(export["export_format"], "json");
    assert_eq!(export["project_id"], PROJECT);
    assert_eq!(export["task_id"], TASK);
    assert_eq!(
        sorted_keys(&export["trace"]),
        expected_keys(&[
            "contract_version",
            "project_id",
            "task_id",
            "limit",
            "truncated",
            "entries"
        ])
    );
    assert_eq!(
        sorted_keys(&export["usage_report"]),
        expected_keys(&USAGE_REPORT_KEYS)
    );
    let text = String::from_utf8(bytes.clone()).expect("utf8");
    for forbidden in [
        CANARY,
        "\"prompt\"",
        "\"raw_output\"",
        "\"reasoning_content\"",
        "\"chain_of_thought\"",
        "\"note\"",
    ] {
        assert!(!text.contains(forbidden), "export leaked {forbidden}");
    }
    assert!(!contains_bytes(&db_path, CANARY));
    assert!(!contains_bytes(&wal_path, CANARY));

    // Existing target is refused and left unchanged.
    let before = std::fs::read(&export_path).expect("export file");
    let again = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--export",
        export_arg,
    ]);
    assert_failure(&again, "telemetry_export_exists");
    assert_eq!(std::fs::read(&export_path).expect("export file"), before);

    // A registered secret present in the export fails closed and writes no file.
    let refused_path = dir.path().join("refused.json");
    let refused_arg = refused_path.to_str().expect("path");
    let refused = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--export",
        refused_arg,
        "--canary",
        TASK,
    ]);
    assert_failure(&refused, "telemetry_redaction");
    assert!(!refused_path.exists());
    assert!(!stderr_text(&refused).contains(TASK));

    // Invalid canary values and too many canaries fail closed.
    let bad_canary = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--export",
        refused_arg,
        "--canary",
        "",
    ]);
    assert_failure(&bad_canary, "telemetry_redaction");
    assert!(!refused_path.exists());
    let mut many = vec![
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--json",
    ];
    let canaries: Vec<String> = (0..17).map(|index| format!("canary-{index}")).collect();
    for canary in &canaries {
        many.push("--canary");
        many.push(canary);
    }
    assert_failure(&run(&many), "telemetry_limit");

    // Read-order precedence: database and schema checks win over an invalid
    // canary and over an existing export target.
    let missing = dir.path().join("missing-precedence.sqlite");
    let missing_arg = missing.to_str().expect("path");
    assert_failure(
        &run(&[
            "usage-report",
            "--db",
            missing_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--canary",
            "",
        ]),
        "telemetry_database",
    );
    assert_failure(
        &run(&[
            "usage-report",
            "--db",
            missing_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--export",
            export_arg,
        ]),
        "telemetry_database",
    );
    // Canary validation runs before the export target check.
    let precedence_path = dir.path().join("precedence.json");
    std::fs::write(&precedence_path, b"existing").expect("write precedence target");
    assert_failure(
        &run(&[
            "usage-report",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--export",
            precedence_path.to_str().expect("path"),
            "--canary",
            "",
        ]),
        "telemetry_redaction",
    );
    assert_eq!(
        std::fs::read(&precedence_path).expect("precedence target"),
        b"existing"
    );

    // Export write failure returns telemetry_io and leaves no partial file.
    let missing_parent = dir.path().join("absent-dir").join("export.json");
    assert_failure(
        &run(&[
            "usage-report",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--export",
            missing_parent.to_str().expect("path"),
        ]),
        "telemetry_io",
    );
    assert!(!missing_parent.exists());
}

#[test]
fn invalid_arguments_missing_database_schema_and_task_refusals_are_fail_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");

    let missing = dir.path().join("missing.sqlite");
    let missing_arg = missing.to_str().expect("path");
    let out = run(&[
        "usage-report",
        "--db",
        missing_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
    ]);
    assert_failure(&out, "telemetry_database");
    assert!(!missing.exists());

    let not_sqlite = dir.path().join("not.sqlite");
    std::fs::write(&not_sqlite, b"this is not a sqlite database").expect("write");
    let out = run(&[
        "usage-report",
        "--db",
        not_sqlite.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
    ]);
    assert_failure(&out, "telemetry_database");

    let out = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--json",
    ]);
    assert_failure(&out, "telemetry_identity");

    let out = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        "bad task!",
    ]);
    assert_failure(&out, "telemetry_identity");

    for limit in ["0", "257"] {
        let out = run(&[
            "usage-report",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--limit",
            limit,
        ]);
        assert_failure(&out, "telemetry_limit");
    }

    let out = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        "missing-task",
    ]);
    assert_failure(&out, "task_not_found");

    let out = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        "project-b",
        "--task",
        TASK,
    ]);
    assert_failure(&out, "project_mismatch");

    let out = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--limit",
        "abc",
    ]);
    assert_eq!(out.status.code(), Some(2));
    let out = run(&["usage-report", "--db", db_arg, "--task", TASK]);
    assert_eq!(out.status.code(), Some(2));

    let mismatch_dir = tempfile::tempdir().expect("tempdir");
    let mismatch_db = build_sparse_fixture(&mismatch_dir);
    Connection::open(&mismatch_db)
        .expect("open")
        .execute("DELETE FROM schema_migrations WHERE version = 34", [])
        .expect("downgrade schema marker");
    let out = run(&[
        "usage-report",
        "--db",
        mismatch_db.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        "only-task",
    ]);
    assert_failure(&out, "telemetry_schema");
    let mismatch_bound = (T + 1000).to_string();
    let out = run(&[
        "telemetry-prune",
        "--db",
        mismatch_db.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        "only-task",
        "--before",
        &mismatch_bound,
    ]);
    assert_failure(&out, "telemetry_schema");

    // A valid SQLite database with only an unrelated table lacks the schema:
    // both commands report telemetry_schema, not telemetry_payload.
    let no_schema_dir = tempfile::tempdir().expect("tempdir");
    let no_schema_path = no_schema_dir.path().join("no-schema.sqlite");
    Connection::open(&no_schema_path)
        .expect("open")
        .execute("CREATE TABLE unrelated (id INTEGER)", [])
        .expect("create unrelated table");
    let no_schema_arg = no_schema_path.to_str().expect("path");
    assert_failure(
        &run(&[
            "usage-report",
            "--db",
            no_schema_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
        ]),
        "telemetry_schema",
    );
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            no_schema_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--before",
            &mismatch_bound,
        ]),
        "telemetry_schema",
    );

    // A tampered stored row fails closed with telemetry_payload.
    let probe = Connection::open(&db_path).expect("probe");
    let seq: i64 = probe
        .query_row(
            "SELECT seq FROM events WHERE project_id = ?1 AND task_id = ?2
             AND type = 'task_status_changed' ORDER BY seq ASC LIMIT 1",
            rusqlite::params![PROJECT, TASK],
            |row| row.get(0),
        )
        .expect("status event seq");
    let payload: String = probe
        .query_row(
            "SELECT payload_json FROM events WHERE seq = ?1",
            [seq],
            |row| row.get(0),
        )
        .expect("status payload");
    let tampered = payload.replace("\"running\"", "\"bogus_status\"");
    assert_ne!(tampered, payload);
    probe
        .execute(
            "UPDATE events SET payload_json = ?1 WHERE seq = ?2",
            rusqlite::params![tampered, seq],
        )
        .expect("tamper status payload");
    drop(probe);
    assert_failure(
        &run(&[
            "usage-report",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
        ]),
        "telemetry_payload",
    );
}

#[test]
fn telemetry_prune_is_dry_run_default_bounded_isolated_and_confirmable() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    // A second project/task event created before the bound must never be deleted.
    {
        let clock = StepClock::new(T);
        let mut db = Database::open(&db_path).expect("open write");
        db.create_task("project-b", "other-task", &clock, &Redactor::empty())
            .expect("create other task");
    }
    let probe = Connection::open(&db_path).expect("probe");
    let total_before: i64 = probe
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("count");
    let other_before: i64 = probe
        .query_row(
            "SELECT COUNT(*) FROM events WHERE project_id = 'project-b' AND task_id = 'other-task'",
            [],
            |row| row.get(0),
        )
        .expect("count other");
    drop(probe);
    let bound = (T + 125).to_string();

    let dry = run(&[
        "telemetry-prune",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &bound,
        "--json",
    ]);
    let dry_report = json_stdout(&dry);
    assert_eq!(
        sorted_keys(&dry_report),
        expected_keys(&[
            "contract_version",
            "project_id",
            "task_id",
            "before_unix_seconds",
            "max_rows",
            "dry_run",
            "eligible_events",
            "pruned_events",
            "eligible_cost_evidence",
            "cutoff_seq",
            "retention_floor_min_seq"
        ])
    );
    assert_eq!(dry_report["contract_version"], 2);
    assert_eq!(dry_report["max_rows"], 256);
    assert_eq!(dry_report["dry_run"], true);
    assert_eq!(dry_report["eligible_events"], 9);
    assert_eq!(dry_report["pruned_events"], 0);
    assert_eq!(dry_report["eligible_cost_evidence"], 2);
    assert_eq!(dry_report["cutoff_seq"], 10);
    assert!(dry_report["retention_floor_min_seq"].is_null());
    let probe = Connection::open(&db_path).expect("probe");
    let total_after_dry: i64 = probe
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("count");
    drop(probe);
    assert_eq!(total_before, total_after_dry);

    let human = run(&[
        "telemetry-prune",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &bound,
    ]);
    assert_eq!(human.status.code(), Some(0));
    let text = stdout_text(&human);
    assert!(text.contains("mode: dry_run"));
    assert!(text.contains("eligible_events: 9"));
    assert!(text.contains("pruned_events: 0"));
    assert!(text.contains("retention_floor_min_seq: unknown"));

    let confirmed = run(&[
        "telemetry-prune",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &bound,
        "--confirm",
        "--json",
    ]);
    let confirmed_report = json_stdout(&confirmed);
    assert_eq!(confirmed_report["dry_run"], false);
    assert_eq!(confirmed_report["eligible_events"], 9);
    assert_eq!(confirmed_report["pruned_events"], 9);
    assert_eq!(confirmed_report["cutoff_seq"], 10);
    assert_eq!(confirmed_report["retention_floor_min_seq"], 10);

    let probe = Connection::open(&db_path).expect("probe");
    let total_after: i64 = probe
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("count");
    let other_after: i64 = probe
        .query_row(
            "SELECT COUNT(*) FROM events WHERE project_id = 'project-b' AND task_id = 'other-task'",
            [],
            |row| row.get(0),
        )
        .expect("count other");
    drop(probe);
    assert_eq!(total_after, total_before - 9);
    assert_eq!(other_before, other_after);

    // Pruned cost evidence and the pruned task_created event disappear from the report.
    let report = json_stdout(&run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--json",
    ]));
    assert_eq!(
        report["waiting_seconds"],
        json!({"label": "unknown", "value": null})
    );
    let buckets = report["cost"]["buckets"].as_array().expect("buckets");
    assert_eq!(buckets.len(), 2);
    assert_eq!(buckets[0]["label"], "estimated");
    assert_eq!(buckets[1]["label"], "measured");
    let provider = report["token_totals"]
        .as_array()
        .expect("token rows")
        .iter()
        .find(|row| row["label"] == "provider_reported")
        .expect("provider row");
    assert_eq!(provider["records"], 0);
    assert!(provider["input_tokens"].is_null());

    // A dry-run after a confirmed prune with remaining eligible events succeeds
    // and reports the persisted floor even when it is below the new cutoff.
    let later_bound = (T + 1000).to_string();
    let dry_after = run(&[
        "telemetry-prune",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &later_bound,
        "--json",
    ]);
    let dry_after_report = json_stdout(&dry_after);
    assert_eq!(dry_after_report["dry_run"], true);
    assert!(
        dry_after_report["eligible_events"]
            .as_u64()
            .expect("eligible events")
            > 0
    );
    assert_eq!(dry_after_report["pruned_events"], 0);
    assert_eq!(dry_after_report["retention_floor_min_seq"], 10);
    assert!(dry_after_report["cutoff_seq"].as_u64().expect("cutoff seq") > 10);

    // A repeated confirmed prune has nothing left and keeps the floor.
    let repeat = json_stdout(&run(&[
        "telemetry-prune",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &bound,
        "--confirm",
        "--json",
    ]));
    assert_eq!(repeat["eligible_events"], 0);
    assert_eq!(repeat["pruned_events"], 0);
    assert!(repeat["cutoff_seq"].is_null());
    assert_eq!(repeat["retention_floor_min_seq"], 10);
}

#[test]
fn telemetry_prune_refuses_invalid_arguments_bounds_and_ambiguous_boundaries() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let bound = (T + 125).to_string();

    let missing = dir.path().join("missing.sqlite");
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            missing.to_str().expect("path"),
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--before",
            &bound,
        ]),
        "telemetry_database",
    );
    assert!(!missing.exists());

    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--before",
            &bound,
        ]),
        "telemetry_identity",
    );
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--before",
            "0",
        ]),
        "telemetry_prune_refused",
    );
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            "project-b",
            "--task",
            TASK,
            "--before",
            &bound,
        ]),
        "project_mismatch",
    );
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            "missing-task",
            "--before",
            &bound,
        ]),
        "task_not_found",
    );
    assert_eq!(
        run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK
        ])
        .status
        .code(),
        Some(2)
    );
    assert_eq!(
        run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--before",
            "abc"
        ])
        .status
        .code(),
        Some(2)
    );

    // More than MAX_TELEMETRY_PRUNE_ROWS eligible events refuses the whole call.
    let bound_dir = tempfile::tempdir().expect("tempdir");
    let bound_path = bound_dir.path().join("bound.sqlite");
    {
        let clock = StepClock::new(T);
        let mut random = DeterministicRandom::new(5);
        let mut db =
            Database::open_migrated(&bound_path, &clock, &mut random).expect("open migrated");
        db.create_task(PROJECT, "big-task", &clock, &Redactor::empty())
            .expect("create");
    }
    {
        let conn = Connection::open(&bound_path).expect("probe");
        for index in 0..260 {
            conn.execute(
                "INSERT INTO events (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
                 VALUES (?1, ?2, 'checkpoint_saved', ?3, ?4, ?5, 1)",
                rusqlite::params![
                    PROJECT,
                    "big-task",
                    format!("{{\"n\":{index}}}"),
                    2 + index,
                    T + 1
                ],
            )
            .expect("insert event");
        }
    }
    let before_count: i64 = Connection::open(&bound_path)
        .expect("probe")
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("count");
    let big_bound = (T + 2).to_string();
    let refused = run(&[
        "telemetry-prune",
        "--db",
        bound_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        "big-task",
        "--before",
        &big_bound,
        "--confirm",
        "--json",
    ]);
    assert_failure(&refused, "telemetry_limit");
    let after_count: i64 = Connection::open(&bound_path)
        .expect("probe")
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("count");
    assert_eq!(before_count, after_count);

    // A lower sequence that is not older than the bound makes the cutoff ambiguous.
    let prefix_dir = tempfile::tempdir().expect("tempdir");
    let prefix_path = build_sparse_fixture(&prefix_dir);
    {
        let conn = Connection::open(&prefix_path).expect("probe");
        for (seq, created_at) in [(2i64, T + 100), (3i64, T + 50)] {
            conn.execute(
                "INSERT INTO events (seq, project_id, task_id, type, payload_json, state_version, created_at, schema_version)
                 VALUES (?1, ?2, 'only-task', 'checkpoint_saved', '{\"n\":1}', ?3, ?4, 1)",
                rusqlite::params![seq, PROJECT, seq + 1, created_at],
            )
            .expect("insert event");
        }
    }
    let ambiguous_bound = (T + 60).to_string();
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            prefix_path.to_str().expect("path"),
            "--project",
            PROJECT,
            "--task",
            "only-task",
            "--before",
            &ambiguous_bound,
            "--confirm",
        ]),
        "telemetry_prune_refused",
    );
    let count: i64 = Connection::open(&prefix_path)
        .expect("probe")
        .query_row(
            "SELECT COUNT(*) FROM events WHERE project_id = ?1 AND task_id = 'only-task'",
            rusqlite::params![PROJECT],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(count, 3);
}
