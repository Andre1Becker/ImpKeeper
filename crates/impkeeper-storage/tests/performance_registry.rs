use std::path::{Path, PathBuf};
mod support;
use std::sync::atomic::{AtomicI64, Ordering};

use impkeeper_core::clock::Clock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::performance_registry::{
    CalibrationStatus, EvidenceClass, MAX_PERFORMANCE_REGISTRY_RECORDS,
    MAX_PERFORMANCE_STALE_AGE_SECONDS, PerformanceRegistry, PerformanceRegistryRequest,
};
use impkeeper_core::quota::{
    ProjectPolicy, RouteMode, RouteScopeKind, TelemetryLabel, TelemetryPricingRates,
    TelemetryTokens,
};
use impkeeper_core::redaction::Redactor;
use impkeeper_storage::{
    CostEvidenceDraft, Database, EffectiveRoutePolicyInput, FinishOutcome, LeaseProof,
    PricingSnapshotDraft, RouteExplanationDraft, RouteExplanationEvaluationInput,
    RouteScopeStackEntryInput, RouteSettingSources, StorageError,
};

const PROJECT: &str = "project-a";
const OTHER: &str = "project-b";
const T: i64 = 1_767_225_600;
const CANARY: &str = "fixture-registry-canary-wp10";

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
        Err(_) => "other",
    }
}

fn eur_pricing() -> PricingSnapshotDraft<'static> {
    PricingSnapshotDraft {
        version: "pricing-fixture",
        currency: "EUR",
        rates: TelemetryPricingRates {
            input_micros_per_million: 1,
            output_micros_per_million: 1,
            cache_read_micros_per_million: 1,
            cache_write_micros_per_million: 1,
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

fn record_route(
    db: &mut Database,
    clock: &StepClock,
    project: &str,
    task: &str,
    provider: &str,
    model: &str,
    effort: &str,
) {
    let draft = RouteExplanationDraft {
        project_id: project.to_string(),
        task_id: task.to_string(),
        stack: vec![RouteScopeStackEntryInput {
            scope: RouteScopeKind::Request,
            scope_ref: String::new(),
            route_mode: RouteMode::Balanced,
            policy: ProjectPolicy::Standard,
            local_only: false,
            allowed_providers: None,
            pinned_provider: None,
            pinned_model: None,
            paid_fallback_authorized: Some(false),
        }],
        effective: EffectiveRoutePolicyInput {
            route_mode: RouteMode::Balanced,
            policy: ProjectPolicy::Standard,
            local_only: false,
            allowed_providers: Vec::new(),
            pinned_provider: None,
            pinned_model: None,
            paid_fallback_authorized: false,
            sources: RouteSettingSources {
                route_mode: RouteScopeKind::Request,
                policy: RouteScopeKind::Request,
                local_only: RouteScopeKind::Request,
                allowed_providers: RouteScopeKind::Request,
                pinned_provider: None,
                pinned_model: None,
                paid_fallback_authorized: RouteScopeKind::Request,
            },
        },
        selected_provider: Some(provider.to_string()),
        selected_model: Some(model.to_string()),
        selected_effort: Some(effort.to_string()),
        evaluations: vec![RouteExplanationEvaluationInput {
            provider: provider.to_string(),
            account_id: "acct-a".to_string(),
            model: model.to_string(),
            eligible: true,
            reasons: Vec::new(),
        }],
        note: "fixture route explanation".to_string(),
    };
    db.record_route_selection_explanation(&draft, clock, &Redactor::empty())
        .expect("route explanation");
}

fn create(db: &mut Database, clock: &StepClock, project: &str, task: &str) {
    db.create_task(project, task, clock, &Redactor::empty())
        .expect("create task");
}

fn complete(db: &mut Database, clock: &StepClock, project: &str, task: &str, at: i64) {
    clock.at(at);
    let claim = db
        .claim_next_task(project, "worker-1", 3600, clock, &Redactor::empty())
        .expect("claim")
        .expect("claimed task");
    db.finish_task(
        project,
        task,
        claim.task.version,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: claim.lease.lease_epoch,
        },
        FinishOutcome::Completed,
        clock,
        &Redactor::empty(),
    )
    .expect("finish completed");
}

fn fail(db: &mut Database, clock: &StepClock, project: &str, task: &str, at: i64) {
    clock.at(at);
    let claim = db
        .claim_next_task(project, "worker-1", 3600, clock, &Redactor::empty())
        .expect("claim")
        .expect("claimed task");
    db.finish_task(
        project,
        task,
        claim.task.version,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: claim.lease.lease_epoch,
        },
        FinishOutcome::Failed {
            reason: "fixture_failure",
        },
        clock,
        &Redactor::empty(),
    )
    .expect("finish failed");
}

fn retry(db: &mut Database, clock: &StepClock, project: &str, task: &str, at: i64) {
    clock.at(at);
    let version = db.get_task(project, task).expect("task").version;
    db.retry_task(project, task, version, None, clock, &Redactor::empty())
        .expect("retry task");
}

fn record_request(
    project: &str,
    captured_at: i64,
    held_out_start: i64,
) -> PerformanceRegistryRequest {
    PerformanceRegistryRequest {
        project_id: project.to_string(),
        captured_at,
        held_out_start,
    }
}

/// Builds one fixture with four general records (preliminary with a retry,
/// developing with cost buckets, established and unknown) and a skewed
/// held-out split that makes the general class miscalibrated.
fn build_registry_fixture(dir: &tempfile::TempDir) -> (PathBuf, StepClock, Database) {
    let db_path = dir.path().join("performance-registry.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);

    // Preliminary group A: two completed tasks, one recovered through a retry.
    clock.at(T + 1);
    create(&mut db, &clock, PROJECT, "a1");
    record_route(&mut db, &clock, PROJECT, "a1", "p-a", "m-a", "low");
    clock.at(T + 2);
    create(&mut db, &clock, PROJECT, "a2");
    record_route(&mut db, &clock, PROJECT, "a2", "p-a", "m-a", "low");
    complete(&mut db, &clock, PROJECT, "a1", T + 10);
    fail(&mut db, &clock, PROJECT, "a2", T + 11);
    retry(&mut db, &clock, PROJECT, "a2", T + 12);
    complete(&mut db, &clock, PROJECT, "a2", T + 13);

    // Developing group B: estimation 4 completed + 1 failed, held-out 2 failed.
    for (index, task) in ["b1", "b2", "b3", "b4", "b5", "b6", "b7"]
        .iter()
        .enumerate()
    {
        clock.at(T + 3);
        create(&mut db, &clock, PROJECT, task);
        record_route(&mut db, &clock, PROJECT, task, "p-b", "m-b", "medium");
        let at = if index < 5 {
            T + 20 + index as i64
        } else {
            T + (index as i64) * 100 + 10
        };
        if index == 2 || index >= 5 {
            fail(&mut db, &clock, PROJECT, task, at);
        } else {
            complete(&mut db, &clock, PROJECT, task, at);
        }
    }
    // Cost evidence on group B: a provider-reported EUR row, an estimated USD
    // row and an unknown-label row.
    clock.at(T + 30);
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "b4",
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(100),
                output_tokens: Some(10),
                ..TelemetryTokens::default()
            },
            cost_label: TelemetryLabel::ProviderReported,
            cost_micros: Some(1_000),
            pricing: Some(eur_pricing()),
            note: None,
        },
        &clock,
        &Redactor::empty(),
    )
    .expect("eur cost");
    clock.at(T + 31);
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "b5",
            token_label: TelemetryLabel::Estimated,
            tokens: TelemetryTokens {
                input_tokens: Some(50),
                ..TelemetryTokens::default()
            },
            cost_label: TelemetryLabel::Estimated,
            cost_micros: Some(500),
            pricing: Some(usd_pricing()),
            note: None,
        },
        &clock,
        &Redactor::empty(),
    )
    .expect("usd cost");
    clock.at(T + 32);
    db.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: "b5",
            token_label: TelemetryLabel::Unknown,
            tokens: TelemetryTokens::default(),
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        &clock,
        &Redactor::empty(),
    )
    .expect("unknown cost");

    // Established group C: 10 completed estimation tasks, 10 failed held-out.
    for index in 0..20 {
        let task = format!("c{index:02}");
        clock.at(T + 4);
        create(&mut db, &clock, PROJECT, &task);
        record_route(&mut db, &clock, PROJECT, &task, "p-c", "m-c", "high");
        let at = if index < 10 {
            T + 40 + index as i64
        } else {
            T + 600 + (index - 10) as i64
        };
        if index < 10 {
            complete(&mut db, &clock, PROJECT, &task, at);
        } else {
            fail(&mut db, &clock, PROJECT, &task, at);
        }
    }

    // Unknown group D: one queued task with no terminal outcome.
    clock.at(T + 5);
    create(&mut db, &clock, PROJECT, "d1");
    record_route(&mut db, &clock, PROJECT, "d1", "p-d", "m-d", "medium");

    (db_path, clock, db)
}

fn record_of<'a>(
    registry: &'a PerformanceRegistry,
    model: &str,
) -> &'a PerformanceRegistryRecordAlias {
    registry
        .records
        .iter()
        .find(|record| record.model.value.as_deref() == Some(model))
        .expect("record by model")
}

type PerformanceRegistryRecordAlias = impkeeper_core::performance_registry::PerformanceRecord;

#[test]
fn registry_records_derive_from_stored_rows_with_evidence_classes_and_calibration() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db_path, _clock, db) = build_registry_fixture(&dir);

    let rows = || -> i64 {
        let connection = rusqlite::Connection::open(&db_path).expect("probe");
        connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM tasks) + (SELECT COUNT(*) FROM events)
                      + (SELECT COUNT(*) FROM audit_log) + (SELECT COUNT(*) FROM task_attempts)
                      + (SELECT COUNT(*) FROM route_selection_explanations)
                      + (SELECT COUNT(*) FROM context_cache_observations)
                      + (SELECT COUNT(*) FROM step_outcomes)
                      + (SELECT COUNT(*) FROM extension_workflow_runs)",
                [],
                |row| row.get(0),
            )
            .expect("count rows")
    };
    let rows_before = rows();
    let registry = db
        .performance_registry(&record_request(PROJECT, T + 1_000, T + 500))
        .expect("registry");
    assert_eq!(rows(), rows_before, "read writes no row");
    assert!(registry.validate().is_ok());
    assert_eq!(registry.contract_version, 9);
    assert_eq!(registry.records.len(), 4);
    assert!(!registry.truncated);

    // Preliminary with one recovered retry, rate 100, Wilson (34, 100).
    let preliminary = record_of(&registry, "m-a");
    assert_eq!(preliminary.workload_class, "general");
    assert_eq!(preliminary.evidence_class, EvidenceClass::Preliminary);
    assert_eq!(preliminary.samples.value, Some(2));
    assert_eq!(preliminary.successes.value, Some(2));
    assert_eq!(preliminary.partial_results.value, Some(1));
    assert_eq!(preliminary.failures.value, Some(0));
    assert_eq!(preliminary.cancelled.value, Some(0));
    assert_eq!(preliminary.in_progress.value, Some(0));
    assert_eq!(preliminary.attempts.value, Some(3));
    assert_eq!(preliminary.retries.value, Some(1));
    // a1 spans T+1..T+10 (9 s), a2 spans T+2..T+13 (11 s) across its retry.
    assert_eq!(preliminary.elapsed_seconds.value, Some(20));
    assert_eq!(preliminary.success_rate_percent.value, Some(100));
    assert_eq!(
        preliminary.uncertainty.success_rate_lower_percent.value,
        Some(34)
    );
    assert_eq!(
        preliminary.uncertainty.success_rate_upper_percent.value,
        Some(100)
    );
    assert_eq!(preliminary.provider.value.as_deref(), Some("p-a"));
    assert_eq!(preliminary.route_mode.value.as_deref(), Some("balanced"));
    assert_eq!(preliminary.template_version.label, TelemetryLabel::Unknown);
    assert!(preliminary.cost.buckets.is_empty());

    // Developing: 4 completed + 3 failed, rate 57, Wilson (25, 85).
    let developing = record_of(&registry, "m-b");
    assert_eq!(developing.evidence_class, EvidenceClass::Developing);
    assert_eq!(developing.samples.value, Some(7));
    assert_eq!(developing.successes.value, Some(4));
    assert_eq!(developing.failures.value, Some(3));
    assert_eq!(developing.attempts.value, Some(7));
    assert_eq!(developing.success_rate_percent.value, Some(57));
    assert_eq!(
        developing.uncertainty.success_rate_lower_percent.value,
        Some(25)
    );
    assert_eq!(
        developing.uncertainty.success_rate_upper_percent.value,
        Some(85)
    );
    // Cost buckets separated by currency and label; the unknown row is counted
    // by label but carries no bucket.
    assert_eq!(developing.cost.buckets.len(), 2);
    assert_eq!(developing.cost.buckets[0].currency, "EUR");
    assert_eq!(
        developing.cost.buckets[0].pricing_snapshot_version,
        "pricing-fixture"
    );
    assert_eq!(
        developing.cost.buckets[0].label,
        TelemetryLabel::ProviderReported
    );
    assert_eq!(developing.cost.buckets[0].cost_micros, 1_000);
    assert_eq!(developing.cost.buckets[1].currency, "USD");
    assert_eq!(developing.cost.buckets[1].label, TelemetryLabel::Estimated);
    assert_eq!(developing.cost.buckets[1].cost_micros, 500);
    let records_of = |label: TelemetryLabel| {
        developing
            .cost
            .records_by_label
            .iter()
            .find(|row| row.label == label)
            .expect("label row")
            .records
    };
    assert_eq!(records_of(TelemetryLabel::ProviderReported), 1);
    assert_eq!(records_of(TelemetryLabel::Estimated), 1);
    assert_eq!(records_of(TelemetryLabel::Unknown), 1);

    // Established: 20 samples, 10 completed, 10 failed, rate 50, Wilson (29,71).
    let established = record_of(&registry, "m-c");
    assert_eq!(established.evidence_class, EvidenceClass::Established);
    assert_eq!(established.samples.value, Some(20));
    assert_eq!(established.successes.value, Some(10));
    assert_eq!(established.failures.value, Some(10));
    assert_eq!(established.success_rate_percent.value, Some(50));
    assert_eq!(
        established.uncertainty.success_rate_lower_percent.value,
        Some(29)
    );
    assert_eq!(
        established.uncertainty.success_rate_upper_percent.value,
        Some(71)
    );

    // Unknown: no terminal outcome, no fabricated score or interval.
    let unknown = record_of(&registry, "m-d");
    assert_eq!(unknown.evidence_class, EvidenceClass::Unknown);
    assert_eq!(unknown.samples.value, Some(0));
    assert_eq!(unknown.in_progress.value, Some(1));
    assert_eq!(unknown.success_rate_percent.label, TelemetryLabel::Unknown);
    assert_eq!(unknown.success_rate_percent.value, None);
    assert_eq!(
        unknown.uncertainty.success_rate_lower_percent.label,
        TelemetryLabel::Unknown
    );
    assert_eq!(unknown.uncertainty.success_rate_upper_percent.value, None);

    // Calibration of the single general class: 17 estimation samples with 16
    // completed (94 %) against 12 held-out samples with 0 completed (0 %):
    // the deliberately skewed split is detected as miscalibrated.
    assert_eq!(registry.calibration.len(), 1);
    let row = &registry.calibration[0];
    assert_eq!(row.workload_class, "general");
    assert_eq!(row.estimation_samples.value, Some(17));
    assert_eq!(row.held_out_samples.value, Some(12));
    assert_eq!(row.estimated_success_percent.value, Some(94));
    assert_eq!(row.observed_success_percent.value, Some(0));
    assert_eq!(row.error_percent_points.value, Some(94));
    assert_eq!(row.status, CalibrationStatus::Miscalibrated);

    // Age boundary: at exactly MAX_PERFORMANCE_STALE_AGE_SECONDS after the
    // latest terminal outcome (T+610) evidence is not stale; one second later
    // every sampled record is stale while the unknown record stays unknown.
    let latest_terminal = T + 610;
    let boundary = db
        .performance_registry(&record_request(
            PROJECT,
            latest_terminal + MAX_PERFORMANCE_STALE_AGE_SECONDS,
            T + 500,
        ))
        .expect("boundary registry");
    assert_eq!(
        record_of(&boundary, "m-b").evidence_class,
        EvidenceClass::Developing
    );
    let stale = db
        .performance_registry(&record_request(
            PROJECT,
            latest_terminal + MAX_PERFORMANCE_STALE_AGE_SECONDS + 1,
            T + 500,
        ))
        .expect("stale registry");
    assert_eq!(
        record_of(&stale, "m-a").evidence_class,
        EvidenceClass::Stale
    );
    assert_eq!(
        record_of(&stale, "m-b").evidence_class,
        EvidenceClass::Stale
    );
    assert_eq!(
        record_of(&stale, "m-c").evidence_class,
        EvidenceClass::Stale
    );
    assert_eq!(
        record_of(&stale, "m-d").evidence_class,
        EvidenceClass::Unknown
    );
}

#[test]
fn registry_calibration_control_is_calibrated_and_sparse_evidence_stays_unknown() {
    let empty = Redactor::empty();

    // Control: identical proportions in estimation and held-out splits.
    let dir = tempfile::tempdir().expect("tempdir");
    let control_path = dir.path().join("control.sqlite");
    let clock = StepClock::new(T);
    let mut control = open_db(&control_path, &clock);
    for index in 0..10 {
        let task = format!("t{index:02}");
        clock.at(T + 1);
        control
            .create_task(PROJECT, &task, &clock, &empty)
            .expect("create");
        clock.at(T + 2);
        let claim = control
            .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
            .expect("claim")
            .expect("claimed");
        let at = if index < 5 {
            T + 10 + index as i64
        } else {
            T + 600 + index as i64
        };
        clock.at(at);
        control
            .finish_task(
                PROJECT,
                &task,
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
    }
    let registry = control
        .performance_registry(&record_request(PROJECT, T + 1_000, T + 500))
        .expect("calibrated registry");
    assert_eq!(registry.records.len(), 1);
    assert_eq!(
        registry.records[0].evidence_class,
        EvidenceClass::Developing
    );
    let row = &registry.calibration[0];
    assert_eq!(row.estimation_samples.value, Some(5));
    assert_eq!(row.held_out_samples.value, Some(5));
    assert_eq!(row.estimated_success_percent.value, Some(100));
    assert_eq!(row.observed_success_percent.value, Some(100));
    assert_eq!(row.error_percent_points.value, Some(0));
    assert_eq!(row.status, CalibrationStatus::Calibrated);

    // Sparse: four estimation samples stay below the threshold, so no estimate
    // and no calibration status is fabricated.
    let sparse_path = dir.path().join("sparse.sqlite");
    let sparse_clock = StepClock::new(T);
    let mut sparse = open_db(&sparse_path, &sparse_clock);
    for index in 0..6 {
        let task = format!("s{index}");
        sparse_clock.at(T + 1);
        sparse
            .create_task(PROJECT, &task, &sparse_clock, &empty)
            .expect("create");
        sparse_clock.at(T + 2);
        let claim = sparse
            .claim_next_task(PROJECT, "worker-1", 3600, &sparse_clock, &empty)
            .expect("claim")
            .expect("claimed");
        let at = if index < 4 {
            T + 10 + index as i64
        } else {
            T + 600 + index as i64
        };
        sparse_clock.at(at);
        sparse
            .finish_task(
                PROJECT,
                &task,
                claim.task.version,
                LeaseProof {
                    owner: "worker-1",
                    lease_epoch: claim.lease.lease_epoch,
                },
                FinishOutcome::Completed,
                &sparse_clock,
                &empty,
            )
            .expect("finish");
    }
    let registry = sparse
        .performance_registry(&record_request(PROJECT, T + 1_000, T + 500))
        .expect("sparse registry");
    let row = &registry.calibration[0];
    assert_eq!(row.estimation_samples.value, Some(4));
    assert_eq!(row.held_out_samples.value, Some(2));
    assert_eq!(row.estimated_success_percent.label, TelemetryLabel::Unknown);
    assert_eq!(row.estimated_success_percent.value, None);
    assert_eq!(row.observed_success_percent.value, Some(100));
    assert_eq!(row.error_percent_points.label, TelemetryLabel::Unknown);
    assert_eq!(row.status, CalibrationStatus::Unknown);
}

#[test]
fn registry_is_project_isolated_read_only_canary_free_and_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("isolation.sqlite");
    let clock = StepClock::new(T);
    let mut db = open_db(&db_path, &clock);

    clock.at(T + 1);
    create(&mut db, &clock, PROJECT, "x1");
    record_route(&mut db, &clock, PROJECT, "x1", "p-a", "m-a", "low");
    complete(&mut db, &clock, PROJECT, "x1", T + 10);

    clock.at(T + 2);
    create(&mut db, &clock, OTHER, "other-task");
    record_route(
        &mut db,
        &clock,
        OTHER,
        "other-task",
        "other-provider",
        "other-model",
        "high",
    );
    complete(&mut db, &clock, OTHER, "other-task", T + 20);

    // Store the canary in an ignored route note directly so the read model
    // has something it must not emit.
    {
        let seed = rusqlite::Connection::open(&db_path).expect("seed");
        seed.execute(
            "UPDATE route_selection_explanations SET note = ?1
             WHERE project_id = ?2 AND task_id = 'x1'",
            rusqlite::params![CANARY, PROJECT],
        )
        .expect("note canary");
    }
    let in_db_bytes = [
        db_path.clone(),
        PathBuf::from(format!("{}-wal", db_path.display())),
    ]
    .iter()
    .any(|path| {
        std::fs::read(path).is_ok_and(|bytes| {
            bytes
                .windows(CANARY.len())
                .any(|window| window == CANARY.as_bytes())
        })
    });
    assert!(in_db_bytes, "canary is stored in the database bytes");

    let rows = || -> i64 {
        rusqlite::Connection::open(&db_path)
            .expect("probe")
            .query_row(
                "SELECT (SELECT COUNT(*) FROM tasks) + (SELECT COUNT(*) FROM events)
                      + (SELECT COUNT(*) FROM audit_log) + (SELECT COUNT(*) FROM task_attempts)
                      + (SELECT COUNT(*) FROM route_selection_explanations)",
                [],
                |row| row.get(0),
            )
            .expect("count")
    };
    let before = rows();
    let registry = db
        .performance_registry(&record_request(PROJECT, T + 100, T + 50))
        .expect("registry");
    assert_eq!(rows(), before, "read writes no row");
    let serialized = serde_json::to_string(&registry).expect("serialize");
    assert!(
        !serialized.contains(CANARY),
        "registry emits no stored note"
    );
    assert!(!serialized.contains("other-task"));
    assert!(!serialized.contains("other-provider"));
    assert_eq!(registry.records.len(), 1);
    assert_eq!(registry.records[0].provider.value.as_deref(), Some("p-a"));

    // The other project reads only its own record.
    let other = db
        .performance_registry(&record_request(OTHER, T + 100, T + 50))
        .expect("other registry");
    assert_eq!(other.records.len(), 1);
    assert_eq!(
        other.records[0].provider.value.as_deref(),
        Some("other-provider")
    );
    let other_serialized = serde_json::to_string(&other).expect("serialize");
    assert!(!other_serialized.contains("p-a"));

    // Request refusals keep the fixed label without reading.
    for request in [
        record_request("global", T + 100, T + 50),
        record_request("bad project!", T + 100, T + 50),
        record_request(PROJECT, T + 100, T + 101),
        record_request(PROJECT, -1, 0),
        record_request(PROJECT, T + 100, -1),
    ] {
        assert_eq!(
            storage_label(db.performance_registry(&request)),
            "telemetry_registry"
        );
    }

    // Tampered stored rows fail closed with telemetry_payload.
    let simple = |name: &str| -> (PathBuf, Database) {
        let path = dir.path().join(name);
        let clock = StepClock::new(T);
        let mut db = open_db(&path, &clock);
        db.create_task(PROJECT, "x1", &clock, &Redactor::empty())
            .expect("create");
        record_route(&mut db, &clock, PROJECT, "x1", "p-a", "m-a", "low");
        complete(&mut db, &clock, PROJECT, "x1", T + 10);
        (path, db)
    };

    let (path, db) = simple("malformed-payload.sqlite");
    {
        let connection = rusqlite::Connection::open(&path).expect("tamper");
        connection
            .execute(
                "INSERT INTO events
                    (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
                 VALUES (?1, 'x1', 'cost_evidence_recorded', '{\"bogus\":true}', 1, ?2, 1)",
                rusqlite::params![PROJECT, T + 11],
            )
            .expect("insert");
    }
    assert_eq!(
        storage_label(db.performance_registry(&record_request(PROJECT, T + 100, T + 50))),
        "telemetry_payload"
    );

    let (path, db) = simple("bad-attempt.sqlite");
    {
        let connection = rusqlite::Connection::open(&path).expect("tamper");
        connection
            .execute("PRAGMA ignore_check_constraints = ON", [])
            .expect("ignore checks");
        connection
            .execute(
                "UPDATE task_attempts SET mode = 'bogus' WHERE project_id = ?1 AND task_id = 'x1'",
                rusqlite::params![PROJECT],
            )
            .expect("update");
    }
    assert_eq!(
        storage_label(db.performance_registry(&record_request(PROJECT, T + 100, T + 50))),
        "telemetry_payload"
    );

    let (path, db) = simple("bad-route.sqlite");
    {
        let connection = rusqlite::Connection::open(&path).expect("tamper");
        connection
            .execute(
                "UPDATE route_selection_explanations SET effective_json = 'not-json'
                 WHERE project_id = ?1 AND task_id = 'x1'",
                rusqlite::params![PROJECT],
            )
            .expect("update");
    }
    assert_eq!(
        storage_label(db.performance_registry(&record_request(PROJECT, T + 100, T + 50))),
        "telemetry_payload"
    );

    // Schema guard: the workflow-run table is required.
    let (path, db) = simple("missing-workflow-runs.sqlite");
    {
        let connection = rusqlite::Connection::open(&path).expect("tamper");
        connection
            .execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE extension_workflow_runs;")
            .expect("drop");
    }
    assert_eq!(
        storage_label(db.performance_registry(&record_request(PROJECT, T + 100, T + 50))),
        "telemetry_schema"
    );
}

#[test]
fn registry_is_bounded_to_the_record_cap_and_reports_truncation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("bounded.sqlite");
    let clock = StepClock::new(T);
    let empty = Redactor::empty();
    let mut db = open_db(&db_path, &clock);
    let total = MAX_PERFORMANCE_REGISTRY_RECORDS + 1;
    for index in 0..total {
        let task = format!("task-{index:02}");
        let model = format!("model-{index:02}");
        clock.at(T + 1);
        db.create_task(PROJECT, &task, &clock, &empty)
            .expect("create");
        record_route(&mut db, &clock, PROJECT, &task, "p-a", &model, "low");
        clock.at(T + 2);
        let claim = db
            .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
            .expect("claim")
            .expect("claimed");
        clock.at(T + 10 + index as i64);
        db.finish_task(
            PROJECT,
            &task,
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
    }
    let registry = db
        .performance_registry(&record_request(PROJECT, T + 1_000, T + 500))
        .expect("bounded registry");
    assert!(registry.validate().is_ok());
    assert_eq!(registry.records.len(), MAX_PERFORMANCE_REGISTRY_RECORDS);
    assert!(registry.truncated);
    assert_eq!(registry.records[0].model.value.as_deref(), Some("model-00"));
    assert_eq!(
        registry
            .records
            .last()
            .expect("last")
            .model
            .value
            .as_deref(),
        Some("model-63")
    );
}

#[test]
fn registry_truncation_across_two_classes_stays_valid() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("bounded-two-classes.sqlite");
    let clock = StepClock::new(T);
    let empty = Redactor::empty();
    let mut db = open_db(&db_path, &clock);
    // 64 `general` groups fill the record cap before the `workflow:alpha`
    // group, whose record is dropped while its class keeps a calibration row.
    for index in 0..MAX_PERFORMANCE_REGISTRY_RECORDS {
        let task = format!("task-{index:02}");
        let model = format!("model-{index:02}");
        clock.at(T + 1);
        db.create_task(PROJECT, &task, &clock, &empty)
            .expect("create");
        record_route(&mut db, &clock, PROJECT, &task, "p-a", &model, "low");
        clock.at(T + 2);
        let claim = db
            .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
            .expect("claim")
            .expect("claimed");
        clock.at(T + 10 + index as i64);
        db.finish_task(
            PROJECT,
            &task,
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
    }
    // One workflow-class task; its template install and workflow run rows are
    // seeded by SQL like the CLI fixture scenario (a workflow writer exists, but
    // it requires an active, reviewed install with a template entry point).
    clock.at(T + 1);
    db.create_task(PROJECT, "wf-task", &clock, &empty)
        .expect("create workflow task");
    record_route(
        &mut db, &clock, PROJECT, "wf-task", "p-wf", "model-wf", "medium",
    );
    clock.at(T + 2);
    let claim = db
        .claim_next_task(PROJECT, "worker-1", 3600, &clock, &empty)
        .expect("claim")
        .expect("claimed");
    clock.at(T + 20);
    db.finish_task(
        PROJECT,
        "wf-task",
        claim.task.version,
        LeaseProof {
            owner: "worker-1",
            lease_epoch: claim.lease.lease_epoch,
        },
        FinishOutcome::Completed,
        &clock,
        &empty,
    )
    .expect("finish workflow task");
    {
        let seed = rusqlite::Connection::open(&db_path).expect("seed");
        let digest = "b".repeat(64);
        let parameters_digest = "c".repeat(64);
        seed.execute(
            "INSERT INTO extension_installs
                (install_seq, install_scope, project_id, extension_id, version, extension_type,
                 integrity_digest, permission_digest, origin_kind, state, manifest_json,
                 instruction_body, file_count, installed_by, installed_at)
             VALUES (1, 'project', ?1, 'alpha', '1.2.0', 'workflow_template',
                     ?2, ?2, 'manual', 'installed_disabled', '{}', '', 0, 'owner', ?3)",
            rusqlite::params![PROJECT, digest, T + 3],
        )
        .expect("seed install");
        seed.execute(
            "INSERT INTO extension_workflow_runs
                (project_id, install_seq, install_scope, extension_id, version, run_key, task_id,
                 definition_digest, parameters_json, parameters_digest, plan_json, max_concurrency,
                 budget_units_total, budget_units_used, state, created_by, created_at, updated_at)
             VALUES (?1, 1, 'project', 'alpha', '1.2.0', 'run-wf', 'wf-task', ?2, '{}', ?3, '{}',
                     1, 1, 0, 'completed', 'owner', ?4, ?4)",
            rusqlite::params![PROJECT, digest, parameters_digest, T + 3],
        )
        .expect("seed workflow run");
    }
    let registry = db
        .performance_registry(&record_request(PROJECT, T + 1_000, T + 500))
        .expect("bounded two-class registry");
    assert!(registry.validate().is_ok());
    assert_eq!(registry.records.len(), MAX_PERFORMANCE_REGISTRY_RECORDS);
    assert!(registry.truncated);
    assert!(
        registry
            .records
            .iter()
            .all(|record| record.workload_class == "general")
    );
    assert_eq!(registry.calibration.len(), 2);
    assert_eq!(registry.calibration[0].workload_class, "general");
    assert_eq!(
        registry.calibration[0].estimation_samples.value,
        Some(MAX_PERFORMANCE_REGISTRY_RECORDS as u64)
    );
    assert_eq!(registry.calibration[1].workload_class, "workflow:alpha");
    assert_eq!(registry.calibration[1].estimation_samples.value, Some(1));
    assert_eq!(registry.calibration[1].held_out_samples.value, Some(0));
}
