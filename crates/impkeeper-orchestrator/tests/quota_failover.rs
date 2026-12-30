use std::collections::HashMap;
mod support;
use std::path::{Path, PathBuf};

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::{EventEnvelope, EventType};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::live::LiveRouteKey;
use impkeeper_core::quota::{PlanQuotaReadingClass, plan_quota_reading_is_stale};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::{
    BreakerState, CheckpointDraft, DecisionExclusionDraft, FailoverDecisionDraft, FailureClass,
    LimitScope, Orchestrator, OrchestratorError, ProjectPolicy, QuotaLabel, QuotaLineDraft,
    QuotaReserveDraft, QuotaSnapshotDraft, QuotaWaitDraft, QuotaWindow, ReservationState,
    RouteMode, ThresholdStage,
};
use impkeeper_providers::quota_probe::PlanQuotaReading;
use impkeeper_providers::quota_usage::parse_subscription_quota_usage;
use impkeeper_providers::subscription::SubscriptionRoute;
use impkeeper_storage::{
    Database, FinishOutcome, LeaseProof, MIGRATIONS, ReadBackMode, ReplayOutcome,
    SqliteEffectReceiver, StorageError,
};
use rusqlite::Connection;

const PROJECT: &str = "project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-quota-canary-wp06";

fn open(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(5))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create(orch: &mut Orchestrator, clock: &FixedClock, task: &str) {
    orch.database_mut()
        .create_task(PROJECT, task, clock, &Redactor::empty())
        .expect("create task");
}

fn snapshot(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    scope: LimitScope,
    scope_ref: &str,
    window: QuotaWindow,
    limit: u64,
    used: u64,
) {
    orch.record_quota_snapshot(
        QuotaSnapshotDraft {
            project_id: PROJECT,
            scope,
            scope_ref,
            window,
            label: QuotaLabel::Reported,
            limit_value: Some(limit),
            used_value: Some(used),
            reset_at: None,
            window_label: None,
        },
        clock,
    )
    .expect("record snapshot");
}

fn events(orch: &Orchestrator, task: &str) -> Vec<EventEnvelope> {
    match orch
        .database()
        .replay(PROJECT, task, None)
        .expect("replay events")
    {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn quota_label(error: &OrchestratorError) -> &'static str {
    error.label()
}

#[test]
fn quota_ledger_reservations_settle_refund_and_bundle_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ledger.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open(&path, &clock);
    snapshot(
        &mut orch,
        &clock,
        LimitScope::Project,
        PROJECT,
        QuotaWindow::Daily,
        100,
        0,
    );
    snapshot(
        &mut orch,
        &clock,
        LimitScope::Task,
        "task-a",
        QuotaWindow::Token,
        50,
        0,
    );
    let line = |scope, scope_ref, window, amount| QuotaLineDraft {
        scope,
        scope_ref,
        window,
        amount,
    };

    // Reserve, refuse beyond the limit with no row, settle below the
    // reservation (refund), settle above it only when headroom exists.
    let first = [line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 60)];
    let reserved = orch
        .reserve_quota(
            QuotaReserveDraft {
                project_id: PROJECT,
                reservation_id: "r1",
                lines: &first,
            },
            &clock,
        )
        .unwrap();
    assert_eq!(reserved[0].state, ReservationState::Reserved);
    let refused = orch
        .reserve_quota(
            QuotaReserveDraft {
                project_id: PROJECT,
                reservation_id: "r2",
                lines: &[line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 50)],
            },
            &clock,
        )
        .unwrap_err();
    assert_eq!(quota_label(&refused), "quota_exceeded");
    assert_eq!(
        quota_label(&orch.quota_reservation_lines(PROJECT, "r2").unwrap_err()),
        "quota_reservation_missing"
    );
    let settled = orch.settle_quota(PROJECT, "r1", &[40], &clock).unwrap();
    assert_eq!(settled[0].actual_amount, Some(40));
    let second = [line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 60)];
    let reserved = orch
        .reserve_quota(
            QuotaReserveDraft {
                project_id: PROJECT,
                reservation_id: "r2",
                lines: &second,
            },
            &clock,
        )
        .unwrap();
    assert_eq!(reserved[0].state, ReservationState::Reserved);
    let overage = orch.settle_quota(PROJECT, "r2", &[70], &clock).unwrap_err();
    assert_eq!(quota_label(&overage), "quota_exceeded");
    assert_eq!(
        orch.quota_reservation_lines(PROJECT, "r2").unwrap()[0].state,
        ReservationState::Reserved
    );
    let released = orch.release_quota(PROJECT, "r2", &clock).unwrap();
    assert_eq!(released[0].state, ReservationState::Released);
    assert_eq!(released[0].actual_amount, Some(0));
    // Releasing twice is idempotent; releasing a settled reservation fails.
    let released_again = orch.release_quota(PROJECT, "r2", &clock).unwrap();
    assert_eq!(released_again[0].state, ReservationState::Released);
    assert_eq!(
        quota_label(&orch.release_quota(PROJECT, "r1", &clock).unwrap_err()),
        "quota_reservation_state"
    );

    // Validation order and fixed labels.
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "bad id",
                        lines: &first,
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_reservation_id"
    );
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "empty",
                        lines: &[],
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_line"
    );
    let duplicate_lines = [
        line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 1),
        line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 1),
    ];
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "dup",
                        lines: &duplicate_lines,
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_line"
    );
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "zero",
                        lines: &[line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 0)],
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_amount"
    );
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "bad-ref",
                        lines: &[line(LimitScope::Project, "bad ref", QuotaWindow::Daily, 1)],
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_scope_ref"
    );
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "r1",
                        lines: &first,
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_duplicate_reservation"
    );
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "missing",
                        lines: &[line(LimitScope::Provider, "openai", QuotaWindow::Token, 1)],
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_limit_missing"
    );
    orch.record_quota_snapshot(
        QuotaSnapshotDraft {
            project_id: PROJECT,
            scope: LimitScope::Subagent,
            scope_ref: "sub-unknown",
            window: QuotaWindow::Token,
            label: QuotaLabel::Unknown,
            limit_value: None,
            used_value: None,
            reset_at: None,
            window_label: None,
        },
        &clock,
    )
    .unwrap();
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "unknown",
                        lines: &[line(
                            LimitScope::Subagent,
                            "sub-unknown",
                            QuotaWindow::Token,
                            1
                        )],
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_limit_unknown"
    );

    // Multi-line bundle atomicity: a later-line insert failure rolls back the
    // first line (seed the failure only after the earlier line was inserted).
    {
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch(
            "CREATE TRIGGER fail_second_line BEFORE INSERT ON quota_reservations
             WHEN NEW.reservation_id = 'rollback'
               AND NEW.line = 1
               AND (SELECT COUNT(*) FROM quota_reservations
                    WHERE project_id = NEW.project_id
                      AND reservation_id = NEW.reservation_id) = 1
             BEGIN SELECT RAISE(ABORT, 'injected_rollback'); END;",
        )
        .unwrap();
    }
    let bundle = [
        line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 10),
        line(LimitScope::Task, "task-a", QuotaWindow::Token, 10),
    ];
    let failed = orch.reserve_quota(
        QuotaReserveDraft {
            project_id: PROJECT,
            reservation_id: "rollback",
            lines: &bundle,
        },
        &clock,
    );
    assert!(failed.is_err());
    assert_eq!(
        quota_label(
            &orch
                .quota_reservation_lines(PROJECT, "rollback")
                .unwrap_err()
        ),
        "quota_reservation_missing"
    );
    // No debit survived: the remaining 60 of the project daily limit is usable.
    let after_rollback = [line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 60)];
    orch.reserve_quota(
        QuotaReserveDraft {
            project_id: PROJECT,
            reservation_id: "after-rollback",
            lines: &after_rollback,
        },
        &clock,
    )
    .unwrap();

    // Settlement rollback across two lines: a late failure leaves every line
    // reserved and the committed ledger unchanged.
    {
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch(
            "DROP TRIGGER fail_second_line;
             CREATE TRIGGER fail_settle_second BEFORE UPDATE OF state ON quota_reservations
             WHEN NEW.reservation_id = 'after-settle' AND NEW.line = 1
             BEGIN SELECT RAISE(ABORT, 'injected_settle'); END;",
        )
        .unwrap();
    }
    let two_lines = [
        line(LimitScope::Task, "task-a", QuotaWindow::Token, 5),
        line(LimitScope::Project, PROJECT, QuotaWindow::Daily, 10),
    ];
    let after_rollback_release = orch
        .release_quota(PROJECT, "after-rollback", &clock)
        .unwrap();
    assert_eq!(after_rollback_release[0].state, ReservationState::Released);
    orch.reserve_quota(
        QuotaReserveDraft {
            project_id: PROJECT,
            reservation_id: "after-settle",
            lines: &two_lines,
        },
        &clock,
    )
    .unwrap();
    let failed_settle = orch.settle_quota(PROJECT, "after-settle", &[1, 2], &clock);
    assert!(failed_settle.is_err());
    let lines = orch
        .quota_reservation_lines(PROJECT, "after-settle")
        .unwrap();
    assert!(lines
        .iter()
        .all(|entry| entry.state == ReservationState::Reserved && entry.actual_amount.is_none()));
    {
        let raw = Connection::open(&path).unwrap();
        raw.execute_batch("DROP TRIGGER fail_settle_second;")
            .unwrap();
    }
    let settled = orch
        .settle_quota(PROJECT, "after-settle", &[1, 2], &clock)
        .unwrap();
    assert!(
        settled
            .iter()
            .all(|entry| entry.state == ReservationState::Settled)
    );
}

#[test]
fn quota_apis_fail_closed_before_migration_and_upgrade_backfills_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 14) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);
         INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at)
         VALUES ('legacy-task-a1', 'project', 'legacy-task', 1, 'initial', '{}', 100, NULL);",
    )
    .unwrap();
    drop(raw);

    let legacy_clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut legacy = Database::open(&path).unwrap();
    assert_eq!(legacy.schema_version().unwrap(), 14);

    let schema_refusals = [
        legacy
            .record_quota_snapshot(
                QuotaSnapshotDraft {
                    project_id: PROJECT,
                    scope: LimitScope::Project,
                    scope_ref: PROJECT,
                    window: QuotaWindow::Daily,
                    label: QuotaLabel::Reported,
                    limit_value: Some(100),
                    used_value: Some(0),
                    reset_at: None,
                    window_label: None,
                },
                &legacy_clock,
            )
            .unwrap_err(),
        legacy
            .latest_quota_snapshot(PROJECT, LimitScope::Project, PROJECT, QuotaWindow::Daily)
            .unwrap_err(),
        legacy.list_quota_snapshots(PROJECT).unwrap_err(),
        legacy
            .reserve_quota(
                QuotaReserveDraft {
                    project_id: PROJECT,
                    reservation_id: "r1",
                    lines: &[QuotaLineDraft {
                        scope: LimitScope::Project,
                        scope_ref: PROJECT,
                        window: QuotaWindow::Daily,
                        amount: 1,
                    }],
                },
                &legacy_clock,
            )
            .unwrap_err(),
        legacy
            .settle_quota(PROJECT, "r1", &[1], &legacy_clock)
            .unwrap_err(),
        legacy
            .release_quota(PROJECT, "r1", &legacy_clock)
            .unwrap_err(),
        legacy
            .list_quota_reservation_lines(PROJECT, "r1")
            .unwrap_err(),
        legacy
            .wait_for_quota(
                QuotaWaitDraft {
                    project_id: PROJECT,
                    task_id: "legacy-task",
                    expected_version: 1,
                    reason: WaitReason::Quota,
                    resume_policy: ResumePolicy::Manual,
                    next_eligible_at: None,
                    wait_source: "manual",
                },
                &legacy_clock,
                &redactor,
            )
            .unwrap_err(),
        legacy
            .record_failover_decision(
                FailoverDecisionDraft {
                    project_id: PROJECT,
                    task_id: "legacy-task",
                    failure_class: FailureClass::Quota,
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    selected_provider: None,
                    selected_model: None,
                    selected_effort: None,
                    threshold_stage: ThresholdStage::Normal,
                    paid_fallback_authorized: false,
                    paid_fallback_billed: false,
                    exclusions: &[],
                    note: "legacy refusal",
                },
                &legacy_clock,
                &redactor,
            )
            .unwrap_err(),
        legacy
            .list_failover_decisions(PROJECT, "legacy-task")
            .unwrap_err(),
        legacy
            .breaker_state(PROJECT, "breaker", &legacy_clock)
            .unwrap_err(),
        legacy
            .record_breaker_failure(
                PROJECT,
                "breaker",
                FailureClass::Throttling,
                2,
                60,
                &legacy_clock,
            )
            .unwrap_err(),
        legacy
            .record_breaker_success(PROJECT, "breaker", &legacy_clock)
            .unwrap_err(),
        legacy.list_breaker_records(PROJECT).unwrap_err(),
    ];
    for error in schema_refusals {
        assert!(
            matches!(&error, StorageError::InvalidInput(reason) if reason == "quota_failover_schema"),
            "unexpected schema refusal: {error:?}"
        );
    }

    // Previous-schema claim/checkpoint/finish paths keep working.
    let claim = support::legacy_claim(
        &mut legacy,
        &path,
        (PROJECT, "legacy-task"),
        "worker",
        3600,
        &legacy_clock,
        &redactor,
    );
    assert_eq!(claim.task.task_id, "legacy-task");
    legacy
        .save_checkpoint(
            PROJECT,
            "legacy-task",
            1,
            &serde_json::json!({"schema_version": 1, "goal": "legacy", "next_step": "next"}),
            &legacy_clock,
            &redactor,
        )
        .unwrap();
    let version = legacy.get_task(PROJECT, "legacy-task").unwrap().version;
    let finished = legacy
        .finish_task(
            PROJECT,
            "legacy-task",
            version,
            LeaseProof {
                owner: "worker",
                lease_epoch: claim.lease.lease_epoch,
            },
            FinishOutcome::Completed,
            &legacy_clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(finished.status, TaskStatus::Completed);

    let applied = legacy.migrate(&legacy_clock).unwrap();
    assert_eq!(applied.len(), 37);
    assert_eq!(applied[0].name, "0015_quota_failover");
    assert_eq!(applied[1].name, "0016_route_scope_policy");
    assert_eq!(applied[2].name, "0017_route_health_clock");
    assert_eq!(applied[3].name, "0018_context_engine");
    assert_eq!(applied[4].name, "0019_context_profiles");
    assert_eq!(applied[5].name, "0020_context_inspector_cache");
    assert_eq!(applied[6].name, "0021_project_knowledge");
    assert_eq!(applied[7].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[8].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[9].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[10].name, "0025_knowledge_telemetry");
    assert_eq!(applied[11].name, "0026_extensions");
    assert_eq!(applied[13].name, "0028_extension_workers");
    assert_eq!(applied[14].version, 29);
    assert_eq!(applied[14].name, "0029_extension_hooks_workflows");
    assert_eq!(legacy.schema_version().unwrap(), 51);
    // Upgrade preserves rows and backfills no quota/failover row or event.
    let legacy_task = legacy.get_task(PROJECT, "legacy-task").unwrap();
    assert_eq!(legacy_task.status, TaskStatus::Completed);
    assert!(legacy.list_quota_snapshots(PROJECT).unwrap().is_empty());
    assert!(
        legacy
            .list_failover_decisions(PROJECT, "legacy-task")
            .unwrap()
            .is_empty()
    );
    assert!(legacy.list_breaker_records(PROJECT).unwrap().is_empty());
    drop(legacy);

    let reopened =
        Database::open_migrated(&path, &legacy_clock, &mut DeterministicRandom::new(9)).unwrap();
    match reopened.replay(PROJECT, "legacy-task", None).unwrap() {
        ReplayOutcome::Events(page) => {
            assert!(
                page.events
                    .iter()
                    .all(|event| event.event_type != EventType::FailoverDecisionRecorded)
            );
        }
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

#[test]
fn quota_wait_survives_restart_recovery_and_rejects_early_resume() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wait.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open(&path, &clock);
    create(&mut orch, &clock, "quota-task");
    orch.set_eta_bound(
        impkeeper_orchestrator::EtaBoundDraft {
            project_id: PROJECT,
            task_id: "quota-task",
            scope: "task",
            slot: "",
            deadline_at: Some(NOW + 7200),
            time_budget_seconds: None,
        },
        &clock,
        &redactor,
    )
    .unwrap();
    assert_eq!(
        orch.task_eta(PROJECT, "quota-task").unwrap().source,
        impkeeper_orchestrator::EtaSource::Deadline
    );
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "quota-task");
    orch.checkpoint(
        PROJECT,
        "quota-task",
        &CheckpointDraft::minimal(1, "quota goal", "continue"),
        &clock,
        &redactor,
    )
    .unwrap();
    let reset_at = NOW + 900;
    let version = orch
        .database()
        .get_task(PROJECT, "quota-task")
        .unwrap()
        .version;
    let waited = orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "quota-task",
                expected_version: version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(reset_at),
                wait_source: "reported_reset",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(waited.status, TaskStatus::WaitingForQuota);
    assert_eq!(waited.wait_reason.as_deref(), Some("quota"));
    assert_eq!(waited.next_eligible_at, Some(reset_at));
    // ETA is suppressed during the wait; lease is released.
    assert_eq!(
        orch.task_eta(PROJECT, "quota-task").unwrap().source,
        impkeeper_orchestrator::EtaSource::Unknown
    );
    assert!(
        orch.claim_next(PROJECT, "worker", 3600, &clock, &redactor)
            .unwrap()
            .is_none()
    );
    // Stale version, wrong reason and wrong source fail closed without writes.
    let stale = orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "quota-task",
                expected_version: version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(reset_at),
                wait_source: "reported_reset",
            },
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(stale.label(), "version_conflict");
    let after = orch.database().get_task(PROJECT, "quota-task").unwrap();
    assert_eq!(after.version, waited.version);
    assert_eq!(after.status, TaskStatus::WaitingForQuota);
    let wrong_reason = orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "quota-task",
                expected_version: waited.version,
                reason: WaitReason::Input,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: None,
                wait_source: "manual",
            },
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(wrong_reason.label(), "quota_wait_reason");

    // Restart: recovery reports the waiting task blocked with waiting_quota
    // and preserves status, wait reason, reset time, version and lease state.
    drop(orch);
    let mut orch = open(&path, &clock);
    let receiver_path = dir.path().join("receiver.sqlite");
    let mut receiver =
        SqliteEffectReceiver::open(&receiver_path, ReadBackMode::Authoritative).unwrap();
    let checks: HashMap<String, impkeeper_orchestrator::TaskRevalidation> = HashMap::new();
    let report = orch
        .recover(PROJECT, &mut receiver, &checks, None, &clock, &redactor)
        .unwrap();
    assert!(report.resumed.is_empty());
    assert!(
        report
            .blocked
            .iter()
            .any(|blocked| blocked.task_id == "quota-task" && blocked.reason == "waiting_quota")
    );
    let preserved = orch.database().get_task(PROJECT, "quota-task").unwrap();
    assert_eq!(preserved.status, TaskStatus::WaitingForQuota);
    assert_eq!(preserved.wait_reason.as_deref(), Some("quota"));
    assert_eq!(preserved.next_eligible_at, Some(reset_at));
    assert_eq!(preserved.version, waited.version);

    // Early resume is refused without mutation; due resume requeues and claims.
    let early = orch
        .resume(PROJECT, "quota-task", preserved.version, &clock, &redactor)
        .unwrap_err();
    assert_eq!(early.label(), "quota_wait_not_due");
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "quota-task")
            .unwrap()
            .version,
        preserved.version
    );
    clock.advance(900);
    let resumed = orch
        .resume(PROJECT, "quota-task", preserved.version, &clock, &redactor)
        .unwrap();
    assert_eq!(resumed.status, TaskStatus::Queued);
    let claimed = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claimed.task.task_id, "quota-task");
}

#[test]
fn failover_decision_redacts_note_and_rejects_billing_and_identity_leaks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failover.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open(&path, &clock);
    create(&mut orch, &clock, "failover-task");
    let version_before = orch
        .database()
        .get_task(PROJECT, "failover-task")
        .unwrap()
        .version;
    let note = format!("quota failover {CANARY}");
    let exclusions = [
        DecisionExclusionDraft {
            provider: "openai",
            model: "gpt-fixture",
            reason: "quota_exhausted",
        },
        DecisionExclusionDraft {
            provider: "deepseek",
            model: "deepseek-fixture",
            reason: "paid_fallback_not_authorized",
        },
    ];
    let stored = orch
        .record_failover_decision(
            FailoverDecisionDraft {
                project_id: PROJECT,
                task_id: "failover-task",
                failure_class: FailureClass::Quota,
                route_mode: RouteMode::Balanced,
                policy: ProjectPolicy::Standard,
                selected_provider: Some("anthropic"),
                selected_model: Some("claude-fixture"),
                selected_effort: Some("medium"),
                threshold_stage: ThresholdStage::Exhausted,
                paid_fallback_authorized: false,
                paid_fallback_billed: false,
                exclusions: &exclusions,
                note: &note,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(stored.seq, 1);
    assert!(!stored.note.contains(CANARY));
    assert_ne!(stored.note, note);
    assert_eq!(stored.exclusions.len(), 2);
    assert!(!stored.paid_fallback_billed);
    let listed = orch
        .list_failover_decisions(PROJECT, "failover-task")
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0], stored);
    let all_events = events(&orch, "failover-task");
    let recorded: Vec<_> = all_events
        .iter()
        .filter(|event| event.event_type == EventType::FailoverDecisionRecorded)
        .collect();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].payload["seq"], 1);
    assert_eq!(recorded[0].payload["failure_class"], "quota");
    assert_eq!(recorded[0].payload["route_mode"], "balanced");
    assert_eq!(recorded[0].payload["policy"], "standard");
    assert_eq!(recorded[0].payload["selected_provider"], "anthropic");
    assert_eq!(recorded[0].payload["threshold_stage"], "exhausted");
    assert_eq!(recorded[0].payload["paid_fallback_billed"], false);
    assert!(
        !recorded[0].payload.to_string().contains(CANARY),
        "canary leaked into event payload"
    );

    // Fail-closed rejections with fixed labels and no partial writes.
    let rejections: Vec<(&str, OrchestratorError)> = vec![
        (
            "failover_billing",
            orch.record_failover_decision(
                FailoverDecisionDraft {
                    project_id: PROJECT,
                    task_id: "failover-task",
                    failure_class: FailureClass::Quota,
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    selected_provider: Some("kimi"),
                    selected_model: Some("kimi-fixture"),
                    selected_effort: None,
                    threshold_stage: ThresholdStage::Exhausted,
                    paid_fallback_authorized: false,
                    paid_fallback_billed: true,
                    exclusions: &[],
                    note: "billed without authorization",
                },
                &clock,
                &redactor,
            )
            .unwrap_err(),
        ),
        (
            "failover_selection",
            orch.record_failover_decision(
                FailoverDecisionDraft {
                    project_id: PROJECT,
                    task_id: "failover-task",
                    failure_class: FailureClass::Quota,
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    selected_provider: Some("kimi"),
                    selected_model: None,
                    selected_effort: None,
                    threshold_stage: ThresholdStage::Normal,
                    paid_fallback_authorized: false,
                    paid_fallback_billed: false,
                    exclusions: &[],
                    note: "one sided selection",
                },
                &clock,
                &redactor,
            )
            .unwrap_err(),
        ),
        (
            "failover_exclusion",
            orch.record_failover_decision(
                FailoverDecisionDraft {
                    project_id: PROJECT,
                    task_id: "failover-task",
                    failure_class: FailureClass::Quota,
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    selected_provider: None,
                    selected_model: None,
                    selected_effort: None,
                    threshold_stage: ThresholdStage::Normal,
                    paid_fallback_authorized: false,
                    paid_fallback_billed: false,
                    exclusions: &[DecisionExclusionDraft {
                        provider: "openai",
                        model: "gpt-fixture",
                        reason: "bad reason",
                    }],
                    note: "bad exclusion",
                },
                &clock,
                &redactor,
            )
            .unwrap_err(),
        ),
        (
            "failover_note",
            orch.record_failover_decision(
                FailoverDecisionDraft {
                    project_id: PROJECT,
                    task_id: "failover-task",
                    failure_class: FailureClass::Quota,
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    selected_provider: None,
                    selected_model: None,
                    selected_effort: None,
                    threshold_stage: ThresholdStage::Normal,
                    paid_fallback_authorized: false,
                    paid_fallback_billed: false,
                    exclusions: &[],
                    note: "",
                },
                &clock,
                &redactor,
            )
            .unwrap_err(),
        ),
        (
            "failover_redaction",
            orch.record_failover_decision(
                FailoverDecisionDraft {
                    project_id: PROJECT,
                    task_id: "failover-task",
                    failure_class: FailureClass::Quota,
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    selected_provider: Some(CANARY),
                    selected_model: Some("model-fixture"),
                    selected_effort: None,
                    threshold_stage: ThresholdStage::Normal,
                    paid_fallback_authorized: false,
                    paid_fallback_billed: false,
                    exclusions: &[],
                    note: "canary selection token",
                },
                &clock,
                &redactor,
            )
            .unwrap_err(),
        ),
        (
            "task_not_found",
            orch.record_failover_decision(
                FailoverDecisionDraft {
                    project_id: PROJECT,
                    task_id: "missing-task",
                    failure_class: FailureClass::Quota,
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    selected_provider: None,
                    selected_model: None,
                    selected_effort: None,
                    threshold_stage: ThresholdStage::Normal,
                    paid_fallback_authorized: false,
                    paid_fallback_billed: false,
                    exclusions: &[],
                    note: "missing task",
                },
                &clock,
                &redactor,
            )
            .unwrap_err(),
        ),
    ];
    for (expected, error) in &rejections {
        assert_eq!(quota_label(error), *expected);
    }
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "failover-task")
            .unwrap()
            .version,
        version_before
    );
    assert_eq!(
        orch.list_failover_decisions(PROJECT, "failover-task")
            .unwrap()
            .len(),
        1
    );

    // Canary is absent from stored rows, events and database bytes/WAL.
    let listed_json = serde_json::to_string(
        &orch
            .list_failover_decisions(PROJECT, "failover-task")
            .unwrap(),
    )
    .unwrap();
    assert!(!listed_json.contains(CANARY));
    for event in events(&orch, "failover-task") {
        assert!(!event.payload.to_string().contains(CANARY));
    }
    let mut bytes = std::fs::read(&path).unwrap();
    if let Ok(wal) = std::fs::read(path.with_extension("sqlite-wal")) {
        bytes.extend_from_slice(&wal);
    }
    assert!(
        !bytes
            .windows(CANARY.len())
            .any(|window| window == CANARY.as_bytes())
    );
}

#[test]
fn circuit_breaker_state_is_durable_and_persistent_faults_do_not_trip_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("breaker.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open(&path, &clock);
    let key = "anthropic:claude-fixture";
    assert_eq!(
        orch.breaker_state(PROJECT, key, &clock).unwrap().state,
        BreakerState::Closed
    );
    for expected in [1u32, 2u32] {
        let record = orch
            .record_breaker_failure(PROJECT, key, FailureClass::Throttling, 2, 60, &clock)
            .unwrap();
        assert_eq!(record.consecutive_failures, expected);
    }
    let opened = orch.breaker_state(PROJECT, key, &clock).unwrap();
    assert_eq!(opened.state, BreakerState::Open);
    assert_eq!(opened.open_until, Some(NOW + 60));
    // Persistent classes (auth, permission, invalid input, quota) never count.
    let persistent = orch
        .record_breaker_failure(PROJECT, key, FailureClass::Auth, 2, 60, &clock)
        .unwrap();
    assert_eq!(persistent.state, BreakerState::Open);
    assert_eq!(persistent.open_until, Some(NOW + 60));

    // Reopening keeps the open breaker until expiry, then moves to half-open.
    drop(orch);
    let mut orch = open(&path, &clock);
    assert_eq!(
        orch.breaker_state(PROJECT, key, &clock).unwrap().state,
        BreakerState::Open
    );
    clock.advance(60);
    let half_open = orch.breaker_state(PROJECT, key, &clock).unwrap();
    assert_eq!(half_open.state, BreakerState::HalfOpen);
    drop(orch);
    let mut orch = open(&path, &clock);
    let half_open = orch.breaker_state(PROJECT, key, &clock).unwrap();
    assert_eq!(half_open.state, BreakerState::HalfOpen);
    let reopened = orch
        .record_breaker_failure(PROJECT, key, FailureClass::Network, 2, 60, &clock)
        .unwrap();
    assert_eq!(reopened.state, BreakerState::Open);
    let closed = orch.record_breaker_success(PROJECT, key, &clock).unwrap();
    assert_eq!(closed.state, BreakerState::Closed);
    assert_eq!(closed.consecutive_failures, 0);
    assert_eq!(orch.list_breaker_records(PROJECT).unwrap().len(), 1);

    assert_eq!(
        orch.record_breaker_failure(PROJECT, "bad key", FailureClass::Network, 2, 60, &clock)
            .unwrap_err()
            .label(),
        "breaker_key"
    );
    assert_eq!(
        orch.record_breaker_failure(PROJECT, key, FailureClass::Network, 0, 60, &clock)
            .unwrap_err()
            .label(),
        "breaker_config"
    );
    assert_eq!(
        orch.record_breaker_failure(PROJECT, key, FailureClass::Network, 2, 86_401, &clock)
            .unwrap_err()
            .label(),
        "breaker_config"
    );
}

#[test]
fn reserve_validation_order_and_reported_used_bracket() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("order.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open(&path, &clock);
    snapshot(
        &mut orch,
        &clock,
        LimitScope::Project,
        PROJECT,
        QuotaWindow::Daily,
        100,
        0,
    );
    snapshot(
        &mut orch,
        &clock,
        LimitScope::Task,
        "task-a",
        QuotaWindow::Token,
        50,
        0,
    );
    fn qline<'a>(scope: LimitScope, scope_ref: &'a str, amount: u64) -> QuotaLineDraft<'a> {
        QuotaLineDraft {
            scope,
            scope_ref,
            window: QuotaWindow::Daily,
            amount,
        }
    }

    // All scope_refs validate before any amount.
    let mixed_ref_amount = [
        qline(LimitScope::Project, PROJECT, 0),
        qline(LimitScope::Project, "bad ref", 1),
    ];
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "order-refs",
                        lines: &mixed_ref_amount,
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_scope_ref"
    );
    // Every line's snapshot existence validates before any bracket check.
    let bracket_then_missing = [
        QuotaLineDraft {
            scope: LimitScope::Project,
            scope_ref: PROJECT,
            window: QuotaWindow::Daily,
            amount: 100,
        },
        QuotaLineDraft {
            scope: LimitScope::Provider,
            scope_ref: "openai",
            window: QuotaWindow::Token,
            amount: 1,
        },
    ];
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "order-missing",
                        lines: &bracket_then_missing,
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_limit_missing"
    );

    // The bracket uses max(reported used, ledger committed): a reported
    // 70/100 leaves headroom for only 30 before any local reservation.
    snapshot(
        &mut orch,
        &clock,
        LimitScope::Task,
        "task-used",
        QuotaWindow::Token,
        100,
        70,
    );
    let task_line = |amount| QuotaLineDraft {
        scope: LimitScope::Task,
        scope_ref: "task-used",
        window: QuotaWindow::Token,
        amount,
    };
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "used-over",
                        lines: &[task_line(40)],
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_exceeded"
    );
    orch.reserve_quota(
        QuotaReserveDraft {
            project_id: PROJECT,
            reservation_id: "used-fit",
            lines: &[task_line(30)],
        },
        &clock,
    )
    .unwrap();
    // Settling above the reservation within the reported headroom succeeds.
    let settled = orch
        .settle_quota(PROJECT, "used-fit", &[50], &clock)
        .unwrap();
    assert_eq!(settled[0].state, ReservationState::Settled);
    assert_eq!(settled[0].actual_amount, Some(50));
}

#[test]
fn reservation_edge_bounds_and_state_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edges.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open(&path, &clock);
    snapshot(
        &mut orch,
        &clock,
        LimitScope::Task,
        "task-a",
        QuotaWindow::Token,
        50,
        0,
    );
    let line = |amount| QuotaLineDraft {
        scope: LimitScope::Task,
        scope_ref: "task-a",
        window: QuotaWindow::Token,
        amount,
    };
    assert_eq!(
        quota_label(
            &orch
                .settle_quota(PROJECT, "missing", &[1], &clock)
                .unwrap_err()
        ),
        "quota_reservation_missing"
    );
    assert_eq!(
        quota_label(&orch.release_quota(PROJECT, "missing", &clock).unwrap_err()),
        "quota_reservation_missing"
    );
    let nine: Vec<QuotaLineDraft<'_>> = (0..9)
        .map(|index| QuotaLineDraft {
            scope: LimitScope::Task,
            scope_ref: "task-a",
            window: QuotaWindow::Token,
            amount: index + 1,
        })
        .collect();
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "nine",
                        lines: &nine,
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_line"
    );
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "huge",
                        lines: &[line(1_000_000_000_001)],
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_amount"
    );
    let long_ref = "a".repeat(129);
    assert_eq!(
        quota_label(
            &orch
                .reserve_quota(
                    QuotaReserveDraft {
                        project_id: PROJECT,
                        reservation_id: "long-ref",
                        lines: &[QuotaLineDraft {
                            scope: LimitScope::Task,
                            scope_ref: &long_ref,
                            window: QuotaWindow::Token,
                            amount: 1,
                        }],
                    },
                    &clock,
                )
                .unwrap_err()
        ),
        "quota_scope_ref"
    );
    orch.reserve_quota(
        QuotaReserveDraft {
            project_id: PROJECT,
            reservation_id: "settled-later",
            lines: &[line(10)],
        },
        &clock,
    )
    .unwrap();
    orch.settle_quota(PROJECT, "settled-later", &[8], &clock)
        .unwrap();
    assert_eq!(
        quota_label(
            &orch
                .settle_quota(PROJECT, "settled-later", &[8], &clock)
                .unwrap_err()
        ),
        "quota_reservation_state"
    );
    assert_eq!(
        quota_label(
            &orch
                .release_quota(PROJECT, "settled-later", &clock)
                .unwrap_err()
        ),
        "quota_reservation_state"
    );
    orch.reserve_quota(
        QuotaReserveDraft {
            project_id: PROJECT,
            reservation_id: "released-later",
            lines: &[line(10)],
        },
        &clock,
    )
    .unwrap();
    orch.release_quota(PROJECT, "released-later", &clock)
        .unwrap();
    assert_eq!(
        quota_label(
            &orch
                .settle_quota(PROJECT, "released-later", &[8], &clock)
                .unwrap_err()
        ),
        "quota_reservation_state"
    );
}

#[test]
fn failover_note_redaction_bounds_and_additional_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edges.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open(&path, &clock);
    create(&mut orch, &clock, "failover-task");
    orch.database_mut()
        .create_task("other-project", "other-task", &clock, &Redactor::empty())
        .unwrap();

    fn base<'a>(
        note: &'a str,
        provider: Option<&'a str>,
        model: Option<&'a str>,
    ) -> FailoverDecisionDraft<'a> {
        FailoverDecisionDraft {
            project_id: PROJECT,
            task_id: "failover-task",
            failure_class: FailureClass::Quota,
            route_mode: RouteMode::Automatic,
            policy: ProjectPolicy::Standard,
            selected_provider: provider,
            selected_model: model,
            selected_effort: None,
            threshold_stage: ThresholdStage::Normal,
            paid_fallback_authorized: false,
            paid_fallback_billed: false,
            exclusions: &[],
            note,
        }
    }
    let too_many: Vec<DecisionExclusionDraft<'_>> = (0..17)
        .map(|_| DecisionExclusionDraft {
            provider: "openai",
            model: "gpt-fixture",
            reason: "quota_exhausted",
        })
        .collect();
    let mut with_many = base("too many exclusions", None, None);
    with_many.exclusions = &too_many;
    assert_eq!(
        quota_label(
            &orch
                .record_failover_decision(with_many, &clock, &redactor)
                .unwrap_err()
        ),
        "failover_exclusion"
    );
    let long_note = "n".repeat(257);
    assert_eq!(
        quota_label(
            &orch
                .record_failover_decision(base(&long_note, None, None), &clock, &redactor)
                .unwrap_err()
        ),
        "failover_note"
    );
    let control_note = "bad\u{0007}note";
    assert_eq!(
        quota_label(
            &orch
                .record_failover_decision(base(control_note, None, None), &clock, &redactor)
                .unwrap_err()
        ),
        "failover_note"
    );
    let long_token = "t".repeat(129);
    assert_eq!(
        quota_label(
            &orch
                .record_failover_decision(
                    base("long token", Some(&long_token), Some("model-fixture")),
                    &clock,
                    &redactor,
                )
                .unwrap_err()
        ),
        "failover_selection"
    );
    let mut foreign = base("foreign project", None, None);
    foreign.project_id = "other-project";
    foreign.task_id = "failover-task";
    assert_eq!(
        quota_label(
            &orch
                .record_failover_decision(foreign, &clock, &redactor)
                .unwrap_err()
        ),
        "project_mismatch"
    );
    assert_eq!(
        quota_label(
            &orch
                .list_failover_decisions(PROJECT, "missing-task")
                .unwrap_err()
        ),
        "task_not_found"
    );
    // Explicitly authorized separately billed fallback is persisted as such.
    let mut billed = base("authorized fallback", Some("kimi"), Some("kimi-fixture"));
    billed.paid_fallback_authorized = true;
    billed.paid_fallback_billed = true;
    let stored = orch
        .record_failover_decision(billed, &clock, &redactor)
        .unwrap();
    assert!(stored.paid_fallback_authorized);
    assert!(stored.paid_fallback_billed);

    // Redaction expansion beyond the 256-character bound fails closed before
    // any row or event is written.
    let expand_dir = tempfile::tempdir().unwrap();
    let expand_path = expand_dir.path().join("expand.sqlite");
    let mut expand = open(&expand_path, &clock);
    create(&mut expand, &clock, "expand-task");
    let expanding = Redactor::new(["a"]).unwrap();
    let expanding_note = "a".repeat(256);
    let mut draft = base(&expanding_note, None, None);
    draft.task_id = "expand-task";
    assert_eq!(
        quota_label(
            &expand
                .record_failover_decision(draft, &clock, &expanding)
                .unwrap_err()
        ),
        "failover_redaction"
    );
    assert!(
        expand
            .list_failover_decisions(PROJECT, "expand-task")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn persistent_breaker_failure_after_expiry_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("persistent.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open(&path, &clock);
    let key = "anthropic:claude-fixture";
    let missing = orch.breaker_state(PROJECT, key, &clock).unwrap();
    assert_eq!(missing.updated_at, 0);
    assert_eq!(missing.consecutive_failures, 0);
    assert_eq!(missing.open_until, None);
    let opened = orch
        .record_breaker_failure(PROJECT, key, FailureClass::Throttling, 1, 60, &clock)
        .unwrap();
    assert_eq!(opened.state, BreakerState::Open);
    let opened_updated = opened.updated_at;
    clock.advance(61);
    // Persistent failure returns the stored row unchanged and performs no
    // open -> half_open expiry write.
    let persistent = orch
        .record_breaker_failure(PROJECT, key, FailureClass::Auth, 1, 60, &clock)
        .unwrap();
    assert_eq!(persistent.state, BreakerState::Open);
    assert_eq!(persistent.open_until, Some(NOW + 60));
    assert_eq!(persistent.updated_at, opened_updated);
    let stored = orch.list_breaker_records(PROJECT).unwrap();
    assert_eq!(stored[0].state, BreakerState::Open);
    assert_eq!(stored[0].updated_at, opened_updated);
    // The explicit state read still transitions the expired breaker.
    let half_open = orch.breaker_state(PROJECT, key, &clock).unwrap();
    assert_eq!(half_open.state, BreakerState::HalfOpen);
    assert_eq!(
        orch.record_breaker_failure(PROJECT, key, FailureClass::Network, 1001, 60, &clock)
            .unwrap_err()
            .label(),
        "breaker_config"
    );
    assert_eq!(
        orch.record_breaker_failure(PROJECT, key, FailureClass::Network, 1, 0, &clock)
            .unwrap_err()
            .label(),
        "breaker_config"
    );
}

#[test]
fn wait_rejects_exhausted_source_and_guards_checkpoint_and_status() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wait-guards.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open(&path, &clock);
    create(&mut orch, &clock, "wait-task");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "wait-task");
    orch.checkpoint(
        PROJECT,
        "wait-task",
        &CheckpointDraft::minimal(1, "goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    let version = orch
        .database()
        .get_task(PROJECT, "wait-task")
        .unwrap()
        .version;
    let exhausted = orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "wait-task",
                expected_version: version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: Some(NOW + 30),
                wait_source: "backoff_limit",
            },
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(exhausted.label(), "quota_wait_source");
    let clamped = orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "wait-task",
                expected_version: version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: Some(NOW + 30),
                wait_source: "backoff_wait_limit",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(clamped.status, TaskStatus::WaitingForQuota);
    clock.advance(31);
    let resumed = orch
        .resume(PROJECT, "wait-task", clamped.version, &clock, &redactor)
        .unwrap();
    assert_eq!(resumed.status, TaskStatus::Queued);
    let reclaimed = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(reclaimed.task.task_id, "wait-task");

    // A paused task refuses the quota-wait transition.
    create(&mut orch, &clock, "paused-task");
    let claim = orch
        .claim_next(PROJECT, "worker", 3600, &clock, &redactor)
        .unwrap()
        .unwrap();
    assert_eq!(claim.task.task_id, "paused-task");
    let version = orch
        .database()
        .get_task(PROJECT, "paused-task")
        .unwrap()
        .version;
    orch.pause(
        PROJECT,
        "paused-task",
        version,
        &CheckpointDraft::minimal(1, "goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    let version = orch
        .database()
        .get_task(PROJECT, "paused-task")
        .unwrap()
        .version;
    let paused_wait = orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "paused-task",
                expected_version: version,
                reason: WaitReason::Budget,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: None,
                wait_source: "manual",
            },
            &clock,
            &redactor,
        )
        .unwrap_err();
    assert_eq!(paused_wait.label(), "invalid_transition");

    // A due wait without a retained checkpoint still refuses resume.
    create(&mut orch, &clock, "no-checkpoint");
    let version = orch
        .database()
        .get_task(PROJECT, "no-checkpoint")
        .unwrap()
        .version;
    let waited = orch
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "no-checkpoint",
                expected_version: version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: None,
                wait_source: "manual",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    let missing_checkpoint = orch
        .resume(PROJECT, "no-checkpoint", waited.version, &clock, &redactor)
        .unwrap_err();
    assert_eq!(missing_checkpoint.label(), "missing_checkpoint");
}

#[test]
fn parsed_plan_quota_usage_observation_records_reported_snapshot_and_reads_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan-usage.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open(&path, &clock);
    let payload = r#"{
        "five_hour":{"utilization":78.0,"resets_at":"2026-11-16T18:00:00Z"},
        "seven_day":{"utilization":13.0,"resets_at":"2026-11-23T10:00:00Z"},
        "seven_day_opus":null
    }"#;
    let observations =
        parse_subscription_quota_usage(SubscriptionRoute::AnthropicClaudeCode, payload)
            .expect("valid fixture usage");
    assert_eq!(observations.len(), 2);
    assert_eq!(observations[0].window, QuotaWindow::Session);
    assert_eq!(observations[0].window_label, "5h");
    assert_eq!(observations[0].used_value, 7_800);
    assert_eq!(observations[1].window, QuotaWindow::Weekly);
    assert_eq!(observations[1].window_label, "Weekly");
    assert_eq!(observations[1].used_value, 1_300);
    let scope_ref = "anthropic:acct-1";
    for observation in &observations {
        let recorded = orch
            .record_quota_snapshot(
                QuotaSnapshotDraft {
                    project_id: PROJECT,
                    scope: LimitScope::Account,
                    scope_ref,
                    window: observation.window,
                    label: observation.label,
                    limit_value: Some(observation.limit_value),
                    used_value: Some(observation.used_value),
                    reset_at: observation.reset_at,
                    window_label: Some(observation.window_label),
                },
                &clock,
            )
            .expect("record reported observation");
        assert_eq!(recorded.label, QuotaLabel::Reported);
        assert_eq!(
            recorded.window_label.as_deref(),
            Some(observation.window_label)
        );
        let latest = orch
            .latest_quota_snapshot(PROJECT, LimitScope::Account, scope_ref, observation.window)
            .expect("latest read")
            .expect("recorded snapshot present");
        assert_eq!(latest.window, observation.window);
        assert_eq!(
            latest.window_label.as_deref(),
            Some(observation.window_label)
        );
        assert_eq!(latest.label, QuotaLabel::Reported);
        assert_eq!(latest.limit_value, Some(10_000));
        assert_eq!(latest.used_value, Some(observation.used_value));
        assert_eq!(latest.reset_at, observation.reset_at);
    }
    let (latest_rows, truncated) = orch
        .database()
        .list_latest_quota_snapshots_bounded(PROJECT)
        .expect("bounded latest listing");
    assert_eq!(latest_rows.len(), 2);
    assert!(!truncated);
    assert_eq!(latest_rows[0].window, QuotaWindow::Session);
    assert_eq!(latest_rows[1].window, QuotaWindow::Weekly);
}

#[test]
fn plan_quota_reading_records_reported_unknown_never_zero_and_skips_unsupported_stale() {
    fn count_snapshots(path: &Path) -> i64 {
        let conn = Connection::open(path).expect("count connection");
        conn.query_row("SELECT COUNT(*) FROM quota_snapshots", [], |row| row.get(0))
            .expect("count snapshots")
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan-quota-reading.sqlite");
    let clock = FixedClock::new(NOW);
    let later = FixedClock::new(NOW + 60);
    let mut orch = open(&path, &clock);
    let route = LiveRouteKey::new("anthropic", "acct-1");
    let scope_ref = "anthropic:acct-1";

    let payload = r#"{
        "five_hour":{"utilization":78.0,"resets_at":"2026-11-16T18:00:00Z"},
        "seven_day":{"utilization":13.0,"resets_at":"2026-11-23T10:00:00Z"}
    }"#;
    let observations =
        parse_subscription_quota_usage(SubscriptionRoute::AnthropicClaudeCode, payload)
            .expect("valid fixture usage");
    assert_eq!(observations.len(), 2);
    let reported = PlanQuotaReading::Reported {
        route: SubscriptionRoute::AnthropicClaudeCode,
        recorded_at: NOW,
        observations: observations.clone(),
    };
    let record = orch
        .record_plan_quota_reading(PROJECT, &route, &reported, &clock)
        .expect("record reported reading");
    assert_eq!(record.class, PlanQuotaReadingClass::Reported);
    assert_eq!(record.snapshots.len(), 2);
    assert_eq!(record.snapshots[0].scope, LimitScope::Account);
    assert_eq!(record.snapshots[0].scope_ref, scope_ref);
    assert_eq!(record.snapshots[0].window, QuotaWindow::Session);
    assert_eq!(record.snapshots[0].label, QuotaLabel::Reported);
    assert_eq!(record.snapshots[0].window_label.as_deref(), Some("5h"));
    assert_eq!(record.snapshots[0].reset_at, observations[0].reset_at);
    assert_eq!(record.snapshots[1].window, QuotaWindow::Weekly);
    assert_eq!(record.snapshots[1].window_label.as_deref(), Some("Weekly"));
    // Freshness bound aligned with the 900-second UI stale bound.
    assert!(!plan_quota_reading_is_stale(
        record.snapshots[0].recorded_at,
        record.snapshots[0].reset_at,
        NOW + 900
    ));
    assert!(plan_quota_reading_is_stale(
        record.snapshots[0].recorded_at,
        record.snapshots[0].reset_at,
        NOW + 901
    ));
    let latest = orch
        .latest_quota_snapshot(
            PROJECT,
            LimitScope::Account,
            scope_ref,
            QuotaWindow::Session,
        )
        .expect("latest read")
        .expect("reported snapshot");
    assert_eq!(latest.label, QuotaLabel::Reported);
    assert_eq!(latest.used_value, Some(7_800));
    assert_eq!(latest.window_label.as_deref(), Some("5h"));
    let rows_after_reported = count_snapshots(&path);

    // Unknown records two label=unknown rows with SQL NULL values (never 0)
    // and no invented reset or window label. The canary stands in for raw
    // provider text and must never reach the database bytes.
    let unknown = PlanQuotaReading::Unknown {
        route: SubscriptionRoute::AnthropicClaudeCode,
        recorded_at: NOW + 60,
        failure_label: "CANARY_QUOTA_PROBE_WP03_C4",
    };
    assert!(format!("{unknown:?}").contains("CANARY_QUOTA_PROBE_WP03_C4"));
    let record = orch
        .record_plan_quota_reading(PROJECT, &route, &unknown, &later)
        .expect("record unknown reading");
    assert_eq!(record.class, PlanQuotaReadingClass::Unknown);
    assert_eq!(record.snapshots.len(), 2);
    assert_eq!(record.snapshots[0].window, QuotaWindow::Session);
    assert_eq!(record.snapshots[1].window, QuotaWindow::Weekly);
    for snapshot in &record.snapshots {
        assert_eq!(snapshot.label, QuotaLabel::Unknown);
        assert_eq!(snapshot.limit_value, None);
        assert_eq!(snapshot.used_value, None);
        assert_eq!(snapshot.reset_at, None);
        assert_eq!(snapshot.window_label, None);
        let latest = orch
            .latest_quota_snapshot(PROJECT, LimitScope::Account, scope_ref, snapshot.window)
            .expect("latest read")
            .expect("unknown snapshot");
        assert_eq!(latest.label, QuotaLabel::Unknown);
        assert_eq!(latest.limit_value, None);
        assert_eq!(latest.used_value, None);
        assert_eq!(latest.reset_at, None);
        assert_eq!(latest.window_label, None);
    }
    assert_eq!(count_snapshots(&path), rows_after_reported + 2);
    let conn = Connection::open(&path).expect("raw connection");
    for window in ["session", "weekly"] {
        let types: (String, String, String, String) = conn
            .query_row(
                "SELECT typeof(limit_value), typeof(used_value), typeof(reset_at), typeof(window_label) FROM quota_snapshots WHERE project_id = ?1 AND scope = 'account' AND scope_ref = ?2 AND window = ?3 ORDER BY seq DESC LIMIT 1",
                rusqlite::params![PROJECT, scope_ref, window],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .expect("raw unknown row");
        assert_eq!(
            types,
            (
                "null".to_string(),
                "null".to_string(),
                "null".to_string(),
                "null".to_string()
            ),
            "window {window} must store SQL NULL, not zero"
        );
    }
    drop(conn);
    let db_bytes = std::fs::read(&path).expect("database bytes");
    let canary = b"CANARY_QUOTA_PROBE_WP03_C4";
    assert!(
        !db_bytes
            .windows(canary.len())
            .any(|window| window == canary),
        "the canary must never be stored in the database bytes"
    );

    // Unsupported and stale readings record nothing and add no snapshot row.
    let rows_before = count_snapshots(&path);
    let unsupported = PlanQuotaReading::Unsupported {
        provider: "anthropic".to_string(),
        recorded_at: NOW + 120,
    };
    let record = orch
        .record_plan_quota_reading(PROJECT, &route, &unsupported, &later)
        .expect("record unsupported reading");
    assert_eq!(record.class, PlanQuotaReadingClass::Unsupported);
    assert!(record.snapshots.is_empty());
    assert_eq!(count_snapshots(&path), rows_before);

    let stale_payload = format!(
        r#"{{"rate_limit":{{"primary_window":{{"used_percent":10,"limit_window_seconds":18000,"reset_at":{}}},"secondary_window":null}}}}"#,
        NOW - 1
    );
    let stale_observations =
        parse_subscription_quota_usage(SubscriptionRoute::OpenAiCodex, &stale_payload)
            .expect("stale fixture usage");
    let stale = PlanQuotaReading::Stale {
        route: SubscriptionRoute::OpenAiCodex,
        recorded_at: NOW + 180,
        observations: stale_observations,
    };
    let openai_route = LiveRouteKey::new("openai", "acct-1");
    let record = orch
        .record_plan_quota_reading(PROJECT, &openai_route, &stale, &later)
        .expect("record stale reading");
    assert_eq!(record.class, PlanQuotaReadingClass::Stale);
    assert!(record.snapshots.is_empty());
    assert_eq!(count_snapshots(&path), rows_before);
    let latest = orch
        .latest_quota_snapshot(
            PROJECT,
            LimitScope::Account,
            scope_ref,
            QuotaWindow::Session,
        )
        .expect("latest read")
        .expect("latest snapshot");
    assert_eq!(
        latest.label,
        QuotaLabel::Unknown,
        "a stale reading is never returned as reported"
    );
}

#[test]
fn plan_quota_reading_recording_reclassifies_aged_reported_reading_as_stale() {
    fn count_snapshots(path: &Path) -> i64 {
        let conn = Connection::open(path).expect("count connection");
        conn.query_row("SELECT COUNT(*) FROM quota_snapshots", [], |row| row.get(0))
            .expect("count snapshots")
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan-quota-aged.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open(&path, &clock);
    let route = LiveRouteKey::new("anthropic", "acct-aged");
    let scope_ref = "anthropic:acct-aged";
    let payload = r#"{
        "five_hour":{"utilization":42.0,"resets_at":"2026-11-16T18:00:00Z"},
        "seven_day":{"utilization":11.0,"resets_at":"2026-11-23T10:00:00Z"}
    }"#;
    let observations =
        parse_subscription_quota_usage(SubscriptionRoute::AnthropicClaudeCode, payload)
            .expect("valid fixture usage");
    let reported = PlanQuotaReading::Reported {
        route: SubscriptionRoute::AnthropicClaudeCode,
        recorded_at: NOW,
        observations,
    };

    // T+0 positive control: a fresh reading records both observations.
    let record = orch
        .record_plan_quota_reading(PROJECT, &route, &reported, &clock)
        .expect("record at T");
    assert_eq!(record.class, PlanQuotaReadingClass::Reported);
    assert_eq!(record.snapshots.len(), 2);
    assert_eq!(count_snapshots(&path), 2);

    // Boundary positive control: 899 seconds old is still reported.
    let clock_899 = FixedClock::new(NOW + 899);
    let record = orch
        .record_plan_quota_reading(PROJECT, &route, &reported, &clock_899)
        .expect("record at T+899");
    assert_eq!(record.class, PlanQuotaReadingClass::Reported);
    assert_eq!(record.snapshots.len(), 2);
    assert_eq!(count_snapshots(&path), 4);

    // T+901: the same held reading is past the 900-second bound, so recording
    // returns class stale with zero rows and leaves the latest snapshot alone.
    let latest_before = orch
        .latest_quota_snapshot(
            PROJECT,
            LimitScope::Account,
            scope_ref,
            QuotaWindow::Session,
        )
        .expect("latest read")
        .expect("latest snapshot");
    let clock_901 = FixedClock::new(NOW + 901);
    let record = orch
        .record_plan_quota_reading(PROJECT, &route, &reported, &clock_901)
        .expect("record at T+901");
    assert_eq!(record.class, PlanQuotaReadingClass::Stale);
    assert!(record.snapshots.is_empty());
    assert_eq!(count_snapshots(&path), 4);
    let latest_after = orch
        .latest_quota_snapshot(
            PROJECT,
            LimitScope::Account,
            scope_ref,
            QuotaWindow::Session,
        )
        .expect("latest read")
        .expect("latest snapshot");
    assert_eq!(latest_after, latest_before);
    assert_eq!(latest_after.label, QuotaLabel::Reported);
    assert_eq!(latest_after.recorded_at, NOW + 899);
    assert_eq!(latest_after.used_value, Some(4_200));
}

#[test]
fn plan_quota_reading_recording_refuses_mismatched_route_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plan-quota-route.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open(&path, &clock);
    let payload = r#"{
        "five_hour":{"utilization":5.0,"resets_at":"2026-11-16T18:00:00Z"},
        "seven_day":{"utilization":6.0,"resets_at":"2026-11-23T10:00:00Z"}
    }"#;
    let observations =
        parse_subscription_quota_usage(SubscriptionRoute::AnthropicClaudeCode, payload)
            .expect("valid fixture usage");
    let reported = PlanQuotaReading::Reported {
        route: SubscriptionRoute::AnthropicClaudeCode,
        recorded_at: NOW,
        observations,
    };

    // A reading from another provider must not be written under this route's
    // account scope.
    let err = orch
        .record_plan_quota_reading(
            PROJECT,
            &LiveRouteKey::new("openai", "acct-1"),
            &reported,
            &clock,
        )
        .expect_err("provider mismatch refused");
    assert_eq!(err.label(), "invalid_input");

    // An unsupported reading for another provider is refused as well.
    let unsupported = PlanQuotaReading::Unsupported {
        provider: "local".to_string(),
        recorded_at: NOW,
    };
    let err = orch
        .record_plan_quota_reading(
            PROJECT,
            &LiveRouteKey::new("anthropic", "acct-1"),
            &unsupported,
            &clock,
        )
        .expect_err("unsupported provider mismatch refused");
    assert_eq!(err.label(), "invalid_input");

    let conn = Connection::open(&path).expect("count connection");
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM quota_snapshots", [], |row| row.get(0))
        .expect("count snapshots");
    assert_eq!(count, 0);
}
