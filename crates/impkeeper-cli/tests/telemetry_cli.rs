use std::num::NonZeroU32;
#[allow(dead_code)]
#[path = "support/activation.rs"]
mod activation;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicI64, Ordering};

use impkeeper_context::{CacheMeasurementInput, ProviderCacheReport};
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::{
    FailureClass, ProjectPolicy, RouteMode, TelemetryLabel, TelemetryPricingRates, TelemetryTokens,
    ThresholdStage,
};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, WaitReason};
use impkeeper_security::audit::AuditLog;
use impkeeper_storage::{
    CacheObservationDraft, CompressionSignalDraft, ContextEntryDraft, ContextSnapshotDraft,
    CostEvidenceDraft, Database, DelegationFence, DelegationState, FailoverDecisionDraft,
    FinishOutcome, HandoverDraft, LeaseProof, PricingSnapshotDraft, StepKind, StepOutcomeInput,
    StorageError, WaitRequest,
};
use rusqlite::Connection;
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const TASK: &str = "trace-task";
const T: i64 = 1_767_225_600;
const CANARY: &str = "fixture-trace-usage-canary-wp10";

const USAGE_REPORT_KEYS: [&str; 33] = [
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
    "compression_signals",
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
    "missing_evidence",
    "retry_reconciliation",
];

const RETRY_RECONCILIATION_KEYS: [&str; 10] = [
    "attempts",
    "initial_attempts",
    "retry_attempts",
    "restart_attempts",
    "handover_attempts",
    "handover_records",
    "failover_decisions",
    "failure_outcomes",
    "restart_recoveries",
    "retrying_transitions",
];

const MISSING_EVIDENCE_ROW_KEYS: [&str; 2] = ["count", "flag"];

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
    let mut command = Command::new(env!("CARGO_BIN_EXE_impkeeper"));
    command
        .env_remove("IMPKEEPER_ALLOW_LIVE_CALLS")
        .env_remove("IMPKEEPER_LIVE_ROUTES")
        .env_remove("IMPKEEPER_COST_CEILING_EUR");
    command
}

fn run(args: &[&str]) -> Output {
    cli().args(args).output().expect("run impkeeper")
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
    activation::activate_database(&mut db);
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
fn explicit_canary_guards_usage_report_and_trace_stdout_in_both_formats() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let encoded = CANARY
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let mut db = Database::open_migrated(
        &db_path,
        &StepClock::new(T),
        &mut DeterministicRandom::new(9),
    )
    .expect("open fixture");
    db.create_task(PROJECT, &encoded, &StepClock::new(T), &Redactor::empty())
        .expect("store synthetic encoded task identity");
    drop(db);

    for mode in [&[][..], &["--json"], &["--trace"], &["--trace", "--json"]] {
        for (task, canary_args, canary) in [
            (TASK, vec!["--canary", TASK], TASK),
            (TASK, vec!["--canary=-task"], "-task"),
            (encoded.as_str(), vec!["--canary", CANARY], CANARY),
        ] {
            let mut args = vec![
                "usage-report",
                "--db",
                db_arg,
                "--project",
                PROJECT,
                "--task",
                task,
            ];
            args.extend_from_slice(mode);
            let ordinary = run(&args);
            assert!(ordinary.status.success(), "{}", stderr_text(&ordinary));
            assert!(
                stdout_text(&ordinary).contains(task),
                "missing positive control: {mode:?}"
            );

            let mut safe = args.clone();
            safe.extend(["--canary", "absent-synthetic-control"]);
            let clean = run(&safe);
            assert!(clean.status.success(), "{}", stderr_text(&clean));
            assert_eq!(clean.stdout, ordinary.stdout);
            assert!(clean.stderr.is_empty());

            safe.extend(canary_args.iter().copied());
            let refused = run(&safe);
            assert_failure(&refused, "telemetry_redaction");
            assert!(refused.stdout.is_empty(), "partial stdout for {mode:?}");
            assert!(!stderr_text(&refused).contains(canary));
        }
    }
}

#[test]
fn usage_report_canary_requires_a_value_before_other_flags() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("must-not-open.sqlite");
    let db_arg = db_path.to_str().expect("path");

    for trailing in ["--json", "--trace", "--export=must-not-create.json"] {
        let output = run(&[
            "usage-report",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--canary",
            trailing,
        ]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "missing canary value was accepted before {trailing}: {}",
            stderr_text(&output)
        );
        assert!(output.stdout.is_empty());
        let stderr = stderr_text(&output);
        assert!(stderr.contains("--canary"), "{stderr}");
        assert!(stderr.contains("a value is required"), "{stderr}");
        assert!(!db_path.exists());
    }
}

#[test]
fn usage_report_canary_checks_rendered_stdout_before_creating_export() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let args = [
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
    ];
    let plain_path = dir.path().join("plain.json");
    let safe_path = dir.path().join("safe.json");
    let refused_path = dir.path().join("refused.json");
    let plain = run(&[&args[..], &["--export", plain_path.to_str().unwrap()]].concat());
    assert!(plain.status.success(), "{}", stderr_text(&plain));
    let safe = run(&[
        &args[..],
        &["--export", safe_path.to_str().unwrap(), "--canary", CANARY],
    ]
    .concat());
    assert!(safe.status.success(), "{}", stderr_text(&safe));
    assert_eq!(safe.stdout, plain.stdout);
    let plain_export = std::fs::read(plain_path).expect("ordinary export");
    assert_eq!(
        std::fs::read(safe_path).expect("guarded export"),
        plain_export
    );

    // This canary crosses human presentation syntax and is absent from export bytes.
    let canary = "task: trace-task";
    assert!(stdout_text(&plain).contains(canary));
    assert!(!String::from_utf8_lossy(&plain_export).contains(canary));
    let refused = run(&[
        &args[..],
        &[
            "--export",
            refused_path.to_str().unwrap(),
            "--canary",
            canary,
        ],
    ]
    .concat());
    assert_failure(&refused, "telemetry_redaction");
    assert!(refused.stdout.is_empty());
    assert!(!stderr_text(&refused).contains(canary));
    assert!(!refused_path.exists());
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
    assert_eq!(report["contract_version"], 9);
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

    let missing = report["missing_evidence"]
        .as_array()
        .expect("missing evidence rows");
    assert_eq!(missing.len(), 6);
    for row in missing {
        assert_eq!(
            sorted_keys(row),
            expected_keys(&MISSING_EVIDENCE_ROW_KEYS),
            "missing_evidence row exact keys"
        );
    }
    let flag_names: Vec<&str> = missing
        .iter()
        .map(|row| row["flag"].as_str().expect("flag"))
        .collect();
    assert_eq!(
        flag_names,
        vec![
            "attempt_without_close",
            "attempt_without_step_outcome",
            "effect_without_result",
            "handover_attempt_without_record",
            "handover_record_without_attempt",
            "task_without_terminal_outcome",
        ]
    );
    assert_eq!(
        missing[0]["count"],
        json!({"label": "calculated", "value": 0})
    );
    assert_eq!(
        missing[1]["count"],
        json!({"label": "calculated", "value": 1})
    );
    assert!(
        missing
            .iter()
            .all(|row| row["count"]["label"] == "calculated")
    );
    let retry = &report["retry_reconciliation"];
    assert_eq!(
        sorted_keys(retry),
        expected_keys(&RETRY_RECONCILIATION_KEYS),
        "retry_reconciliation exact keys"
    );
    assert_eq!(
        retry["attempts"],
        json!({"label": "calculated", "value": 2})
    );
    assert_eq!(
        retry["initial_attempts"],
        json!({"label": "calculated", "value": 1})
    );
    assert_eq!(
        retry["retry_attempts"],
        json!({"label": "calculated", "value": 0})
    );
    assert_eq!(
        retry["restart_attempts"],
        json!({"label": "calculated", "value": 0})
    );
    assert_eq!(
        retry["handover_attempts"],
        json!({"label": "calculated", "value": 1})
    );
    assert_eq!(
        retry["handover_records"],
        json!({"label": "calculated", "value": 1})
    );
    assert_eq!(
        retry["failover_decisions"],
        json!({"label": "calculated", "value": 1})
    );
    assert_eq!(
        retry["failure_outcomes"],
        json!({"label": "calculated", "value": 1})
    );
    assert_eq!(
        retry["restart_recoveries"],
        json!({"label": "calculated", "value": 0})
    );
    assert_eq!(
        retry["retrying_transitions"],
        json!({"label": "calculated", "value": 0})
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
    assert_eq!(
        report["compression_signals"],
        json!({"label": "calculated", "value": 0})
    );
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
    assert!(text.contains("impkeeper usage report (telemetry contract 9)"));
    assert!(text.contains("elapsed_seconds: calculated=200"));
    assert!(text.contains("compression_signals: calculated=0"));
    assert!(text.contains("requested_effort: unknown"));
    assert!(!text.contains("requested_effort: 0"));
    assert!(text.contains("  unknown: records=1 input=unknown output=unknown"));
    assert!(text.contains("EUR pricing-2026-12 provider_reported records=1 cost_micros=7500000"));
    assert!(text.contains("USD pricing-usd measured records=1 cost_micros=5"));
    assert!(text.contains("task_outcome: measured=completed"));
    assert!(text.contains("missing_evidence:"));
    assert!(text.contains("  attempt_without_close: calculated=0"));
    assert!(text.contains("  attempt_without_step_outcome: calculated=1"));
    assert!(text.contains("  effect_without_result: calculated=0"));
    assert!(text.contains("  handover_attempt_without_record: calculated=0"));
    assert!(text.contains("  handover_record_without_attempt: calculated=0"));
    assert!(text.contains("  task_without_terminal_outcome: calculated=0"));
    assert!(text.contains("retry_reconciliation:"));
    assert!(text.contains("  initial_attempts: calculated=1"));
    assert!(text.contains("  retry_attempts: calculated=0"));
    assert!(text.contains("  restart_attempts: calculated=0"));
    assert!(text.contains("  handover_attempts: calculated=1"));
    assert!(text.contains("  handover_records: calculated=1"));
    assert!(text.contains("  failover_decisions: calculated=1"));
    assert!(text.contains("  failure_outcomes: calculated=1"));
    assert!(text.contains("  restart_recoveries: calculated=0"));
    assert!(text.contains("  retrying_transitions: calculated=0"));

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
    assert_eq!(trace["contract_version"], 9);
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
    assert!(text.contains("impkeeper task trace (telemetry contract 9)"));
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
    assert_eq!(report["contract_version"], 9);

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
    assert_eq!(export["contract_version"], 9);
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
        .execute("DELETE FROM schema_migrations WHERE version = 51", [])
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
    assert_eq!(dry_report["contract_version"], 9);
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
            PROJECT,
            "--task",
            TASK,
            "--before",
            "-1",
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
    // Confirmed-execution refusals write no audit row and leave the retention
    // floor unchanged.
    for (project, task, label) in [
        ("project-b", TASK, "project_mismatch"),
        (PROJECT, "missing-task", "task_not_found"),
    ] {
        assert_failure(
            &run(&[
                "telemetry-prune",
                "--db",
                db_arg,
                "--project",
                project,
                "--task",
                task,
                "--before",
                &bound,
                "--confirm",
                "--json",
            ]),
            label,
        );
    }
    assert_eq!(db_audit_rows(&db_path).len(), 0);
    assert_eq!(db_row_count(&db_path, "retention_floor"), 0);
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
    assert_eq!(db_audit_rows(&bound_path).len(), 0);
    assert_eq!(db_row_count(&bound_path, "retention_floor"), 0);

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
    assert_eq!(db_audit_rows(&prefix_path).len(), 0);
    assert_eq!(db_row_count(&prefix_path, "retention_floor"), 0);
}

fn db_file_state(path: &Path) -> (Vec<u8>, bool, bool) {
    let bytes = std::fs::read(path).expect("read database bytes");
    let wal = PathBuf::from(format!("{}-wal", path.display())).exists();
    let shm = PathBuf::from(format!("{}-shm", path.display())).exists();
    (bytes, wal, shm)
}

fn db_journal_mode(path: &Path) -> String {
    Connection::open(path)
        .expect("probe")
        .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
        .expect("journal mode")
        .to_ascii_lowercase()
}

fn db_event_count(path: &Path) -> i64 {
    Connection::open(path)
        .expect("probe")
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .expect("count events")
}

fn db_row_count(path: &Path, table: &str) -> i64 {
    Connection::open(path)
        .expect("probe")
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("count rows")
}

fn db_audit_rows(path: &Path) -> Vec<(String, String, String, String, String)> {
    let conn = Connection::open(path).expect("probe");
    let mut stmt = conn
        .prepare(
            "SELECT actor, action, target, outcome, detail_json
             FROM audit_log ORDER BY seq ASC",
        )
        .expect("audit statement");
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .expect("audit rows");
    rows.collect::<Result<Vec<_>, _>>()
        .expect("collect audit rows")
}

fn verify_audit_chain(path: &Path) {
    let audit = AuditLog::open_existing(path, std::sync::Arc::new(SystemClock))
        .expect("open existing audit database");
    audit.verify_chain().expect("audit chain verifies");
}

fn insert_tampered_audit_row(path: &Path, created_at: i64) {
    Connection::open(path)
        .expect("probe")
        .execute(
            "INSERT INTO audit_log
             (project_id, actor, action, target, outcome, detail_json, created_at, prev_hash, hash, schema_version)
             VALUES ('project-a', 'tamper', 'blocked_action', 'tampered-target', 'tampered', '{}', ?1, ?2, ?3, 1)",
            rusqlite::params![created_at, "0".repeat(64), "1".repeat(64)],
        )
        .expect("insert tampered audit row");
}

#[test]
fn retention_policy_cli_sets_shows_and_clears_with_audit_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let events_before = db_event_count(&db_path);
    assert_eq!(db_row_count(&db_path, "telemetry_retention_policies"), 0);
    assert_eq!(db_audit_rows(&db_path).len(), 0);

    // --show on an empty policy is read-only and prints null.
    let show = json_stdout(&run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--show",
        "--json",
    ]));
    assert_eq!(
        sorted_keys(&show),
        expected_keys(&["contract_version", "project_id", "policy"])
    );
    assert_eq!(show["contract_version"], 9);
    assert_eq!(show["project_id"], PROJECT);
    assert!(show["policy"].is_null());
    let human = run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--show",
    ]);
    assert_eq!(human.status.code(), Some(0));
    let text = stdout_text(&human);
    assert!(text.contains("impkeeper retention policy (telemetry contract 9)"));
    assert!(text.contains("project: project-a"));
    assert!(text.contains("policy: none"));
    assert!(!text.contains("max_event_age_seconds"));
    assert_eq!(db_row_count(&db_path, "telemetry_retention_policies"), 0);
    assert_eq!(db_audit_rows(&db_path).len(), 0);

    // --set creates version 1 and appends one metadata-only policy_change row.
    let set = json_stdout(&run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--set",
        "3600",
        "--json",
    ]));
    assert_eq!(
        sorted_keys(&set),
        expected_keys(&["contract_version", "project_id", "policy"])
    );
    assert_eq!(set["contract_version"], 9);
    assert_eq!(
        sorted_keys(&set["policy"]),
        expected_keys(&["max_event_age_seconds", "policy_version", "updated_at"])
    );
    assert_eq!(set["policy"]["max_event_age_seconds"], 3600);
    assert_eq!(set["policy"]["policy_version"], 1);
    let updated_at = set["policy"]["updated_at"].as_i64().expect("updated_at");
    assert!(updated_at > 0);
    let rows = db_audit_rows(&db_path);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "operator");
    assert_eq!(rows[0].1, "policy_change");
    assert_eq!(rows[0].2, "telemetry_retention_policy");
    assert_eq!(rows[0].3, "set");
    assert_eq!(
        serde_json::from_str::<Value>(&rows[0].4).expect("detail"),
        json!({"max_event_age_seconds": 3600, "policy_version": 1})
    );
    verify_audit_chain(&db_path);

    // Human --show prints the stored policy lines.
    let human = run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--show",
    ]);
    assert_eq!(human.status.code(), Some(0));
    let text = stdout_text(&human);
    assert!(text.contains("max_event_age_seconds: 3600"));
    assert!(text.contains("policy_version: 1"));
    assert!(text.contains(&format!("updated_at: {updated_at}")));
    assert!(!text.contains("policy: none"));

    // Re-setting increments policy_version and appends the next audit row.
    let re_set = json_stdout(&run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--set",
        "7200",
        "--json",
    ]));
    assert_eq!(re_set["policy"]["max_event_age_seconds"], 7200);
    assert_eq!(re_set["policy"]["policy_version"], 2);
    assert!(re_set["policy"]["updated_at"].as_i64().expect("updated_at") >= updated_at);
    let rows = db_audit_rows(&db_path);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].3, "set");
    assert_eq!(
        serde_json::from_str::<Value>(&rows[1].4).expect("detail"),
        json!({"max_event_age_seconds": 7200, "policy_version": 2})
    );
    verify_audit_chain(&db_path);

    // --clear appends the cleared row with the cleared version, then deletes.
    let cleared = json_stdout(&run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--clear",
        "--json",
    ]));
    assert_eq!(
        sorted_keys(&cleared),
        expected_keys(&["contract_version", "project_id", "policy"])
    );
    assert!(cleared["policy"].is_null());
    assert_eq!(db_row_count(&db_path, "telemetry_retention_policies"), 0);
    let rows = db_audit_rows(&db_path);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].1, "policy_change");
    assert_eq!(rows[2].2, "telemetry_retention_policy");
    assert_eq!(rows[2].3, "cleared");
    assert_eq!(
        serde_json::from_str::<Value>(&rows[2].4).expect("detail"),
        json!({"policy_version": 2})
    );
    verify_audit_chain(&db_path);

    // Clearing when no policy exists writes no audit row and makes no change.
    let cleared_again = json_stdout(&run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--clear",
        "--json",
    ]));
    assert!(cleared_again["policy"].is_null());
    assert_eq!(db_audit_rows(&db_path).len(), 3);
    let show = json_stdout(&run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--show",
        "--json",
    ]));
    assert!(show["policy"].is_null());
    assert_eq!(db_event_count(&db_path), events_before);
    assert_eq!(db_row_count(&db_path, "retention_floor"), 0);
}

#[test]
fn retention_policy_cli_refuses_invalid_inputs_and_missing_schema() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");

    // Read order: identity, --set bounds, database, schema.
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            db_arg,
            "--project",
            "bad project!",
            "--set",
            "0",
            "--json",
        ]),
        "telemetry_identity",
    );
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--set",
            "0",
            "--json",
        ]),
        "telemetry_limit",
    );
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--set",
            "-1",
            "--json",
        ]),
        "telemetry_limit",
    );
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--set",
            "315360001",
            "--json",
        ]),
        "telemetry_limit",
    );
    let missing = dir.path().join("missing.sqlite");
    let missing_arg = missing.to_str().expect("path");
    // Bounds fail before the database check.
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            missing_arg,
            "--project",
            PROJECT,
            "--set",
            "0",
            "--json",
        ]),
        "telemetry_limit",
    );
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            missing_arg,
            "--project",
            PROJECT,
            "--show",
            "--json",
        ]),
        "telemetry_database",
    );
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            missing_arg,
            "--project",
            PROJECT,
            "--set",
            "3600",
            "--json",
        ]),
        "telemetry_database",
    );
    assert!(!missing.exists());

    // Clap usage errors: none or more than one action, non-numeric value.
    for args in [
        vec!["retention-policy", "--db", db_arg, "--project", PROJECT],
        vec![
            "retention-policy",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--set",
            "3600",
            "--clear",
        ],
        vec![
            "retention-policy",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--show",
            "--clear",
        ],
        vec![
            "retention-policy",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--set",
            "abc",
        ],
    ] {
        assert_eq!(run(&args).status.code(), Some(2), "{args:?}");
    }
    assert_eq!(db_row_count(&db_path, "telemetry_retention_policies"), 0);
    assert_eq!(db_audit_rows(&db_path).len(), 0);

    // A valid SQLite file without schema_migrations, a downgraded schema
    // marker and missing tables all fail closed with telemetry_schema.
    let no_schema_dir = tempfile::tempdir().expect("tempdir");
    let no_schema_path = no_schema_dir.path().join("no-schema.sqlite");
    Connection::open(&no_schema_path)
        .expect("open")
        .execute("CREATE TABLE unrelated (id INTEGER)", [])
        .expect("create unrelated table");
    let no_schema_arg = no_schema_path.to_str().expect("path");
    for action in [&["--show"][..], &["--set", "3600"][..], &["--clear"][..]] {
        let mut args = vec![
            "retention-policy",
            "--db",
            no_schema_arg,
            "--project",
            PROJECT,
        ];
        args.extend_from_slice(action);
        args.push("--json");
        assert_failure(&run(&args), "telemetry_schema");
    }

    let mismatch_dir = tempfile::tempdir().expect("tempdir");
    let mismatch_path = build_sparse_fixture(&mismatch_dir);
    Connection::open(&mismatch_path)
        .expect("open")
        .execute("DELETE FROM schema_migrations WHERE version = 51", [])
        .expect("downgrade schema marker");
    let mismatch_arg = mismatch_path.to_str().expect("path");
    for action in [&["--show"][..], &["--set", "3600"][..], &["--clear"][..]] {
        let mut args = vec![
            "retention-policy",
            "--db",
            mismatch_arg,
            "--project",
            PROJECT,
        ];
        args.extend_from_slice(action);
        args.push("--json");
        assert_failure(&run(&args), "telemetry_schema");
    }
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            mismatch_arg,
            "--project",
            PROJECT,
            "--task",
            "only-task",
            "--policy",
            "--json",
        ]),
        "telemetry_schema",
    );

    let table_dir = tempfile::tempdir().expect("tempdir");
    let table_path = build_fixture(&table_dir);
    Connection::open(&table_path)
        .expect("open")
        .execute("DROP TABLE telemetry_retention_policies", [])
        .expect("drop policy table");
    let table_arg = table_path.to_str().expect("path");
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            table_arg,
            "--project",
            PROJECT,
            "--show",
            "--json",
        ]),
        "telemetry_schema",
    );
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            table_arg,
            "--project",
            PROJECT,
            "--set",
            "3600",
            "--json",
        ]),
        "telemetry_schema",
    );
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            table_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--policy",
            "--json",
        ]),
        "telemetry_schema",
    );

    let audit_dir = tempfile::tempdir().expect("tempdir");
    let audit_path = build_fixture(&audit_dir);
    Connection::open(&audit_path)
        .expect("open")
        .execute("DROP TABLE audit_log", [])
        .expect("drop audit log");
    let audit_arg = audit_path.to_str().expect("path");
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            audit_arg,
            "--project",
            PROJECT,
            "--show",
            "--json",
        ]),
        "telemetry_schema",
    );
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            audit_arg,
            "--project",
            PROJECT,
            "--set",
            "3600",
            "--json",
        ]),
        "telemetry_schema",
    );
}

#[test]
fn retention_policy_refusals_and_absent_clear_leave_database_untouched() {
    // Schema-mismatch refusal: --set/--clear never open the database
    // read-write before the schema guard, so the journal mode and file bytes
    // stay unchanged.
    let mismatch_dir = tempfile::tempdir().expect("tempdir");
    let mismatch_path = build_sparse_fixture(&mismatch_dir);
    Connection::open(&mismatch_path)
        .expect("open")
        .execute("DELETE FROM schema_migrations WHERE version = 51", [])
        .expect("downgrade schema marker");
    {
        let conn = Connection::open(&mismatch_path).expect("probe");
        let mode: String = conn
            .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
            .expect("switch to delete journal");
        assert_eq!(mode.to_ascii_lowercase(), "delete");
    }
    let mismatch_arg = mismatch_path.to_str().expect("path");
    let before = db_file_state(&mismatch_path);
    for action in [&["--set", "3600"][..], &["--clear"][..]] {
        let mut args = vec![
            "retention-policy",
            "--db",
            mismatch_arg,
            "--project",
            PROJECT,
        ];
        args.extend_from_slice(action);
        args.push("--json");
        assert_failure(&run(&args), "telemetry_schema");
        assert_eq!(db_file_state(&mismatch_path), before, "{action:?}");
        assert_eq!(db_journal_mode(&mismatch_path), "delete", "{action:?}");
    }

    // Tampered stored policy refusal: --clear leaves the row, journal mode and
    // file bytes unchanged.
    let tamper_dir = tempfile::tempdir().expect("tempdir");
    let tamper_path = build_fixture(&tamper_dir);
    let tamper_arg = tamper_path.to_str().expect("path");
    let set = json_stdout(&run(&[
        "retention-policy",
        "--db",
        tamper_arg,
        "--project",
        PROJECT,
        "--set",
        "3600",
        "--json",
    ]));
    assert_eq!(set["policy"]["policy_version"], 1);
    {
        let conn = Connection::open(&tamper_path).expect("probe");
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .expect("ignore check constraints");
        conn.execute(
            "UPDATE telemetry_retention_policies SET max_event_age_seconds = 0 WHERE project_id = ?1",
            rusqlite::params![PROJECT],
        )
        .expect("tamper stored policy");
        conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
            .expect("restore checks");
        let mode: String = conn
            .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
            .expect("switch to delete journal");
        assert_eq!(mode.to_ascii_lowercase(), "delete");
    }
    let before = db_file_state(&tamper_path);
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            tamper_arg,
            "--project",
            PROJECT,
            "--clear",
            "--json",
        ]),
        "telemetry_policy",
    );
    assert_eq!(db_file_state(&tamper_path), before);
    assert_eq!(db_journal_mode(&tamper_path), "delete");
    let policy_rows: i64 = Connection::open(&tamper_path)
        .expect("probe")
        .query_row(
            "SELECT COUNT(*) FROM telemetry_retention_policies WHERE project_id = ?1",
            rusqlite::params![PROJECT],
            |row| row.get(0),
        )
        .expect("count policy rows");
    assert_eq!(policy_rows, 1);

    // Clearing when no policy exists succeeds without opening the database
    // read-write.
    let absent_dir = tempfile::tempdir().expect("tempdir");
    let absent_path = build_fixture(&absent_dir);
    {
        let conn = Connection::open(&absent_path).expect("probe");
        let mode: String = conn
            .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
            .expect("switch to delete journal");
        assert_eq!(mode.to_ascii_lowercase(), "delete");
    }
    let absent_arg = absent_path.to_str().expect("path");
    let before = db_file_state(&absent_path);
    let cleared = json_stdout(&run(&[
        "retention-policy",
        "--db",
        absent_arg,
        "--project",
        PROJECT,
        "--clear",
        "--json",
    ]));
    assert!(cleared["policy"].is_null());
    assert_eq!(db_file_state(&absent_path), before);
    assert_eq!(db_journal_mode(&absent_path), "delete");
}

#[test]
fn telemetry_prune_policy_mode_resolves_bound_and_audits_confirmed_deletion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");
    let events_before = db_event_count(&db_path);
    let audits_before = db_audit_rows(&db_path).len();

    // No stored policy: --policy fails closed, leaves events untouched and
    // writes no audit row.
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--policy",
            "--json",
        ]),
        "telemetry_policy_missing",
    );
    assert_eq!(db_event_count(&db_path), events_before);
    assert_eq!(db_audit_rows(&db_path).len(), audits_before);

    // --before and --policy are mutually exclusive and one is required.
    assert_eq!(
        run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--policy",
            "--before",
            "100",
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
        ])
        .status
        .code(),
        Some(2)
    );

    // A ten-year policy resolves its bound from the system clock before the
    // fixture events, so nothing is eligible and no audit row is written.
    let set_old = json_stdout(&run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--set",
        "315360000",
        "--json",
    ]));
    assert_eq!(set_old["policy"]["policy_version"], 1);
    let audits_after_set = db_audit_rows(&db_path).len();
    let now_before = SystemClock.now_unix_seconds();
    let old_bound = json_stdout(&run(&[
        "telemetry-prune",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--policy",
        "--json",
    ]));
    let now_after = SystemClock.now_unix_seconds();
    assert_eq!(
        sorted_keys(&old_bound),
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
            "retention_floor_min_seq",
        ])
    );
    assert_eq!(old_bound["contract_version"], 9);
    assert_eq!(old_bound["dry_run"], true);
    let resolved = old_bound["before_unix_seconds"]
        .as_i64()
        .expect("resolved bound");
    assert!(
        resolved >= now_before - 315_360_000 - 5 && resolved <= now_after - 315_360_000 + 5,
        "resolved bound {resolved} outside system clock window"
    );
    assert!(resolved < T);
    assert_eq!(old_bound["eligible_events"], 0);
    assert_eq!(old_bound["pruned_events"], 0);
    assert!(old_bound["cutoff_seq"].is_null());
    assert!(old_bound["retention_floor_min_seq"].is_null());
    assert_eq!(db_audit_rows(&db_path).len(), audits_after_set);
    assert_eq!(db_event_count(&db_path), events_before);

    // A one-second policy makes every fixture event eligible; the dry-run stays
    // read-only with no audit row and no deletion.
    let set_fresh = json_stdout(&run(&[
        "retention-policy",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--set",
        "1",
        "--json",
    ]));
    assert_eq!(set_fresh["policy"]["policy_version"], 2);
    let audits_after_set = db_audit_rows(&db_path).len();
    let dry = json_stdout(&run(&[
        "telemetry-prune",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--policy",
        "--json",
    ]));
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["eligible_events"], events_before);
    assert_eq!(dry["pruned_events"], 0);
    assert!(dry["before_unix_seconds"].as_i64().expect("bound") > T + 200);
    assert!(
        dry["cutoff_seq"].as_u64().expect("cutoff")
            >= dry["eligible_events"].as_u64().expect("eligible")
    );
    assert!(dry["retention_floor_min_seq"].is_null());
    assert_eq!(db_audit_rows(&db_path).len(), audits_after_set);
    assert_eq!(db_event_count(&db_path), events_before);
    assert_eq!(db_row_count(&db_path, "retention_floor"), 0);

    // Confirming appends exactly one metadata-only telemetry_prune audit row
    // before the bounded deletion; the chain verifies afterwards.
    let confirmed = json_stdout(&run(&[
        "telemetry-prune",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--policy",
        "--confirm",
        "--json",
    ]));
    assert_eq!(confirmed["dry_run"], false);
    assert_eq!(confirmed["eligible_events"], events_before);
    assert_eq!(confirmed["pruned_events"], events_before);
    assert_eq!(confirmed["cutoff_seq"], dry["cutoff_seq"]);
    assert_eq!(
        confirmed["retention_floor_min_seq"],
        confirmed["cutoff_seq"]
    );
    let dry_bound = dry["before_unix_seconds"].as_i64().expect("dry bound");
    let confirmed_bound = confirmed["before_unix_seconds"]
        .as_i64()
        .expect("confirmed bound");
    assert!(dry_bound > T + 200);
    assert!(confirmed_bound > T + 200);
    assert!(
        (confirmed_bound - dry_bound).abs() <= 5,
        "system-clock bounds drifted: dry={dry_bound} confirmed={confirmed_bound}"
    );
    assert!(confirmed["eligible_cost_evidence"].as_u64().expect("cost") > 0);
    assert_eq!(db_event_count(&db_path), 0);
    let rows = db_audit_rows(&db_path);
    assert_eq!(rows.len(), audits_after_set + 1);
    let last = rows.last().expect("telemetry_prune audit row");
    assert_eq!(last.0, "operator");
    assert_eq!(last.1, "telemetry_prune");
    assert_eq!(last.2, TASK);
    assert_eq!(last.3, "confirmed");
    let detail: Value = serde_json::from_str(&last.4).expect("audit detail");
    assert_eq!(
        sorted_keys(&detail),
        expected_keys(&[
            "before_unix_seconds",
            "eligible_events",
            "eligible_cost_evidence",
            "cutoff_seq",
        ])
    );
    assert_eq!(
        detail["before_unix_seconds"],
        confirmed["before_unix_seconds"]
    );
    assert_eq!(detail["eligible_events"], confirmed["eligible_events"]);
    assert_eq!(
        detail["eligible_cost_evidence"],
        confirmed["eligible_cost_evidence"]
    );
    assert_eq!(detail["cutoff_seq"], confirmed["cutoff_seq"]);
    assert!(!last.4.contains("prompt"));
    assert!(!last.4.contains("note"));
    verify_audit_chain(&db_path);
}

#[test]
fn telemetry_policy_and_audit_rows_fail_closed_and_keep_canaries_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db_arg = db_path.to_str().expect("path");

    // A canary in an invalid identity fails before any database write.
    let canary_identity = format!("bad {CANARY}");
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            db_arg,
            "--project",
            &canary_identity,
            "--set",
            "100",
            "--json",
        ]),
        "telemetry_identity",
    );
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            db_arg,
            "--project",
            &canary_identity,
            "--task",
            TASK,
            "--policy",
            "--json",
        ]),
        "telemetry_identity",
    );
    assert_eq!(db_row_count(&db_path, "telemetry_retention_policies"), 0);
    assert_eq!(db_audit_rows(&db_path).len(), 0);

    // A broken audit chain aborts the policy set with telemetry_audit and
    // leaves no policy row; --show still reads without touching the chain.
    let broken_dir = tempfile::tempdir().expect("tempdir");
    let broken_path = build_fixture(&broken_dir);
    let broken_arg = broken_path.to_str().expect("path");
    insert_tampered_audit_row(&broken_path, 1);
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            broken_arg,
            "--project",
            PROJECT,
            "--set",
            "3600",
            "--json",
        ]),
        "telemetry_audit",
    );
    assert_eq!(
        db_row_count(&broken_path, "telemetry_retention_policies"),
        0
    );
    let show = json_stdout(&run(&[
        "retention-policy",
        "--db",
        broken_arg,
        "--project",
        PROJECT,
        "--show",
        "--json",
    ]));
    assert!(show["policy"].is_null());

    // A broken audit chain aborts --clear with telemetry_audit and leaves the
    // stored policy row unchanged.
    let clear_dir = tempfile::tempdir().expect("tempdir");
    let clear_path = build_fixture(&clear_dir);
    let clear_arg = clear_path.to_str().expect("path");
    let stored = json_stdout(&run(&[
        "retention-policy",
        "--db",
        clear_arg,
        "--project",
        PROJECT,
        "--set",
        "3600",
        "--json",
    ]));
    assert_eq!(stored["policy"]["policy_version"], 1);
    insert_tampered_audit_row(&clear_path, 2);
    assert_failure(
        &run(&[
            "retention-policy",
            "--db",
            clear_arg,
            "--project",
            PROJECT,
            "--clear",
            "--json",
        ]),
        "telemetry_audit",
    );
    assert_eq!(db_row_count(&clear_path, "telemetry_retention_policies"), 1);
    let unchanged = json_stdout(&run(&[
        "retention-policy",
        "--db",
        clear_arg,
        "--project",
        PROJECT,
        "--show",
        "--json",
    ]));
    assert_eq!(unchanged["policy"], stored["policy"]);

    // A broken chain on a confirmed prune aborts with telemetry_audit after
    // the audit-first append and leaves the events and floor untouched.
    let prune_dir = tempfile::tempdir().expect("tempdir");
    let prune_path = build_fixture(&prune_dir);
    let prune_arg = prune_path.to_str().expect("path");
    let set = json_stdout(&run(&[
        "retention-policy",
        "--db",
        prune_arg,
        "--project",
        PROJECT,
        "--set",
        "1",
        "--json",
    ]));
    assert_eq!(set["policy"]["policy_version"], 1);
    let events_before = db_event_count(&prune_path);
    let audits_before = db_audit_rows(&prune_path).len();
    insert_tampered_audit_row(&prune_path, 2);
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            prune_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--policy",
            "--confirm",
            "--json",
        ]),
        "telemetry_audit",
    );
    assert_eq!(db_event_count(&prune_path), events_before);
    assert_eq!(db_row_count(&prune_path, "retention_floor"), 0);
    assert_eq!(db_audit_rows(&prune_path).len(), audits_before + 2);

    // A tampered stored policy row fails closed with telemetry_policy.
    let tamper_dir = tempfile::tempdir().expect("tempdir");
    let tamper_path = build_fixture(&tamper_dir);
    let tamper_arg = tamper_path.to_str().expect("path");
    let set = json_stdout(&run(&[
        "retention-policy",
        "--db",
        tamper_arg,
        "--project",
        PROJECT,
        "--set",
        "100",
        "--json",
    ]));
    assert_eq!(set["policy"]["policy_version"], 1);
    {
        let conn = Connection::open(&tamper_path).expect("probe");
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .expect("ignore check constraints");
        conn.execute(
            "UPDATE telemetry_retention_policies SET max_event_age_seconds = 0 WHERE project_id = ?1",
            rusqlite::params![PROJECT],
        )
        .expect("tamper stored policy");
    }
    for action in [&["--show"][..], &["--set", "3600"][..], &["--clear"][..]] {
        let mut args = vec!["retention-policy", "--db", tamper_arg, "--project", PROJECT];
        args.extend_from_slice(action);
        args.push("--json");
        assert_failure(&run(&args), "telemetry_policy");
    }
    assert_failure(
        &run(&[
            "telemetry-prune",
            "--db",
            tamper_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--policy",
            "--json",
        ]),
        "telemetry_policy",
    );

    // Canary absence across policy, audit and database/WAL bytes.
    let scan_dir = tempfile::tempdir().expect("tempdir");
    let scan_path = build_fixture(&scan_dir);
    let scan_arg = scan_path.to_str().expect("path");
    let set = json_stdout(&run(&[
        "retention-policy",
        "--db",
        scan_arg,
        "--project",
        PROJECT,
        "--set",
        "1",
        "--json",
    ]));
    assert_eq!(set["policy"]["policy_version"], 1);
    let confirmed = json_stdout(&run(&[
        "telemetry-prune",
        "--db",
        scan_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--policy",
        "--confirm",
        "--json",
    ]));
    assert!(confirmed["pruned_events"].as_u64().expect("pruned") > 0);
    // Keep one writable connection open with a write so the WAL file exists.
    let mut holder = Database::open(&scan_path).expect("wal holder");
    let scan_clock = StepClock::new(T);
    holder
        .create_task(PROJECT, "wal-task", &scan_clock, &Redactor::empty())
        .expect("wal write");
    let wal_path = PathBuf::from(format!("{}-wal", scan_path.display()));
    assert!(wal_path.is_file(), "expected WAL file for byte scan");
    assert!(!contains_bytes(&scan_path, CANARY));
    assert!(!contains_bytes(&wal_path, CANARY));
    for row in db_audit_rows(&scan_path) {
        assert!(!row.0.contains(CANARY));
        assert!(!row.2.contains(CANARY));
        assert!(!row.4.contains(CANARY));
    }
    for row in db_retention_policy_dump(&scan_path) {
        assert!(!row.contains(CANARY));
    }
    drop(holder);
}

fn db_retention_policy_dump(path: &Path) -> Vec<String> {
    let conn = Connection::open(path).expect("probe");
    let mut stmt = conn
        .prepare("SELECT project_id FROM telemetry_retention_policies ORDER BY project_id")
        .expect("policy statement");
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .expect("policy rows");
    rows.collect::<Result<Vec<_>, _>>().expect("collect policy")
}

#[test]
fn analytics_report_prints_labelled_model_read_only_and_refuses_fail_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db = db_path.to_str().expect("utf8 path");
    let end = (T + 1000).to_string();
    let start = T.to_string();
    let base = [
        "analytics-report",
        "--db",
        db,
        "--project",
        PROJECT,
        "--window-start",
        &start,
        "--window-end",
        &end,
    ];
    let bytes_before = std::fs::read(&db_path).expect("read db");

    let json_output = run(&[&base[..], &["--json"]].concat());
    let model = json_stdout(&json_output);
    assert_eq!(model["contract_version"], 9);
    assert_eq!(model["comparison"], Value::Null);
    assert_eq!(
        model["categories"].as_array().expect("categories").len(),
        11
    );
    assert_eq!(
        sorted_keys(&model["categories"][0]),
        expected_keys(&["category", "metrics", "breakdown", "truncated"])
    );

    let human = run(&[&base[..], &["--filter", "task_status=completed"]].concat());
    assert_eq!(human.status.code(), Some(0), "{}", stderr_text(&human));
    let text = stdout_text(&human);
    assert!(text.starts_with("impkeeper analytics report (telemetry contract 9)\n"));
    assert!(text.contains("filters: task_status=completed"));
    assert!(text.contains("  tasks_completed (count): calculated=1\n"));

    for (extra, label) in [
        (&["--filter", "agent=x"][..], "telemetry_analytics_filter"),
        (
            &["--filter", "model=bad/model"][..],
            "telemetry_analytics_filter",
        ),
        (&["--filter", "bogus=x"][..], "telemetry_analytics_filter"),
        (&["--filter", "task_status"][..], "telemetry_analytics"),
        (
            &["--comparison-start", "0", "--comparison-end", &end][..],
            "telemetry_analytics",
        ),
    ] {
        let refused = run(&[&base[..], extra].concat());
        assert_failure(&refused, label);
        assert!(refused.stdout.is_empty());
    }
    let usage = run(&[&base[..], &["--comparison-start", "0"]].concat());
    assert_eq!(usage.status.code(), Some(2));

    let missing = dir.path().join("missing.sqlite");
    let mut args = base;
    args[2] = missing.to_str().expect("utf8 path");
    assert_failure(&run(&args), "telemetry_database");
    assert!(!missing.exists());

    assert_eq!(std::fs::read(&db_path).expect("read db"), bytes_before);
    for output in [&json_output, &human] {
        assert!(!stdout_text(output).contains(CANARY));
        assert!(!stderr_text(output).contains(CANARY));
    }
    assert!(!contains_bytes(&db_path, CANARY));

    // A stored canary-shaped value in a tampered row is refused fail-closed by
    // the real CLI process and never echoed to stdout or stderr.
    let tampered_path = dir.path().join("analytics-tampered.sqlite");
    std::fs::copy(&db_path, &tampered_path).expect("copy db");
    {
        let conn = Connection::open(&tampered_path).expect("open tampered");
        let injected = format!("{{\"to\":\"completed\",\"reason\":\"{CANARY} extra\"}}");
        let updated = conn
            .execute(
                "UPDATE events SET payload_json = ?1 WHERE project_id = ?2 AND type = 'task_status_changed'",
                rusqlite::params![injected, PROJECT],
            )
            .expect("tamper event");
        assert!(updated > 0);
    }
    let tampered = tampered_path.to_str().expect("utf8 path");
    let refused = run(&[
        "analytics-report",
        "--db",
        tampered,
        "--project",
        PROJECT,
        "--window-start",
        start.as_str(),
        "--window-end",
        end.as_str(),
    ]);
    assert_failure(&refused, "telemetry_payload");
    assert!(refused.stdout.is_empty());
    assert!(!stdout_text(&refused).contains(CANARY));
    assert!(!stderr_text(&refused).contains(CANARY));
}

#[test]
fn analytics_report_exports_redacted_model_and_refuses_canary_output() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let db = db_path.to_str().expect("utf8 path");
    let end = (T + 1000).to_string();
    let start = T.to_string();
    let base = [
        "analytics-report",
        "--db",
        db,
        "--project",
        PROJECT,
        "--window-start",
        &start,
        "--window-end",
        &end,
    ];
    let bytes_before = std::fs::read(&db_path).expect("read db");

    // JSON stdout and the export file carry the same model; the export is the
    // compact single-line contract record (no trailing newline).
    let export_path = dir.path().join("analytics-export.json");
    let export_text = export_path.to_str().expect("utf8");
    let exported = run(&[&base[..], &["--json", "--export", export_text]].concat());
    assert_eq!(
        exported.status.code(),
        Some(0),
        "{}",
        stderr_text(&exported)
    );
    let model = json_stdout(&exported);
    let export_bytes = std::fs::read(&export_path).expect("export bytes");
    assert!(!export_bytes.contains(&b'\n'));
    let stdout_bytes = exported.stdout.strip_suffix(b"\n").expect("newline");
    assert_eq!(export_bytes, stdout_bytes);
    let export_value: Value = serde_json::from_slice(&export_bytes).expect("export json");
    assert_eq!(export_value, model);
    assert_eq!(model["contract_version"], 9);
    assert_eq!(
        sorted_keys(&model),
        expected_keys(&[
            "contract_version",
            "project_id",
            "captured_at",
            "window",
            "comparison",
            "filters",
            "categories",
        ])
    );
    let categories = model["categories"].as_array().expect("categories");
    assert_eq!(categories.len(), 11);
    // Reconcile the model/provider breakdowns and the model filter against the
    // fixture's recorded failover route row (anthropic/claude-fixture).
    let models = categories[2]["breakdown"].as_array().expect("models");
    assert_eq!(models.len(), 1);
    assert_eq!(models[0]["key"], "claude-fixture");
    assert_eq!(models[0]["label"], "calculated");
    assert_eq!(models[0]["value"], 1);
    let providers = categories[3]["breakdown"].as_array().expect("providers");
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0]["key"], "anthropic");
    assert_eq!(providers[0]["value"], 1);
    let filtered = json_stdout(&run(&[
        &base[..],
        &["--json", "--filter", "model=claude-fixture"],
    ]
    .concat()));
    assert_eq!(filtered["filters"].as_array().expect("filters").len(), 1);
    let tasks = filtered["categories"][1]["breakdown"]
        .as_array()
        .expect("tasks");
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["key"], TASK);

    // An existing export target is never overwritten.
    let existing = dir.path().join("existing-analytics.json");
    std::fs::write(&existing, b"keep").expect("existing");
    let existing_text = existing.to_str().expect("utf8");
    let refused = run(&[&base[..], &["--export", existing_text]].concat());
    assert_failure(&refused, "telemetry_export_exists");
    assert!(refused.stdout.is_empty());
    assert_eq!(std::fs::read(&existing).expect("existing bytes"), b"keep");

    // An export write failure returns telemetry_io and leaves no partial file.
    let missing_parent = dir.path().join("absent-dir").join("analytics-export.json");
    let failed = run(&[
        &base[..],
        &["--export", missing_parent.to_str().expect("utf8 path")],
    ]
    .concat());
    assert_failure(&failed, "telemetry_io");
    assert!(failed.stdout.is_empty());
    assert!(!missing_parent.exists());

    // A safe canary leaves output and export unchanged, and the canary stored
    // through the fixture redactor is absent from the export, database and WAL.
    let clean_path = dir.path().join("clean-canary-analytics.json");
    let clean_text = clean_path.to_str().expect("utf8");
    let clean = run(&[
        &base[..],
        &[
            "--json",
            "--canary",
            "safe-analytics-canary",
            "--export",
            clean_text,
        ],
    ]
    .concat());
    assert_eq!(clean.status.code(), Some(0), "{}", stderr_text(&clean));
    let clean_value = json_stdout(&clean);
    assert_eq!(clean_value["categories"], model["categories"]);
    assert_eq!(clean_value["filters"], model["filters"]);
    let clean_bytes = std::fs::read(&clean_path).expect("clean export");
    let clean_stdout_bytes = clean.stdout.strip_suffix(b"\n").expect("newline");
    assert_eq!(clean_bytes, clean_stdout_bytes);
    assert!(!stdout_text(&clean).contains(CANARY));
    assert!(!stderr_text(&clean).contains(CANARY));
    assert!(
        !clean_bytes
            .windows(CANARY.len())
            .any(|window| window == CANARY.as_bytes())
    );
    assert!(!contains_bytes(&db_path, CANARY));
    let wal = db_path.with_extension("sqlite-wal");
    if wal.is_file() {
        assert!(!contains_bytes(&wal, CANARY));
    }

    // Positive control: the canary is stored as a route model token, so the
    // model and export would contain it without the canary guard.
    let positive_path = dir.path().join("analytics-positive.sqlite");
    std::fs::copy(&db_path, &positive_path).expect("copy");
    {
        let conn = Connection::open(&positive_path).expect("open positive");
        let updated = conn
            .execute(
                "UPDATE failover_decisions SET selected_model = ?1 WHERE project_id = ?2",
                rusqlite::params![CANARY, PROJECT],
            )
            .expect("plant canary model");
        assert!(updated > 0);
    }
    let positive = positive_path.to_str().expect("utf8");
    let positive_base = [
        "analytics-report",
        "--db",
        positive,
        "--project",
        PROJECT,
        "--window-start",
        &start,
        "--window-end",
        &end,
    ];
    let unguarded = run(&[&positive_base[..], &["--json"]].concat());
    assert_eq!(
        unguarded.status.code(),
        Some(0),
        "{}",
        stderr_text(&unguarded)
    );
    assert!(stdout_text(&unguarded).contains(CANARY));

    for extra in [
        &["--json", "--canary", CANARY][..],
        &["--canary", CANARY][..],
    ] {
        let refused = run(&[&positive_base[..], extra].concat());
        assert_failure(&refused, "telemetry_redaction");
        assert!(refused.stdout.is_empty());
        assert!(!stderr_text(&refused).contains(CANARY));
    }
    let blocked_path = dir.path().join("blocked-analytics.json");
    let blocked_text = blocked_path.to_str().expect("utf8");
    let refused = run(&[
        &positive_base[..],
        &["--json", "--canary", CANARY, "--export", blocked_text],
    ]
    .concat());
    assert_failure(&refused, "telemetry_redaction");
    assert!(refused.stdout.is_empty());
    assert!(!stderr_text(&refused).contains(CANARY));
    assert!(!blocked_path.exists());

    // Malformed and excessive canary values are refused fail-closed.
    let empty = run(&[&base[..], &["--canary", ""]].concat());
    assert_failure(&empty, "telemetry_redaction");
    assert!(empty.stdout.is_empty());
    let many: Vec<String> = (0..17)
        .flat_map(|index| ["--canary".to_string(), format!("canary-{index}")])
        .collect();
    let mut many_args: Vec<&str> = base.to_vec();
    many_args.extend(many.iter().map(String::as_str));
    let refused = run(&many_args);
    assert_failure(&refused, "telemetry_limit");
    assert!(refused.stdout.is_empty());

    assert_eq!(std::fs::read(&db_path).expect("read db"), bytes_before);
}

#[test]
fn usage_report_counts_active_compression_signals_without_signal_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    let clock = StepClock::new(T + 200);
    let empty = Redactor::empty();
    let mut db = Database::open(&db_path).expect("open fixture");
    db.report_compression_incompatibility(
        CompressionSignalDraft {
            project_id: PROJECT,
            task_id: TASK,
            model: "signal-model-token",
            action: "signal-action-token",
            actor: "signal-actor-token",
        },
        &clock,
        &empty,
    )
    .expect("active signal");
    db.report_compression_incompatibility(
        CompressionSignalDraft {
            project_id: PROJECT,
            task_id: TASK,
            model: "cleared-model-token",
            action: "cleared-action-token",
            actor: "cleared-actor-token",
        },
        &clock,
        &empty,
    )
    .expect("cleared signal");
    db.clear_compression_signal(
        PROJECT,
        "cleared-model-token",
        "cleared-action-token",
        "owner-token",
        &clock,
        &empty,
    )
    .expect("clear signal");
    drop(db);

    let db_arg = db_path.to_str().expect("path");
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
    assert_eq!(output.status.code(), Some(0), "{}", stderr_text(&output));
    let report = json_stdout(&output);
    assert_eq!(report["contract_version"], 9);
    assert_eq!(
        report["compression_signals"],
        json!({"label": "calculated", "value": 1})
    );
    let serialized = serde_json::to_string(&report).expect("serialize");
    for token in [
        "signal-model-token",
        "signal-action-token",
        "signal-actor-token",
        "cleared-model-token",
        "cleared-action-token",
    ] {
        assert!(
            !serialized.contains(token),
            "signal text {token} must not appear in the report"
        );
    }
    let human = run(&[
        "usage-report",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
    ]);
    assert_eq!(human.status.code(), Some(0), "{}", stderr_text(&human));
    assert!(stdout_text(&human).contains("compression_signals: calculated=1"));
}

#[test]
fn performance_registry_cli_prints_labelled_records_read_only_and_refuses_fail_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("registry-cli.sqlite");
    let now = SystemClock.now_unix_seconds();
    let clock = StepClock::new(now - 1_000);
    let empty = Redactor::empty();
    let mut db = Database::open_migrated(&db_path, &clock, &mut DeterministicRandom::new(42))
        .expect("open migrated");
    activation::activate_database(&mut db);
    let finish = |db: &mut Database, task: &str, at: i64, completed: bool| {
        clock.at(now - 1_000);
        db.create_task(PROJECT, task, &clock, &empty)
            .expect("create task");
        clock.at(now - 1_000);
        let claim = db
            .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
            .expect("claim")
            .expect("claimed");
        clock.at(at);
        db.finish_task(
            PROJECT,
            task,
            claim.task.version,
            LeaseProof {
                owner: "worker-1",
                lease_epoch: claim.lease.lease_epoch,
            },
            if completed {
                FinishOutcome::Completed
            } else {
                FinishOutcome::Failed {
                    reason: "fixture_failure",
                }
            },
            &clock,
            &empty,
        )
        .expect("finish");
    };
    // 5 estimation completions (before now - 500) and 3 held-out failures.
    for (index, task) in ["e1", "e2", "e3", "e4", "e5"].iter().enumerate() {
        finish(&mut db, task, now - 700 + index as i64, true);
    }
    for (index, task) in ["h1", "h2", "h3"].iter().enumerate() {
        finish(&mut db, task, now - 300 + index as i64, false);
    }
    drop(db);

    let db_arg = db_path.to_str().expect("path");
    let held_out = (now - 500).to_string();
    let base = [
        "performance-registry",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--held-out-start",
        held_out.as_str(),
    ];
    let bytes_before = std::fs::read(&db_path).expect("read db");

    let json_output = run(&[&base[..], &["--json"]].concat());
    assert_eq!(
        json_output.status.code(),
        Some(0),
        "{}",
        stderr_text(&json_output)
    );
    let registry = json_stdout(&json_output);
    assert_eq!(
        sorted_keys(&registry),
        expected_keys(&[
            "contract_version",
            "project_id",
            "captured_at",
            "held_out_start",
            "records",
            "calibration",
            "truncated",
        ])
    );
    assert_eq!(registry["contract_version"], 9);
    assert_eq!(registry["truncated"], false);
    let record = &registry["records"][0];
    assert_eq!(
        sorted_keys(record),
        expected_keys(&[
            "workload_class",
            "template_version",
            "provider",
            "model",
            "effort",
            "route_mode",
            "samples",
            "successes",
            "partial_results",
            "failures",
            "cancelled",
            "in_progress",
            "attempts",
            "retries",
            "elapsed_seconds",
            "success_rate_percent",
            "uncertainty",
            "evidence_class",
            "cost",
        ])
    );
    assert_eq!(record["workload_class"], "general");
    assert_eq!(
        record["samples"],
        json!({"label": "calculated", "value": 8})
    );
    assert_eq!(
        record["successes"],
        json!({"label": "calculated", "value": 5})
    );
    assert_eq!(
        record["failures"],
        json!({"label": "calculated", "value": 3})
    );
    assert_eq!(
        record["success_rate_percent"],
        json!({"label": "calculated", "value": 62})
    );
    assert_eq!(
        record["uncertainty"],
        json!({
            "success_rate_lower_percent": {"label": "calculated", "value": 30},
            "success_rate_upper_percent": {"label": "calculated", "value": 87},
        })
    );
    assert_eq!(record["evidence_class"], "developing");
    assert_eq!(record["provider"]["label"], "unknown");
    assert!(record["provider"]["value"].is_null());
    let row = &registry["calibration"][0];
    assert_eq!(
        sorted_keys(row),
        expected_keys(&[
            "workload_class",
            "estimated_success_percent",
            "observed_success_percent",
            "error_percent_points",
            "status",
            "estimation_samples",
            "held_out_samples",
        ])
    );
    assert_eq!(row["status"], "miscalibrated");
    assert_eq!(row["estimated_success_percent"]["value"], 100);
    assert_eq!(row["observed_success_percent"]["value"], 0);
    assert_eq!(row["error_percent_points"]["value"], 100);

    let human = run(&base);
    assert_eq!(human.status.code(), Some(0), "{}", stderr_text(&human));
    let text = stdout_text(&human);
    assert!(text.starts_with("impkeeper performance registry (telemetry contract 9)\n"));
    assert!(text.contains("evidence_class=developing"));
    assert!(text.contains(
        "calibration workload_class=general status=miscalibrated estimated_success_percent=calculated=100"
    ));

    for (args, label) in [
        (
            vec![
                "performance-registry",
                "--db",
                db_arg,
                "--project",
                "global",
                "--held-out-start",
                held_out.as_str(),
            ],
            "telemetry_registry",
        ),
        (
            vec![
                "performance-registry",
                "--db",
                db_arg,
                "--project",
                PROJECT,
                "--held-out-start",
                "-1",
            ],
            "telemetry_registry",
        ),
        (
            vec![
                "performance-registry",
                "--db",
                db_arg,
                "--project",
                PROJECT,
                "--held-out-start",
                &(now + 100_000).to_string(),
            ],
            "telemetry_registry",
        ),
    ] {
        let refused = run(&args);
        assert_failure(&refused, label);
        assert!(refused.stdout.is_empty());
    }

    // Missing --held-out-start and a non-numeric value are clap usage errors.
    let missing_flag = run(&["performance-registry", "--db", db_arg, "--project", PROJECT]);
    assert_eq!(missing_flag.status.code(), Some(2));
    let non_numeric = run(&[
        "performance-registry",
        "--db",
        db_arg,
        "--project",
        PROJECT,
        "--held-out-start",
        "soon",
    ]);
    assert_eq!(non_numeric.status.code(), Some(2));

    // Missing database is never created.
    let missing_path = dir.path().join("missing.sqlite");
    let missing_arg = missing_path.to_str().expect("path");
    let refused = run(&[
        "performance-registry",
        "--db",
        missing_arg,
        "--project",
        PROJECT,
        "--held-out-start",
        held_out.as_str(),
    ]);
    assert_failure(&refused, "telemetry_database");
    assert!(!missing_path.exists());

    assert_eq!(std::fs::read(&db_path).expect("read db"), bytes_before);
}

// ---- D7: non-event prune and opt-in retention schedule CLI ----

fn seed_worker_install(path: &Path, project: &str, at: i64) {
    let raw = Connection::open(path).expect("raw");
    let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    raw.execute(
        "INSERT INTO extension_installs (install_seq, install_scope, project_id, extension_id,
             version, extension_type, integrity_digest, permission_digest, origin_kind, state,
             manifest_json, instruction_body, file_count, installed_by, installed_at)
         VALUES (1, 'project', ?1, 'ext.alpha', '0.1.0', 'tool', ?2, ?2, 'manual',
                 'installed_disabled', '{}', '', 0, 'owner', ?3)",
        rusqlite::params![project, digest, at],
    )
    .expect("install");
    raw.execute(
        "INSERT INTO extension_worker_runs (project_id, install_seq, install_scope, extension_id,
             version, scope_kind, scope_id, entry_point_kind, entry_point_path, input_names_json,
             input_digest, env_names_json, credential_names_json, config_keys_json,
             timeout_seconds, outcome, reason, worker_started, worker_stopped, output_digest,
             output_size, actor, created_at)
         VALUES (?1, 1, 'project', 'ext.alpha', '0.1.0', 'task', ?2, 'script', 'run.sh', '[]',
                 ?3, '[]', '[]', '[]', 10, 'ok', 'ok', 1, 1, '', 0, 'owner', ?4)",
        rusqlite::params![project, TASK, digest, at - 5],
    )
    .expect("worker run");
}

fn canary_absent(path: &Path, canary: &str) -> bool {
    let mut paths = vec![path.to_path_buf()];
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    if wal.exists() {
        paths.push(wal);
    }
    paths.iter().all(|file| !contains_bytes(file, canary))
}

#[test]
fn telemetry_non_event_prune_cli_is_dry_run_default_audited_and_isolated() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    seed_worker_install(&db_path, PROJECT, T);
    {
        // Another task in another project must stay untouched.
        let raw = Connection::open(&db_path).expect("raw");
        raw.execute(
            "INSERT INTO step_outcomes (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at)
             VALUES ('project-b', 'other-task', 1, 1, 'failure', 'fp-other', 0, ?1)",
            rusqlite::params![T + 5],
        )
        .expect("other step outcome");
    }
    let events_before = db_event_count(&db_path);
    let audit_before = db_audit_rows(&db_path);
    let before = (T + 100_000).to_string();
    let dry_state = db_file_state(&db_path);
    let dry_journal = db_journal_mode(&db_path);
    let dry = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &before,
        "--json",
    ]);
    assert_eq!(dry.status.code(), Some(0), "{}", stderr_text(&dry));
    let dry_json = json_stdout(&dry);
    assert_eq!(dry_json["contract_version"], 9);
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["pruned_rows"], 0);
    let eligible = dry_json["eligible_rows"].as_u64().expect("eligible");
    assert!(eligible > 0);
    let tables = dry_json["tables"].as_array().expect("tables");
    assert_eq!(tables.len(), 10);
    assert!(tables.iter().all(|row| row["pruned"] == 0));
    assert_eq!(tables[0]["table"], "task_attempts");
    assert_eq!(tables[9]["table"], "extension_worker_runs");
    // Dry-run deleted nothing and wrote no audit row; the file was not opened writable.
    assert_eq!(db_event_count(&db_path), events_before);
    assert_eq!(db_audit_rows(&db_path), audit_before);
    assert!(db_row_count(&db_path, "task_attempts") > 0);
    assert_eq!(db_file_state(&db_path), dry_state);
    assert_eq!(db_journal_mode(&db_path), dry_journal);

    // Human dry-run output.
    let human = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &before,
    ]);
    assert_eq!(human.status.code(), Some(0), "{}", stderr_text(&human));
    let text = stdout_text(&human);
    assert!(text.starts_with("impkeeper telemetry non-event prune (telemetry contract 9)"));
    assert!(text.contains("mode: dry_run"));
    assert!(text.contains("table task_attempts eligible="));

    // Confirmed prune: one metadata-only audit row, deleted rows, untouched
    // events, untouched other project.
    let confirmed = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &before,
        "--confirm",
        "--json",
    ]);
    assert_eq!(
        confirmed.status.code(),
        Some(0),
        "{}",
        stderr_text(&confirmed)
    );
    let confirmed_json = json_stdout(&confirmed);
    assert_eq!(confirmed_json["dry_run"], false);
    assert_eq!(confirmed_json["eligible_rows"], eligible);
    assert_eq!(confirmed_json["pruned_rows"], eligible);
    assert!(
        confirmed_json["tables"]
            .as_array()
            .expect("tables")
            .iter()
            .all(|row| row["pruned"] == row["eligible"])
    );
    for table in [
        "task_attempts",
        "task_delegations",
        "delegation_receipts",
        "checkpoint_delegation_links",
        "task_handovers",
        "context_cache_observations",
        "route_selection_explanations",
        "failover_decisions",
        "extension_worker_runs",
    ] {
        assert_eq!(db_row_count(&db_path, table), 0, "{table} must be pruned");
    }
    let project_one_outcomes: i64 = Connection::open(&db_path)
        .expect("probe")
        .query_row(
            "SELECT COUNT(*) FROM step_outcomes WHERE project_id = ?1",
            rusqlite::params![PROJECT],
            |row| row.get(0),
        )
        .expect("count project outcomes");
    assert_eq!(project_one_outcomes, 0);
    assert_eq!(db_event_count(&db_path), events_before);
    let audit_after = db_audit_rows(&db_path);
    assert_eq!(audit_after.len(), audit_before.len() + 1);
    let last = audit_after.last().expect("audit row");
    assert_eq!(last.0, "operator");
    // Reuses the existing `telemetry_prune` action; the non-event prune row is
    // identified by its `eligible_rows`/`tables` detail keys.
    assert_eq!(last.1, "telemetry_prune");
    assert_eq!(last.2, TASK);
    assert_eq!(last.3, "confirmed");
    let detail: Value = serde_json::from_str(&last.4).expect("detail");
    assert_eq!(
        sorted_keys(&detail),
        expected_keys(&["before_unix_seconds", "eligible_rows", "tables"])
    );
    assert_eq!(detail["eligible_rows"], eligible);
    assert_eq!(detail["tables"].as_object().expect("tables").len(), 10);
    assert!(!last.4.contains("fixture"));
    verify_audit_chain(&db_path);

    // The other project's row survived: project isolation.
    let other: i64 = Connection::open(&db_path)
        .expect("probe")
        .query_row(
            "SELECT COUNT(*) FROM step_outcomes WHERE project_id = 'project-b'",
            [],
            |row| row.get(0),
        )
        .expect("count other");
    assert_eq!(other, 1);

    // Refusals: non-positive before, missing task, invalid identity carrying a
    // canary, missing database and a schema mismatch.
    let refused = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        "0",
    ]);
    assert_failure(&refused, "telemetry_prune_refused");
    let refused = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        "missing-task",
        "--before",
        &before,
    ]);
    assert_failure(&refused, "task_not_found");
    let canary_project = format!("bad project {CANARY}");
    let refused = cli()
        .args([
            "telemetry-prune-non-event",
            "--db",
            db_path.to_str().expect("path"),
            "--project",
            &canary_project,
            "--task",
            TASK,
            "--before",
            &before,
            "--confirm",
        ])
        .output()
        .expect("run");
    assert_failure(&refused, "telemetry_identity");
    assert!(canary_absent(&db_path, CANARY));
    let refused = run(&[
        "telemetry-prune-non-event",
        "--db",
        dir.path().join("missing.sqlite").to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &before,
    ]);
    assert_failure(&refused, "telemetry_database");
    let stale = dir.path().join("schema-51-stale.sqlite");
    std::fs::copy(&db_path, &stale).expect("copy");
    Connection::open(&stale)
        .expect("probe")
        .execute("DELETE FROM schema_migrations WHERE version = 51", [])
        .expect("marker");
    let refused = run(&[
        "telemetry-prune-non-event",
        "--db",
        stale.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &before,
    ]);
    assert_failure(&refused, "telemetry_schema");

    // Policy mode resolves the bound from the stored policy and refuses when absent.
    let no_policy = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--policy",
    ]);
    assert_failure(&no_policy, "telemetry_policy_missing");
    let set_policy = run(&[
        "retention-policy",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--set",
        "3600",
    ]);
    assert_eq!(set_policy.status.code(), Some(0));
    let with_policy = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--policy",
        "--json",
    ]);
    assert_eq!(
        with_policy.status.code(),
        Some(0),
        "{}",
        stderr_text(&with_policy)
    );
    let policy_json = json_stdout(&with_policy);
    assert_eq!(policy_json["max_rows"], 256);
    assert_eq!(policy_json["pruned_rows"], 0);
}

#[test]
fn telemetry_non_event_prune_cli_refuses_over_the_row_bound_without_deletion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    {
        let raw = Connection::open(&db_path).expect("raw");
        let mut stmt = raw
            .prepare(
                "INSERT INTO step_outcomes (project_id, task_id, attempt, seq, kind, fingerprint, step, recorded_at)
                 VALUES (?1, ?2, 1, ?3, 'tool_call', 'fp', 0, ?4)",
            )
            .expect("prepare");
        for seq in 300..560 {
            stmt.execute(rusqlite::params![PROJECT, TASK, seq, T + 20])
                .expect("seed");
        }
    }
    let audit_before = db_audit_rows(&db_path);
    let before = (T + 100_000).to_string();
    let refused = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--before",
        &before,
        "--confirm",
    ]);
    assert_failure(&refused, "telemetry_limit");
    assert_eq!(db_audit_rows(&db_path), audit_before);
    assert!(db_row_count(&db_path, "step_outcomes") > 256);
    assert!(db_row_count(&db_path, "task_attempts") > 0);
    // Missing --task and a wrong flag combination.
    let missing_task = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--before",
        &before,
    ]);
    assert_failure(&missing_task, "telemetry_identity");
    let usage = run(&[
        "telemetry-prune-non-event",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
    ]);
    assert_eq!(usage.status.code(), Some(2));
}

#[test]
fn retention_schedule_cli_is_disabled_by_default_and_ticks_with_audit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = build_fixture(&dir);
    seed_worker_install(&db_path, PROJECT, T);
    let audit_before = db_audit_rows(&db_path);
    let show = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--show",
        "--json",
    ]);
    assert_eq!(show.status.code(), Some(0), "{}", stderr_text(&show));
    let show_json = json_stdout(&show);
    assert_eq!(
        sorted_keys(&show_json),
        expected_keys(&["contract_version", "project_id", "task_id", "schedule"])
    );
    assert_eq!(show_json["contract_version"], 9);
    assert_eq!(show_json["schedule"], Value::Null);
    let show_human = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--show",
    ]);
    assert_eq!(show_human.status.code(), Some(0));
    let human_text = stdout_text(&show_human);
    assert!(human_text.starts_with("impkeeper retention schedule (telemetry contract 9)"));
    assert!(human_text.contains("schedule: none"));

    // Disabled default: a tick is a no-op with zero rows deleted and zero audit rows.
    let state_before = db_file_state(&db_path);
    let journal_before = db_journal_mode(&db_path);
    let disabled = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--tick",
        "--json",
    ]);
    assert_eq!(
        disabled.status.code(),
        Some(0),
        "{}",
        stderr_text(&disabled)
    );
    let disabled_json = json_stdout(&disabled);
    assert_eq!(
        sorted_keys(&disabled_json),
        expected_keys(&[
            "contract_version",
            "eligible_rows",
            "next_due_at",
            "now_unix_seconds",
            "pruned_rows",
            "project_id",
            "status",
            "task_id",
            "tick_count",
        ])
    );
    assert_eq!(disabled_json["contract_version"], 9);
    assert_eq!(disabled_json["status"], "disabled");
    assert_eq!(disabled_json["eligible_rows"], 0);
    assert_eq!(disabled_json["pruned_rows"], 0);
    assert_eq!(disabled_json["next_due_at"], Value::Null);
    assert_eq!(disabled_json["tick_count"], Value::Null);
    assert_eq!(db_audit_rows(&db_path), audit_before);
    assert_eq!(db_journal_mode(&db_path), journal_before);
    assert!(db_row_count(&db_path, "step_outcomes") > 0);
    let _ = state_before;

    // Invalid schedule inputs.
    let usage = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--set-age",
        "100",
    ]);
    assert_eq!(usage.status.code(), Some(2));
    let zero_age = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--set-age",
        "0",
        "--set-interval",
        "60",
    ]);
    assert_failure(&zero_age, "telemetry_limit");
    let missing_task = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--show",
    ]);
    assert_failure(&missing_task, "telemetry_identity");
    let canary_project = format!("bad project {CANARY}");
    let refused = cli()
        .args([
            "retention-schedule",
            "--db",
            db_path.to_str().expect("path"),
            "--project",
            &canary_project,
            "--task",
            TASK,
            "--set-age",
            "100",
            "--set-interval",
            "60",
        ])
        .output()
        .expect("run");
    assert_failure(&refused, "telemetry_identity");
    assert!(canary_absent(&db_path, CANARY));

    // A set for an absent task refuses fail-closed before any audit row and
    // stores no schedule row.
    let missing_target = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        "missing-task",
        "--set-age",
        "100",
        "--set-interval",
        "60",
    ]);
    assert_failure(&missing_target, "task_not_found");
    assert_eq!(db_audit_rows(&db_path), audit_before);
    assert_eq!(db_row_count(&db_path, "telemetry_retention_schedules"), 0);

    // Set the schedule and inspect the record and audit row.
    let set = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--set-age",
        "100",
        "--set-interval",
        "60",
        "--json",
    ]);
    assert_eq!(set.status.code(), Some(0), "{}", stderr_text(&set));
    let set_json = json_stdout(&set);
    assert_eq!(
        sorted_keys(&set_json),
        expected_keys(&["contract_version", "project_id", "schedule", "task_id"])
    );
    let schedule = &set_json["schedule"];
    assert_eq!(
        sorted_keys(schedule),
        expected_keys(&[
            "interval_seconds",
            "last_tick_at",
            "max_age_seconds",
            "next_due_at",
            "schedule_version",
            "tick_count",
        ])
    );
    assert_eq!(schedule["max_age_seconds"], 100);
    assert_eq!(schedule["interval_seconds"], 60);
    assert_eq!(schedule["schedule_version"], 1);
    assert_eq!(schedule["last_tick_at"], Value::Null);
    assert_eq!(schedule["tick_count"], 0);
    let audit_after_set = db_audit_rows(&db_path);
    assert_eq!(audit_after_set.len(), audit_before.len() + 1);
    let set_row = audit_after_set.last().expect("audit");
    // Reuses the existing `policy_change` action with the task as target.
    assert_eq!(set_row.1, "policy_change");
    assert_eq!(set_row.2, TASK);
    assert_eq!(set_row.3, "set");
    let set_detail: Value = serde_json::from_str(&set_row.4).expect("detail");
    assert_eq!(
        sorted_keys(&set_detail),
        expected_keys(&[
            "interval_seconds",
            "max_age_seconds",
            "next_due_at",
            "schedule_version",
        ])
    );
    assert_eq!(set_detail["schedule_version"], 1);
    verify_audit_chain(&db_path);

    // Immediately after set the schedule is not due: no audit row, no write.
    let not_due = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--tick",
        "--json",
    ]);
    assert_eq!(not_due.status.code(), Some(0), "{}", stderr_text(&not_due));
    let not_due_json = json_stdout(&not_due);
    assert_eq!(not_due_json["status"], "not_due");
    assert_eq!(not_due_json["pruned_rows"], 0);
    assert_eq!(not_due_json["tick_count"], 0);
    assert_eq!(db_audit_rows(&db_path), audit_after_set);
    assert!(db_row_count(&db_path, "step_outcomes") > 0);

    // Force the schedule due past the table CHECK constraints are respected:
    // updated_at and next_due_at move together.
    let now = SystemClock.now_unix_seconds();
    Connection::open(&db_path)
        .expect("probe")
        .execute(
            "UPDATE telemetry_retention_schedules
             SET updated_at = ?1, next_due_at = ?2
             WHERE project_id = ?3 AND task_id = ?4",
            rusqlite::params![now - 120, now - 60, PROJECT, TASK],
        )
        .expect("force due");
    let ticked = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--tick",
        "--json",
    ]);
    assert_eq!(ticked.status.code(), Some(0), "{}", stderr_text(&ticked));
    let ticked_json = json_stdout(&ticked);
    assert_eq!(ticked_json["status"], "ticked");
    let tick_eligible = ticked_json["eligible_rows"].as_u64().expect("eligible");
    assert!(tick_eligible > 0);
    assert_eq!(ticked_json["pruned_rows"], tick_eligible);
    assert_eq!(ticked_json["tick_count"], 1);
    assert!(
        ticked_json["next_due_at"].as_u64().expect("next_due")
            >= u64::try_from(now + 59).expect("u64")
    );
    for table in [
        "task_attempts",
        "task_delegations",
        "delegation_receipts",
        "checkpoint_delegation_links",
        "task_handovers",
        "step_outcomes",
        "context_cache_observations",
        "route_selection_explanations",
        "failover_decisions",
        "extension_worker_runs",
    ] {
        assert_eq!(db_row_count(&db_path, table), 0, "{table} must be pruned");
    }
    let audit_after_tick = db_audit_rows(&db_path);
    assert_eq!(audit_after_tick.len(), audit_after_set.len() + 1);
    let tick_row = audit_after_tick.last().expect("audit");
    assert_eq!(tick_row.1, "policy_change");
    assert_eq!(tick_row.2, TASK);
    assert_eq!(tick_row.3, "tick");
    let tick_detail: Value = serde_json::from_str(&tick_row.4).expect("detail");
    assert_eq!(
        sorted_keys(&tick_detail),
        expected_keys(&[
            "before_unix_seconds",
            "eligible_rows",
            "next_due_at",
            "tick_count",
        ])
    );
    assert_eq!(tick_detail["eligible_rows"], tick_eligible);
    assert_eq!(tick_detail["tick_count"], 1);
    verify_audit_chain(&db_path);

    // A clock before last_tick_at refuses fail-closed with no side effects.
    Connection::open(&db_path)
        .expect("probe")
        .execute(
            "UPDATE telemetry_retention_schedules
             SET last_tick_at = ?1, updated_at = ?1, next_due_at = ?2
             WHERE project_id = ?3 AND task_id = ?4",
            rusqlite::params![now + 100_000, now + 100_060, PROJECT, TASK],
        )
        .expect("future tick");
    let backwards = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--tick",
    ]);
    assert_failure(&backwards, "telemetry_schedule_refused");
    assert_eq!(db_audit_rows(&db_path), audit_after_tick);

    // Restore a valid row, then clear it twice: the absent clear writes no audit row.
    Connection::open(&db_path)
        .expect("probe")
        .execute(
            "UPDATE telemetry_retention_schedules
             SET last_tick_at = NULL, tick_count = 0, updated_at = ?1, next_due_at = ?2
             WHERE project_id = ?3 AND task_id = ?4",
            rusqlite::params![now, now + 60, PROJECT, TASK],
        )
        .expect("restore");
    let cleared = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--clear",
        "--json",
    ]);
    assert_eq!(cleared.status.code(), Some(0), "{}", stderr_text(&cleared));
    assert_eq!(json_stdout(&cleared)["schedule"], Value::Null);
    let audit_after_clear = db_audit_rows(&db_path);
    assert_eq!(audit_after_clear.len(), audit_after_tick.len() + 1);
    let clear_row = audit_after_clear.last().expect("audit");
    assert_eq!(clear_row.3, "cleared");
    let clear_detail: Value = serde_json::from_str(&clear_row.4).expect("detail");
    assert_eq!(
        sorted_keys(&clear_detail),
        expected_keys(&["schedule_version"])
    );
    assert_eq!(clear_detail["schedule_version"], 1);
    verify_audit_chain(&db_path);
    let cleared_again = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--clear",
    ]);
    assert_eq!(cleared_again.status.code(), Some(0));
    assert_eq!(db_audit_rows(&db_path), audit_after_clear);

    // Invalid stored schedule row and schema mismatch fail closed.
    let set_again = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--set-age",
        "100",
        "--set-interval",
        "60",
    ]);
    assert_eq!(set_again.status.code(), Some(0));
    {
        let raw = Connection::open(&db_path).expect("raw");
        raw.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .expect("ignore checks");
        raw.execute(
            "UPDATE telemetry_retention_schedules SET schema_version = 2
             WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
        )
        .expect("tamper");
    }
    let tampered = run(&[
        "retention-schedule",
        "--db",
        db_path.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--show",
    ]);
    assert_failure(&tampered, "telemetry_schedule");
    let stale = dir.path().join("schedule-stale.sqlite");
    std::fs::copy(&db_path, &stale).expect("copy");
    Connection::open(&stale)
        .expect("probe")
        .execute("DELETE FROM schema_migrations WHERE version = 51", [])
        .expect("marker");
    let refused = run(&[
        "retention-schedule",
        "--db",
        stale.to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--show",
    ]);
    assert_failure(&refused, "telemetry_schema");
    let missing_db = run(&[
        "retention-schedule",
        "--db",
        dir.path().join("missing.sqlite").to_str().expect("path"),
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--show",
    ]);
    assert_failure(&missing_db, "telemetry_database");
}

#[test]
fn non_event_prune_and_schedule_refuse_broken_audit_chain_without_side_effects() {
    let before = (T + 100_000).to_string();

    // Broken chain: a confirmed non-event prune refuses telemetry_audit after
    // the audit-first append and deletes no rows.
    let prune_dir = tempfile::tempdir().expect("tempdir");
    let prune_path = build_fixture(&prune_dir);
    seed_worker_install(&prune_path, PROJECT, T);
    insert_tampered_audit_row(&prune_path, 1);
    let audits_before = db_audit_rows(&prune_path).len();
    let attempts_before = db_row_count(&prune_path, "task_attempts");
    assert_failure(
        &run(&[
            "telemetry-prune-non-event",
            "--db",
            prune_path.to_str().expect("path"),
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--before",
            &before,
            "--confirm",
            "--json",
        ]),
        "telemetry_audit",
    );
    assert_eq!(db_row_count(&prune_path, "task_attempts"), attempts_before);
    assert_eq!(db_audit_rows(&prune_path).len(), audits_before + 1);

    // Broken chain: schedule set refuses telemetry_audit and stores no row.
    assert_failure(
        &run(&[
            "retention-schedule",
            "--db",
            prune_path.to_str().expect("path"),
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--set-age",
            "100",
            "--set-interval",
            "60",
            "--json",
        ]),
        "telemetry_audit",
    );
    assert_eq!(
        db_row_count(&prune_path, "telemetry_retention_schedules"),
        0
    );

    // Broken chain: schedule clear refuses telemetry_audit and keeps the row.
    let clear_dir = tempfile::tempdir().expect("tempdir");
    let clear_path = build_fixture(&clear_dir);
    let clear_arg = clear_path.to_str().expect("path");
    let set = json_stdout(&run(&[
        "retention-schedule",
        "--db",
        clear_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--set-age",
        "100",
        "--set-interval",
        "60",
        "--json",
    ]));
    assert_eq!(set["schedule"]["schedule_version"], 1);
    insert_tampered_audit_row(&clear_path, 2);
    assert_failure(
        &run(&[
            "retention-schedule",
            "--db",
            clear_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--clear",
            "--json",
        ]),
        "telemetry_audit",
    );
    assert_eq!(
        db_row_count(&clear_path, "telemetry_retention_schedules"),
        1
    );

    // Broken chain: a due schedule tick refuses telemetry_audit and deletes
    // nothing, leaving the schedule state unchanged.
    let tick_dir = tempfile::tempdir().expect("tempdir");
    let tick_path = build_fixture(&tick_dir);
    seed_worker_install(&tick_path, PROJECT, T);
    let tick_arg = tick_path.to_str().expect("path");
    let set = json_stdout(&run(&[
        "retention-schedule",
        "--db",
        tick_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--set-age",
        "100",
        "--set-interval",
        "60",
        "--json",
    ]));
    assert_eq!(set["schedule"]["schedule_version"], 1);
    let now = SystemClock.now_unix_seconds();
    Connection::open(&tick_path)
        .expect("probe")
        .execute(
            "UPDATE telemetry_retention_schedules
             SET updated_at = ?1, next_due_at = ?2
             WHERE project_id = ?3 AND task_id = ?4",
            rusqlite::params![now - 120, now - 60, PROJECT, TASK],
        )
        .expect("force due");
    insert_tampered_audit_row(&tick_path, 3);
    let attempts_before = db_row_count(&tick_path, "task_attempts");
    assert_failure(
        &run(&[
            "retention-schedule",
            "--db",
            tick_arg,
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--tick",
            "--json",
        ]),
        "telemetry_audit",
    );
    assert_eq!(db_row_count(&tick_path, "task_attempts"), attempts_before);
    assert!(db_row_count(&tick_path, "step_outcomes") > 0);
    let unchanged = json_stdout(&run(&[
        "retention-schedule",
        "--db",
        tick_arg,
        "--project",
        PROJECT,
        "--task",
        TASK,
        "--show",
        "--json",
    ]));
    assert_eq!(unchanged["schedule"]["tick_count"], 0);
    assert_eq!(unchanged["schedule"]["last_tick_at"], Value::Null);
}
