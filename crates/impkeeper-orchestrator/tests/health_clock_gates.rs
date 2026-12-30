use std::path::{Path, PathBuf};
mod support;
use std::sync::{Arc, Barrier};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::{FailureClass, LimitScope, QuotaLabel, QuotaWindow, ResetWindow};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::{
    ActiveHealthConfigDraft, FailoverResolution, Orchestrator, OrchestratorError, ProbeOutcome,
    ProviderFailureDraft, ProviderFailureInput, ProviderRequestDraft, route_breaker_key,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::contract::{Effort, ErrorKind, ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{
    ActiveHealthDue, QuotaState, RouteCandidate, RouteRequirements, evaluate_active_health,
    next_window_reset,
};
use impkeeper_storage::{
    ClaimedTask, Database, LeaseProof, MIGRATIONS, PersistentFaultState, QuotaLineDraft,
    QuotaSnapshotDraft, QuotaWaitDraft, StorageError,
};
use rusqlite::Connection;

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-health-clock-canary-wp06";

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create_and_claim(orch: &mut Orchestrator, clock: &FixedClock, task: &str) -> ClaimedTask {
    orch.database_mut()
        .create_task(PROJECT, task, clock, &Redactor::empty())
        .expect("create task");
    orch.claim_next(PROJECT, "worker", 600, clock, &Redactor::empty())
        .expect("claim")
        .expect("claimed task")
}

fn save_checkpoint(orch: &mut Orchestrator, clock: &FixedClock, task: &str) -> u32 {
    orch.checkpoint(
        PROJECT,
        task,
        &impkeeper_orchestrator::CheckpointDraft::minimal(1, "fixture goal", "next step"),
        clock,
        &Redactor::empty(),
    )
    .expect("checkpoint")
    .version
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

fn line<'a>(scope_ref: &'a str, amount: u64) -> QuotaLineDraft<'a> {
    QuotaLineDraft {
        scope: LimitScope::Provider,
        scope_ref,
        window: QuotaWindow::Request,
        amount,
    }
}

fn record_snapshot(orch: &mut Orchestrator, clock: &FixedClock, limit: u64, used: u64) {
    orch.record_quota_snapshot(
        QuotaSnapshotDraft {
            project_id: PROJECT,
            scope: LimitScope::Provider,
            scope_ref: "openai",
            window: QuotaWindow::Request,
            label: QuotaLabel::Reported,
            limit_value: Some(limit),
            used_value: Some(used),
            reset_at: None,
            window_label: None,
        },
        clock,
    )
    .expect("snapshot");
}

fn error_label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(error) => error.label(),
    }
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected storage refusal"),
        Err(StorageError::InvalidInput(reason)) => {
            if reason == "health_clock_schema" {
                "health_clock_schema"
            } else {
                "invalid_input"
            }
        }
        Err(StorageError::Quota(reason)) => reason,
        Err(_) => "other",
    }
}

fn db_contains(path: &Path, needle: &str) -> bool {
    for candidate in [
        path.to_path_buf(),
        PathBuf::from(format!("{}-wal", path.display())),
    ] {
        if let Ok(bytes) = std::fs::read(&candidate)
            && bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        {
            return true;
        }
    }
    false
}

#[test]
fn health_clock_schema_fails_closed_on_schema_sixteen_then_upgrades() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 16) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);",
    )
    .unwrap();
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut legacy = Database::open(&db_path).unwrap();
    assert_eq!(legacy.schema_version().unwrap(), 16);
    assert!(!legacy.has_health_clock_schema().unwrap());
    assert_eq!(legacy.effective_now(&clock).unwrap(), 100);
    let key = "provider:openai:account:acct-a:model:gpt";
    assert_eq!(
        storage_label(legacy.persistent_fault(PROJECT, key)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.record_persistent_fault(PROJECT, key, FailureClass::Auth, &clock)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.clear_persistent_fault(PROJECT, key, "note", &clock, &redactor)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.persistent_fault_open(PROJECT, key)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.list_persistent_faults(PROJECT)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.list_active_health_configs(PROJECT)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.set_active_health_config(
            ActiveHealthConfigDraft {
                project_id: PROJECT,
                breaker_key: key,
                enabled: true,
                interval_s: 60,
                window_s: 3600,
                max_probes_per_window: 2,
            },
            &clock
        )),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.active_health_config(PROJECT, key)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.reserve_active_health_probe(PROJECT, key, &clock)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.complete_active_health_probe(
            PROJECT,
            1,
            ProbeOutcome::Success,
            3,
            600,
            &clock
        )),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.list_active_health_probes(PROJECT, key)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(legacy.clock_watermark()),
        "health_clock_schema"
    );

    let applied = legacy.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 35);
    assert_eq!(applied[0].name, "0017_route_health_clock");
    assert_eq!(applied[1].name, "0018_context_engine");
    assert_eq!(applied[2].name, "0019_context_profiles");
    assert_eq!(applied[3].name, "0020_context_inspector_cache");
    assert_eq!(applied[4].name, "0021_project_knowledge");
    assert_eq!(applied[5].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[6].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[7].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[8].name, "0025_knowledge_telemetry");
    assert_eq!(applied[9].name, "0026_extensions");
    assert_eq!(applied[11].name, "0028_extension_workers");
    assert_eq!(applied[12].version, 29);
    assert_eq!(applied[12].name, "0029_extension_hooks_workflows");
    assert_eq!(legacy.schema_version().unwrap(), 51);
    assert!(legacy.has_health_clock_schema().unwrap());
    assert_eq!(
        legacy.get_task(PROJECT, "legacy-task").unwrap().status,
        TaskStatus::Queued
    );
    assert!(legacy.list_persistent_faults(PROJECT).unwrap().is_empty());
    assert!(
        legacy
            .list_active_health_configs(PROJECT)
            .unwrap()
            .is_empty()
    );
    assert_eq!(legacy.clock_watermark().unwrap(), 0);
}

#[test]
fn persistent_fault_record_correct_and_gate_exclusion() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("faults.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open_orch(&path, &clock);
    let claimed = create_and_claim(&mut orch, &clock, "fault-task");
    record_snapshot(&mut orch, &clock, 100, 10);
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let requirements = RouteRequirements::default();
    let lines = [line("openai", 20)];
    let key = route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");

    // Transient classes never create a persistent fault.
    assert_eq!(
        error_label(orch.record_persistent_fault(PROJECT, &key, FailureClass::Throttling, &clock)),
        "health_fault_class"
    );
    // Invalid identity fails closed.
    assert_eq!(
        error_label(orch.record_persistent_fault(PROJECT, "bad key!", FailureClass::Auth, &clock)),
        "health_identity"
    );
    let fault = orch
        .record_persistent_fault(PROJECT, &key, FailureClass::Auth, &clock)
        .unwrap();
    assert_eq!(fault.state, PersistentFaultState::Open);
    assert_eq!(fault.failure_class, FailureClass::Auth);
    assert!(orch.persistent_fault_open(PROJECT, &key).unwrap());
    assert!(orch.persistent_fault(OTHER, &key).unwrap().is_none());

    // Durable across reopen.
    drop(orch);
    let mut orch = open_orch(&path, &clock);
    assert!(orch.persistent_fault_open(PROJECT, &key).unwrap());
    let task_before = orch.database().get_task(PROJECT, "fault-task").unwrap();
    let refused = orch.admit_provider_request(
        ProviderRequestDraft {
            project_id: PROJECT,
            task_id: "fault-task",
            expected_task_version: task_before.version,
            proof: LeaseProof {
                owner: &claimed.lease.owner,
                lease_epoch: claimed.lease.lease_epoch,
            },
            reservation_id: "res-fault",
            lines: &lines,
            candidates: &candidates,
            requirements: &requirements,
        },
        None,
        &impkeeper_orchestrator::TaskAuthorityRefs::default(),
        &clock,
    );
    assert_eq!(error_label(refused), "no_eligible_route");
    assert_eq!(
        storage_label(
            orch.database()
                .list_quota_reservation_lines(PROJECT, "res-fault")
        ),
        "quota_reservation_missing"
    );
    let task_after = orch.database().get_task(PROJECT, "fault-task").unwrap();
    assert_eq!(task_after.version, task_before.version);
    assert_eq!(task_after.status, task_before.status);

    // Correction validation order and fail-closed redaction.
    assert_eq!(
        error_label(orch.clear_persistent_fault(PROJECT, &key, "", &clock, &redactor)),
        "health_note"
    );
    assert_eq!(
        error_label(orch.clear_persistent_fault(PROJECT, &key, "bad\nnote", &clock, &redactor)),
        "health_note"
    );
    let long = "a".repeat(257);
    assert_eq!(
        error_label(orch.clear_persistent_fault(PROJECT, &key, &long, &clock, &redactor)),
        "health_note"
    );
    let canary_note = format!("account {CANARY} re-authenticated");
    assert_eq!(
        error_label(orch.clear_persistent_fault(PROJECT, &key, &canary_note, &clock, &redactor)),
        "health_redaction"
    );
    assert!(orch.persistent_fault_open(PROJECT, &key).unwrap());
    assert_eq!(
        error_label(orch.clear_persistent_fault(
            PROJECT,
            "provider:openai:account:missing:model:gpt",
            "fixed",
            &clock,
            &redactor
        )),
        "health_fault_missing"
    );

    assert_eq!(
        error_label(orch.clear_persistent_fault(OTHER, &key, "other project", &clock, &redactor)),
        "health_fault_missing"
    );
    assert!(orch.persistent_fault_open(PROJECT, &key).unwrap());
    orch.record_breaker_failure(PROJECT, &key, FailureClass::Outage, 10, 60, &clock)
        .unwrap();
    let breaker_before = orch.list_breaker_records(PROJECT).unwrap();
    assert_eq!(breaker_before.len(), 1);

    let corrected = orch
        .clear_persistent_fault(PROJECT, &key, "re-authenticated account", &clock, &redactor)
        .unwrap();
    assert_eq!(corrected.state, PersistentFaultState::Corrected);
    assert_eq!(
        corrected.correction_note.as_deref(),
        Some("re-authenticated account")
    );
    assert!(corrected.corrected_at.is_some());
    // Correction never opens or closes a transient breaker.
    assert_eq!(orch.list_breaker_records(PROJECT).unwrap(), breaker_before);
    assert_eq!(breaker_before[0].state.as_str(), "closed");
    assert_eq!(breaker_before[0].consecutive_failures, 1);
    assert_eq!(
        error_label(orch.clear_persistent_fault(PROJECT, &key, "again", &clock, &redactor)),
        "health_fault_state"
    );

    // A cleared fault can be recorded again and no longer blocks admission.
    orch.record_persistent_fault(PROJECT, &key, FailureClass::Permission, &clock)
        .unwrap();
    orch.clear_persistent_fault(PROJECT, &key, "permission fixed", &clock, &redactor)
        .unwrap();
    let admitted = orch
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "fault-task",
                expected_task_version: task_before.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-ok",
                lines: &lines,
                candidates: &candidates,
                requirements: &requirements,
            },
            None,
            &impkeeper_orchestrator::TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("admit after correction");
    assert_eq!(admitted.reservation[0].state.as_str(), "reserved");

    // Listing is bounded and deterministic while lookups stay complete.
    for index in 0..260 {
        let key = format!("provider:openai:account:acct-{index:03}:model:gpt");
        orch.record_persistent_fault(PROJECT, &key, FailureClass::Quota, &clock)
            .unwrap();
    }
    let listed = orch.list_persistent_faults(PROJECT).unwrap();
    assert_eq!(listed.len(), 256);
    assert_eq!(
        listed[0].breaker_key,
        "provider:openai:account:acct-000:model:gpt"
    );
    assert!(
        listed
            .windows(2)
            .all(|pair| pair[0].breaker_key < pair[1].breaker_key)
    );
    assert!(
        orch.persistent_fault_open(PROJECT, "provider:openai:account:acct-259:model:gpt")
            .unwrap()
    );
    assert!(!db_contains(&path, CANARY));
    assert!(!db_contains(&path, "fixture-health-clock-canary-wp06"));
}

#[test]
fn active_health_config_probe_budget_and_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("health.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    let key = route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");

    // Passive health by default: no configuration row, no due probe.
    assert!(orch.active_health_config(PROJECT, &key).unwrap().is_none());
    assert_eq!(
        error_label(orch.reserve_active_health_probe(PROJECT, &key, &clock)),
        "health_probe_disabled"
    );
    assert_eq!(
        evaluate_active_health(false, 60, 3600, 2, None, false, 0, NOW),
        ActiveHealthDue::Disabled
    );

    // Configuration validation order: identity before bounds.
    assert_eq!(
        error_label(orch.set_active_health_config(
            ActiveHealthConfigDraft {
                project_id: PROJECT,
                breaker_key: "bad key!",
                enabled: true,
                interval_s: 0,
                window_s: 1,
                max_probes_per_window: 0,
            },
            &clock
        )),
        "health_identity"
    );
    for (interval_s, window_s, max_probes) in [
        (0, 3600, 1),
        (86_401, 3600, 1),
        (60, 59, 1),
        (60, 86_401, 1),
        (60, 3600, 0),
        (60, 3600, 33),
    ] {
        assert_eq!(
            error_label(orch.set_active_health_config(
                ActiveHealthConfigDraft {
                    project_id: PROJECT,
                    breaker_key: &key,
                    enabled: true,
                    interval_s,
                    window_s,
                    max_probes_per_window: max_probes,
                },
                &clock
            )),
            "health_config"
        );
    }
    let disabled = orch
        .set_active_health_config(
            ActiveHealthConfigDraft {
                project_id: PROJECT,
                breaker_key: &key,
                enabled: false,
                interval_s: 60,
                window_s: 3600,
                max_probes_per_window: 2,
            },
            &clock,
        )
        .unwrap();
    assert!(!disabled.enabled);
    assert_eq!(
        error_label(orch.reserve_active_health_probe(PROJECT, &key, &clock)),
        "health_probe_disabled"
    );

    let config = orch
        .set_active_health_config(
            ActiveHealthConfigDraft {
                project_id: PROJECT,
                breaker_key: &key,
                enabled: true,
                interval_s: 60,
                window_s: 3600,
                max_probes_per_window: 2,
            },
            &clock,
        )
        .unwrap();
    assert!(config.enabled);
    assert_eq!(orch.list_active_health_configs(PROJECT).unwrap().len(), 1);

    // Reserve -> pending slot blocks a second reservation; completion records outcomes.
    let probe1 = orch
        .reserve_active_health_probe(PROJECT, &key, &clock)
        .unwrap();
    assert_eq!(probe1.reserved_at, NOW);
    assert_eq!(
        error_label(orch.reserve_active_health_probe(PROJECT, &key, &clock)),
        "health_probe_in_flight"
    );
    assert_eq!(
        error_label(orch.complete_active_health_probe(
            PROJECT,
            9_999,
            ProbeOutcome::Success,
            3,
            600,
            &clock
        )),
        "health_probe_missing"
    );
    assert_eq!(
        error_label(orch.complete_active_health_probe(
            PROJECT,
            probe1.seq,
            ProbeOutcome::Success,
            0,
            600,
            &clock
        )),
        "breaker_config"
    );
    let done1 = orch
        .complete_active_health_probe(PROJECT, probe1.seq, ProbeOutcome::Success, 3, 600, &clock)
        .unwrap();
    assert_eq!(done1.outcome.as_deref(), Some("success"));
    assert_eq!(
        error_label(orch.complete_active_health_probe(
            PROJECT,
            probe1.seq,
            ProbeOutcome::Success,
            3,
            600,
            &clock
        )),
        "health_probe_state"
    );
    // Closed breaker row written by the success outcome.
    let breaker = orch.breaker_state(PROJECT, &key, &clock).unwrap();
    assert_eq!(breaker.state.as_str(), "closed");

    // Not due before the interval elapsed.
    clock.advance(30);
    assert_eq!(
        error_label(orch.reserve_active_health_probe(PROJECT, &key, &clock)),
        "health_probe_not_due"
    );
    clock.advance(30);
    let probe2 = orch
        .reserve_active_health_probe(PROJECT, &key, &clock)
        .unwrap();
    assert_eq!(
        evaluate_active_health(true, 60, 3600, 2, Some(NOW + 60), false, 2, NOW + 120),
        ActiveHealthDue::LimitExhausted {
            next_window_at: NOW + 3600
        }
    );
    let failed2 = orch
        .complete_active_health_probe(
            PROJECT,
            probe2.seq,
            ProbeOutcome::Failure(FailureClass::Outage),
            1,
            600,
            &clock,
        )
        .unwrap();
    assert_eq!(failed2.outcome.as_deref(), Some("failure"));
    let opened = orch.breaker_state(PROJECT, &key, &clock).unwrap();
    assert_eq!(opened.state.as_str(), "open");
    assert_eq!(opened.open_until, Some(NOW + 60 + 600));

    // Per-window budget exhausted (2 of 2 spent in this window).
    clock.advance(60);
    assert_eq!(
        error_label(orch.reserve_active_health_probe(PROJECT, &key, &clock)),
        "health_probe_limit"
    );

    // Next window rolls on the injected clock and a success closes the breaker
    // but never clears an open persistent fault.
    orch.record_persistent_fault(PROJECT, &key, FailureClass::InvalidInput, &clock)
        .unwrap();
    clock.advance(3600);
    let probe3 = orch
        .reserve_active_health_probe(PROJECT, &key, &clock)
        .unwrap();
    orch.complete_active_health_probe(PROJECT, probe3.seq, ProbeOutcome::Success, 1, 600, &clock)
        .unwrap();
    assert_eq!(
        orch.breaker_state(PROJECT, &key, &clock)
            .unwrap()
            .state
            .as_str(),
        "closed"
    );
    assert!(orch.persistent_fault_open(PROJECT, &key).unwrap());
    let probes = orch.list_active_health_probes(PROJECT, &key).unwrap();
    assert_eq!(probes.len(), 3);
    assert!(probes.windows(2).all(|pair| pair[0].seq < pair[1].seq));

    // A persistent probe failure records a durable fault and never opens the breaker.
    let key2 = route_breaker_key(ProviderKind::OpenAi, "acct-b", "gpt");
    orch.set_active_health_config(
        ActiveHealthConfigDraft {
            project_id: PROJECT,
            breaker_key: &key2,
            enabled: true,
            interval_s: 1,
            window_s: 3600,
            max_probes_per_window: 2,
        },
        &clock,
    )
    .unwrap();
    let p4 = orch
        .reserve_active_health_probe(PROJECT, &key2, &clock)
        .unwrap();
    orch.complete_active_health_probe(
        PROJECT,
        p4.seq,
        ProbeOutcome::Failure(FailureClass::InvalidInput),
        1,
        60,
        &clock,
    )
    .unwrap();
    assert!(orch.persistent_fault_open(PROJECT, &key2).unwrap());
    assert!(
        orch.list_breaker_records(PROJECT)
            .unwrap()
            .iter()
            .all(|record| record.breaker_key != key2)
    );

    // Two-connection budget race: exactly the configured probes are admitted
    // into one window (one completed + one pending = budget of 2).
    let key3 = route_breaker_key(ProviderKind::OpenAi, "acct-c", "gpt");
    orch.set_active_health_config(
        ActiveHealthConfigDraft {
            project_id: PROJECT,
            breaker_key: &key3,
            enabled: true,
            interval_s: 1,
            window_s: 3600,
            max_probes_per_window: 2,
        },
        &clock,
    )
    .unwrap();
    let base = orch
        .reserve_active_health_probe(PROJECT, &key3, &clock)
        .unwrap();
    orch.complete_active_health_probe(PROJECT, base.seq, ProbeOutcome::Success, 1, 60, &clock)
        .unwrap();
    clock.advance(1);
    let race_now = clock.now_unix_seconds();
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for index in 0..2 {
        let path = path.clone();
        let barrier = barrier.clone();
        let key3 = key3.clone();
        handles.push(std::thread::spawn(move || {
            let clock = Arc::new(FixedClock::new(race_now));
            let mut orch = Orchestrator::open(
                &path,
                clock.as_ref(),
                &mut DeterministicRandom::new(11 + index),
            )
            .expect("open orchestrator");
            barrier.wait();
            match orch.reserve_active_health_probe(PROJECT, &key3, clock.as_ref()) {
                Ok(_) => "ok".to_string(),
                Err(error) => error.label().to_string(),
            }
        }));
    }
    let labels: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(
        labels.iter().filter(|label| *label == "ok").count(),
        1,
        "{labels:?}"
    );
    assert_eq!(
        labels
            .iter()
            .filter(|label| *label == "health_probe_in_flight")
            .count(),
        1,
        "{labels:?}"
    );
    let pending: Vec<_> = orch
        .list_active_health_probes(PROJECT, &key3)
        .unwrap()
        .into_iter()
        .filter(|probe| probe.completed_at.is_none())
        .collect();
    assert_eq!(pending.len(), 1);
    orch.complete_active_health_probe(
        PROJECT,
        pending[0].seq,
        ProbeOutcome::Success,
        1,
        60,
        &clock,
    )
    .unwrap();
    // Budget of 2 spent in this window; no third probe until the window rolls.
    clock.advance(1);
    assert_eq!(
        error_label(orch.reserve_active_health_probe(PROJECT, &key3, &clock)),
        "health_probe_limit"
    );
    clock.advance(3600);
    let next = orch
        .reserve_active_health_probe(PROJECT, &key3, &clock)
        .unwrap();
    assert!(next.seq > 0);

    // Bounded deterministic config and probe listings (256 rows).
    for index in 0..260 {
        let key_cfg = format!("cfg-{index:03}");
        orch.set_active_health_config(
            ActiveHealthConfigDraft {
                project_id: PROJECT,
                breaker_key: &key_cfg,
                enabled: false,
                interval_s: 60,
                window_s: 3600,
                max_probes_per_window: 1,
            },
            &clock,
        )
        .unwrap();
    }
    let configs = orch.list_active_health_configs(PROJECT).unwrap();
    assert_eq!(configs.len(), 256);
    assert!(
        configs
            .windows(2)
            .all(|pair| pair[0].breaker_key < pair[1].breaker_key)
    );
    {
        let raw = Connection::open(&path).unwrap();
        for index in 0..260 {
            raw.execute(
                "INSERT INTO active_health_probes (project_id, breaker_key, reserved_at, completed_at, outcome, failure_class) VALUES (?1, 'probe-bound', ?2, ?2, 'success', NULL)",
                rusqlite::params![PROJECT, NOW + index],
            )
            .unwrap();
        }
    }
    let bounded = orch
        .list_active_health_probes(PROJECT, "probe-bound")
        .unwrap();
    assert_eq!(bounded.len(), 256);
    assert!(bounded.windows(2).all(|pair| pair[0].seq < pair[1].seq));
}

#[test]
fn partial_schema_fails_closed_and_schema_sixteen_orchestrator_wrappers_keep_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let partial_path = dir.path().join("partial.sqlite");
    let clock = FixedClock::new(NOW);
    drop(open_orch(&partial_path, &clock));
    {
        let raw = Connection::open(&partial_path).unwrap();
        raw.execute_batch("DROP TABLE clock_watermark").unwrap();
    }
    let mut partial = Database::open(&partial_path).unwrap();
    assert_eq!(
        storage_label(partial.has_health_clock_schema()),
        "health_clock_schema"
    );
    let key = route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");
    assert_eq!(
        storage_label(partial.persistent_fault(PROJECT, &key)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(partial.effective_now(&clock)),
        "health_clock_schema"
    );
    assert_eq!(
        storage_label(partial.breaker_state(PROJECT, &key, &clock)),
        "health_clock_schema"
    );

    let wrapper_path = dir.path().join("wrapper.sqlite");
    let raw = Connection::open(&wrapper_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 16) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    drop(raw);
    let wrapper_clock = FixedClock::new(100);
    let redactor = Redactor::new([CANARY]).unwrap();
    let legacy = Database::open(&wrapper_path).unwrap();
    assert_eq!(legacy.schema_version().unwrap(), 16);
    let mut wrapper = Orchestrator::from_database(legacy);
    assert_eq!(
        error_label(wrapper.record_persistent_fault(
            PROJECT,
            &key,
            FailureClass::Auth,
            &wrapper_clock
        )),
        "invalid_input"
    );
    assert_eq!(
        error_label(wrapper.clear_persistent_fault(
            PROJECT,
            &key,
            "fixed",
            &wrapper_clock,
            &redactor
        )),
        "invalid_input"
    );
    assert_eq!(
        error_label(wrapper.set_active_health_config(
            ActiveHealthConfigDraft {
                project_id: PROJECT,
                breaker_key: &key,
                enabled: true,
                interval_s: 60,
                window_s: 3600,
                max_probes_per_window: 2,
            },
            &wrapper_clock
        )),
        "invalid_input"
    );
    assert_eq!(
        error_label(wrapper.reserve_active_health_probe(PROJECT, &key, &wrapper_clock)),
        "invalid_input"
    );
    assert_eq!(error_label(wrapper.clock_watermark()), "invalid_input");
    assert_eq!(wrapper.effective_now(&wrapper_clock).unwrap(), 100);
    assert_eq!(
        wrapper
            .next_window_reset(ResetWindow::Daily, "Europe/Berlin", &wrapper_clock)
            .unwrap(),
        82_800
    );
}

#[test]
fn failure_handler_excludes_persistent_fault_and_leaves_task_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failure-fault.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open_orch(&path, &clock);
    create_and_claim(&mut orch, &clock, "failure-task");
    save_checkpoint(&mut orch, &clock, "failure-task");
    let key = route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");
    orch.record_persistent_fault(PROJECT, &key, FailureClass::Auth, &clock)
        .unwrap();
    let before = orch.database().get_task(PROJECT, "failure-task").unwrap();
    let lease_before = orch.database().get_lease(PROJECT, "failure-task").unwrap();
    let candidates = [candidate(ProviderKind::OpenAi, "acct-a", "gpt")];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let mut random = DeterministicRandom::new(5);
    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "failure-task",
                expected_task_version: before.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::ServerError),
                breaker_key: &key,
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: None,
                decision_note: "server error",
                authority: None,
                authority_refs: &impkeeper_orchestrator::TaskAuthorityRefs::default(),
            },
            &clock,
            &mut random,
            &redactor,
        )
        .unwrap();
    let decision = match resolution {
        FailoverResolution::Recorded(decision) => decision,
        other => panic!("expected recorded decision, got {other:?}"),
    };
    assert!(decision.selected_provider.is_none());
    assert!(
        decision
            .exclusions
            .iter()
            .any(|exclusion| exclusion.reason == "persistent_fault")
    );
    let after = orch.database().get_task(PROJECT, "failure-task").unwrap();
    assert_eq!(after.version, before.version);
    assert_eq!(after.status, before.status);
    assert_eq!(
        orch.database().get_lease(PROJECT, "failure-task").unwrap(),
        lease_before
    );
    assert_eq!(
        orch.list_failover_decisions(PROJECT, "failure-task")
            .unwrap()
            .len(),
        1
    );
    assert!(orch.persistent_fault_open(PROJECT, &key).unwrap());
    assert!(!db_contains(&path, CANARY));
}

#[test]
fn active_health_probe_completion_rolls_back_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollback.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    let key = route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");
    orch.set_active_health_config(
        ActiveHealthConfigDraft {
            project_id: PROJECT,
            breaker_key: &key,
            enabled: true,
            interval_s: 60,
            window_s: 3600,
            max_probes_per_window: 2,
        },
        &clock,
    )
    .unwrap();
    let probe = orch
        .reserve_active_health_probe(PROJECT, &key, &clock)
        .unwrap();
    // Late failure after the breaker insert: the whole completion rolls back.
    {
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch(
            "CREATE TRIGGER health_probe_rollback BEFORE UPDATE ON active_health_probes
             BEGIN SELECT RAISE(ABORT, 'health_probe_rollback'); END",
        )
        .unwrap();
    }
    assert!(
        orch.complete_active_health_probe(
            PROJECT,
            probe.seq,
            ProbeOutcome::Success,
            3,
            600,
            &clock
        )
        .is_err()
    );
    assert!(orch.list_breaker_records(PROJECT).unwrap().is_empty());
    let probes = orch.list_active_health_probes(PROJECT, &key).unwrap();
    assert_eq!(probes.len(), 1);
    assert!(probes[0].completed_at.is_none());
    {
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch("DROP TRIGGER health_probe_rollback")
            .unwrap();
    }
    let done = orch
        .complete_active_health_probe(PROJECT, probe.seq, ProbeOutcome::Success, 3, 600, &clock)
        .unwrap();
    assert!(done.completed_at.is_some());
    assert_eq!(orch.list_breaker_records(PROJECT).unwrap().len(), 1);
}

#[test]
fn dst_window_resets_and_backward_clock_watermark() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clock.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    let redactor = Redactor::new([CANARY]).unwrap();

    // Provider-level plus orchestrator-wrapper DST reset boundaries.
    clock.set(1_774_749_600); // 2026-03-29 04:00 Europe/Berlin (CEST)
    assert_eq!(
        next_window_reset(
            ResetWindow::Daily,
            clock.now_unix_seconds(),
            "Europe/Berlin"
        )
        .unwrap(),
        1_774_821_600
    );
    assert_eq!(
        orch.next_window_reset(ResetWindow::Daily, "Europe/Berlin", &clock)
            .unwrap(),
        1_774_821_600
    );
    assert_eq!(
        error_label(orch.next_window_reset(ResetWindow::Weekly, "Mars/Olympus", &clock)),
        "health_zone"
    );
    clock.set(1_792_879_200); // 2026-10-25 00:00 Europe/Berlin (25h local day)
    assert_eq!(
        orch.next_window_reset(ResetWindow::Daily, "Europe/Berlin", &clock)
            .unwrap(),
        1_792_969_200
    );
    clock.set(NOW);

    // Breaker opened until NOW+30; observe at NOW+100 advances the watermark
    // and moves the expired breaker to half_open.
    let key = route_breaker_key(ProviderKind::OpenAi, "acct-a", "gpt");
    orch.record_breaker_failure(PROJECT, &key, FailureClass::Outage, 1, 30, &clock)
        .unwrap();
    clock.advance(100);
    assert_eq!(
        orch.breaker_state(PROJECT, &key, &clock)
            .unwrap()
            .state
            .as_str(),
        "half_open"
    );
    assert_eq!(orch.clock_watermark().unwrap(), NOW + 100);
    clock.set(NOW + 10);
    assert_eq!(orch.effective_now(&clock).unwrap(), NOW + 100);
    // A backward jump never reverses the half-open transition.
    assert_eq!(
        orch.breaker_state(PROJECT, &key, &clock)
            .unwrap()
            .state
            .as_str(),
        "half_open"
    );

    // An open breaker whose open_until is in the past for the watermark is
    // treated as expired by the admission gate even after the clock jumps back.
    let gate_path = dir.path().join("gate.sqlite");
    let gate_clock = FixedClock::new(NOW);
    let mut gate = open_orch(&gate_path, &gate_clock);
    let key2 = route_breaker_key(ProviderKind::OpenAi, "acct-b", "gpt");
    gate.record_breaker_failure(PROJECT, &key2, FailureClass::Outage, 1, 30, &gate_clock)
        .unwrap();
    gate_clock.set(NOW + 100);
    gate.breaker_state(PROJECT, "unrelated:key", &gate_clock)
        .unwrap();
    assert_eq!(gate.clock_watermark().unwrap(), NOW + 100);
    gate_clock.set(NOW + 10);
    let claimed = create_and_claim(&mut gate, &gate_clock, "gate-task");
    let snapshot_clock = FixedClock::new(NOW);
    gate.record_quota_snapshot(
        QuotaSnapshotDraft {
            project_id: PROJECT,
            scope: LimitScope::Provider,
            scope_ref: "openai",
            window: QuotaWindow::Request,
            label: QuotaLabel::Reported,
            limit_value: Some(100),
            used_value: Some(10),
            reset_at: None,
            window_label: None,
        },
        &snapshot_clock,
    )
    .unwrap();
    let candidates = [candidate(ProviderKind::OpenAi, "acct-b", "gpt")];
    let requirements = RouteRequirements::default();
    let lines = [line("openai", 20)];
    let admitted = gate
        .admit_provider_request(
            ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "gate-task",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "res-watermark",
                lines: &lines,
                candidates: &candidates,
                requirements: &requirements,
            },
            None,
            &impkeeper_orchestrator::TaskAuthorityRefs::default(),
            &gate_clock,
        )
        .expect("expired breaker under watermark must not exclude the route");
    assert_eq!(admitted.route.account_id, "acct-b");
    // A still-unexpired open breaker stays open under the watermark.
    let key3 = route_breaker_key(ProviderKind::OpenAi, "acct-c", "gpt");
    gate.record_breaker_failure(PROJECT, &key3, FailureClass::Outage, 1, 30, &gate_clock)
        .unwrap();
    gate_clock.set(NOW + 10);
    let unexpired = gate.breaker_state(PROJECT, &key3, &gate_clock).unwrap();
    assert_eq!(unexpired.state.as_str(), "open");
    assert_eq!(unexpired.open_until, Some(NOW + 130));

    // Quota wait: a not-due wait stays refused on a backward jump; a wait that
    // is due under the watermark resumes even when the raw clock moved back.
    let early_path = dir.path().join("early.sqlite");
    let early_clock = FixedClock::new(NOW);
    let mut early = open_orch(&early_path, &early_clock);
    let early_claim = create_and_claim(&mut early, &early_clock, "early-task");
    save_checkpoint(&mut early, &early_clock, "early-task");
    let version = early
        .database()
        .get_task(PROJECT, "early-task")
        .unwrap()
        .version;
    let waited = early
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "early-task",
                expected_version: version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: Some(NOW + 50),
                wait_source: "reported_reset",
            },
            &early_clock,
            &redactor,
        )
        .unwrap();
    early_clock.set(NOW - 10);
    assert_eq!(
        storage_label(early.database_mut().resume_task(
            PROJECT,
            "early-task",
            waited.version,
            &early_clock,
            &redactor
        )),
        "quota_wait_not_due"
    );
    let early_unchanged = early.database().get_task(PROJECT, "early-task").unwrap();
    assert_eq!(early_unchanged.status, TaskStatus::WaitingForQuota);
    assert_eq!(early_unchanged.version, waited.version);
    assert_eq!(early_unchanged.next_eligible_at, Some(NOW + 50));

    let due_path = dir.path().join("due.sqlite");
    let due_clock = FixedClock::new(NOW);
    let mut due_orch = open_orch(&due_path, &due_clock);
    create_and_claim(&mut due_orch, &due_clock, "due-task");
    save_checkpoint(&mut due_orch, &due_clock, "due-task");
    let due_version = due_orch
        .database()
        .get_task(PROJECT, "due-task")
        .unwrap()
        .version;
    let due_wait = due_orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "due-task",
                expected_version: due_version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: Some(NOW + 45),
                wait_source: "reported_reset",
            },
            &due_clock,
            &redactor,
        )
        .unwrap();
    due_clock.set(NOW + 100);
    due_orch
        .breaker_state(PROJECT, "unrelated:key2", &due_clock)
        .unwrap();
    assert_eq!(due_orch.clock_watermark().unwrap(), NOW + 100);
    due_clock.set(NOW + 20);
    let resumed = due_orch
        .database_mut()
        .resume_task(PROJECT, "due-task", due_wait.version, &due_clock, &redactor)
        .unwrap();
    assert_eq!(resumed.status, TaskStatus::Queued);
    let _ = early_claim;
    assert!(!db_contains(&path, CANARY));
}

#[test]
fn quota_health_modules_contain_no_wall_clock_sleep_or_ambient_time() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = [
        "crates/impkeeper-core/src/adaptive_routing.rs",
        "crates/impkeeper-providers/src/adaptive_router.rs",
        "crates/impkeeper-providers/src/quota_failover.rs",
        "crates/impkeeper-storage/src/quota.rs",
        "crates/impkeeper-storage/src/health.rs",
        "crates/impkeeper-orchestrator/src/failover.rs",
        "crates/impkeeper-orchestrator/src/health.rs",
    ];
    let forbidden = [
        "thread::sleep",
        "sleep(",
        "Instant::now",
        "SystemTime::now",
        "TimeZone::system",
        "Timestamp::now",
        "Zoned::now",
        "Local::now",
    ];
    for relative in files {
        let text = std::fs::read_to_string(root.join(relative)).expect("read source");
        let code = text.split("#[cfg(test)]").next().unwrap_or(&text);
        for token in forbidden {
            assert!(
                !code.contains(token),
                "{relative} contains forbidden wall-clock token {token}"
            );
        }
    }
}
