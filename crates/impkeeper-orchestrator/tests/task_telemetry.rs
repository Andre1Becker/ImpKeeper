use std::path::Path;

mod support;
use impkeeper_core::clock::Clock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::performance_registry::PerformanceRegistryRequest;
use impkeeper_core::quota::{TelemetryLabel, TelemetryPricingRates, TelemetryTokens};
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::{Orchestrator, OrchestratorError};
use impkeeper_storage::{CostEvidenceDraft, PricingSnapshotDraft};

const PROJECT: &str = "project";
const TASK: &str = "orchestrator-trace-task";
const NOW: i64 = 1_767_225_600;

struct SteppingClock(std::sync::atomic::AtomicI64);

impl Clock for SteppingClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl SteppingClock {
    fn new(now: i64) -> Self {
        Self(std::sync::atomic::AtomicI64::new(now))
    }

    fn at(&self, now: i64) {
        self.0.store(now, std::sync::atomic::Ordering::SeqCst);
    }
}

fn open_orch(path: &Path, clock: &SteppingClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn error_label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(error) => error.label(),
    }
}

#[test]
fn orchestrator_telemetry_wrappers_are_read_only_and_labelled() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("orchestrator-telemetry.sqlite");
    let clock = SteppingClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);
    let empty = Redactor::empty();
    orch.database_mut()
        .create_task(PROJECT, TASK, &clock, &empty)
        .expect("create task");
    clock.at(NOW + 10);
    orch.claim_next(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    clock.at(NOW + 20);
    orch.record_cost_evidence(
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
            pricing: Some(PricingSnapshotDraft {
                version: "pricing-2026-12",
                currency: "EUR",
                rates: TelemetryPricingRates {
                    input_micros_per_million: 2_000_000,
                    output_micros_per_million: 8_000_000,
                    cache_read_micros_per_million: 500_000,
                    cache_write_micros_per_million: 1_000_000,
                },
            }),
            note: Some("fixture provider report"),
        },
        &clock,
        &empty,
    )
    .expect("record evidence");

    let before_task = orch.database().get_task(PROJECT, TASK).expect("task");
    let trace = orch.task_trace(PROJECT, TASK, 256).expect("trace");
    assert_eq!(trace.contract_version, 9);
    assert!(!trace.entries.is_empty());
    assert!(
        trace
            .entries
            .iter()
            .all(|entry| entry.correlation.task_id == TASK)
    );
    let report = orch.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(report.elapsed_seconds.value, Some(20));
    assert_eq!(report.waiting_seconds.label, TelemetryLabel::Calculated);
    assert_eq!(report.waiting_seconds.value, Some(0));
    assert_eq!(report.requested_effort.label, TelemetryLabel::Unknown);
    assert_eq!(report.requested_effort.value, None);
    let reported = report
        .token_totals
        .iter()
        .find(|row| row.label == TelemetryLabel::ProviderReported)
        .expect("provider reported row");
    assert_eq!(reported.records, 1);
    assert_eq!(reported.input_tokens, Some(1_000));
    assert_eq!(reported.uncached_tokens, Some(800));
    assert_eq!(report.cost.buckets.len(), 1);
    assert_eq!(report.cost.buckets[0].currency, "EUR");
    assert_eq!(
        report.cost.buckets[0].pricing_snapshot_version,
        "pricing-2026-12"
    );
    assert_eq!(report.cost.buckets[0].cost_micros, 7_500);
    let export = orch
        .export_task_telemetry(PROJECT, TASK, 256, &empty)
        .expect("export");
    let serialized = serde_json::to_string(&export).expect("serialize");
    assert!(!serialized.contains('\n'));

    // Read-only Model Performance Registry wrapper: one in-progress record with
    // unknown evidence, no fabricated score, and a request refusal label.
    let registry = orch
        .performance_registry(&PerformanceRegistryRequest {
            project_id: PROJECT.to_string(),
            captured_at: NOW + 30,
            held_out_start: NOW + 25,
        })
        .expect("registry");
    assert_eq!(registry.contract_version, 9);
    assert_eq!(registry.records.len(), 1);
    let record = &registry.records[0];
    assert_eq!(record.workload_class, "general");
    assert_eq!(record.samples.value, Some(0));
    assert_eq!(record.in_progress.value, Some(1));
    assert_eq!(record.success_rate_percent.label, TelemetryLabel::Unknown);
    assert_eq!(record.success_rate_percent.value, None);
    assert_eq!(
        record.evidence_class,
        impkeeper_core::performance_registry::EvidenceClass::Unknown
    );
    assert_eq!(
        record.cost.buckets[0].pricing_snapshot_version,
        "pricing-2026-12"
    );
    assert_eq!(
        error_label(orch.performance_registry(&PerformanceRegistryRequest {
            project_id: "global".to_string(),
            captured_at: NOW + 30,
            held_out_start: NOW + 25,
        })),
        "telemetry_registry"
    );

    // Reads change no task row and append no event.
    let after_task = orch.database().get_task(PROJECT, TASK).expect("task after");
    assert_eq!(before_task, after_task);
    assert_eq!(
        orch.database()
            .cost_evidence_summary(PROJECT)
            .expect("summary")
            .records,
        1
    );

    // Bounds and identity fail with the fixed labels.
    assert_eq!(
        error_label(orch.task_trace(PROJECT, TASK, 0)),
        "telemetry_limit"
    );
    assert_eq!(
        error_label(orch.task_trace("bad project!", TASK, 10)),
        "telemetry_identity"
    );
    assert_eq!(
        error_label(orch.task_usage_report(PROJECT, "missing-task")),
        "task_not_found"
    );
}
