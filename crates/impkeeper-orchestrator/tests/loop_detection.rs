use std::collections::HashMap;
mod support;
use std::path::PathBuf;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::{
    CheckpointDraft, Orchestrator, OrchestratorError, StepKind, StepOutcomeInput,
    StrategyChangeRequest, TaskRevalidation,
};
use impkeeper_storage::{
    ClaimedTask, Database, DelegationFence, EffectReceiver, LOOP_STOP_REASON, LoopTrigger,
    MIGRATIONS, ReadBack, ReceiverError, StorageError, loop_threshold,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

const PROJECT: &str = "project";
const TASK: &str = "task";
const OTHER_PROJECT: &str = "project-b";
const NOW: i64 = 1_767_225_600;

struct NoopReceiver;

impl EffectReceiver for NoopReceiver {
    fn dispatch(
        &mut self,
        _idem_key: &str,
        _effect_id: &str,
        _payload_json: &str,
    ) -> Result<Value, ReceiverError> {
        Ok(Value::Null)
    }

    fn read_back(&self, _idem_key: &str) -> ReadBack {
        ReadBack::NotApplied
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    clock: FixedClock,
    orch: Orchestrator,
    claim: ClaimedTask,
}

fn open_orch(path: &std::path::Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create_claim(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    task: &str,
    owner: &str,
    lease_seconds: u32,
) -> ClaimedTask {
    let redactor = Redactor::empty();
    orch.database_mut()
        .create_task(PROJECT, task, clock, &redactor)
        .expect("create task");
    orch.checkpoint(
        PROJECT,
        task,
        &CheckpointDraft::minimal(1, "loop fixture goal", "next step"),
        clock,
        &redactor,
    )
    .expect("checkpoint");
    orch.claim_next(PROJECT, owner, lease_seconds, clock, &redactor)
        .expect("claim")
        .expect("claimed task")
}

fn new_fixture(lease_seconds: u32) -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("orchestrator.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&path, &clock);
    let claim = create_claim(&mut orch, &clock, TASK, "worker", lease_seconds);
    Fixture {
        _dir: dir,
        path,
        clock,
        orch,
        claim,
    }
}

fn record(
    fixture: &mut Fixture,
    kind: StepKind,
    fingerprint: &str,
    step: i64,
) -> impkeeper_orchestrator::StepOutcomeResult {
    let fence = DelegationFence::from_claim(&fixture.claim).expect("fence");
    fixture
        .orch
        .record_step_outcome(
            StepOutcomeInput {
                fence,
                kind,
                fingerprint,
                step,
            },
            &fixture.clock,
            &Redactor::empty(),
        )
        .expect("record")
}

fn block_with_two_failures(fixture: &mut Fixture) {
    assert!(
        record(fixture, StepKind::Failure, "fail-1", 1)
            .stop
            .is_none()
    );
    let stop = record(fixture, StepKind::Failure, "fail-1", 2)
        .stop
        .expect("second identical failure stops");
    assert_eq!(stop.trigger, LoopTrigger::RepeatedFailure);
}

#[test]
fn two_identical_failures_block_once_with_bounded_evidence_and_no_auto_resume() {
    let mut fixture = new_fixture(30);
    let first = record(&mut fixture, StepKind::Failure, "fail-1", 1);
    assert!(first.stop.is_none());
    let running = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    assert_eq!(running.status, TaskStatus::Running);
    assert_eq!(running.version, fixture.claim.task.version);

    let second = record(&mut fixture, StepKind::Failure, "fail-1", 2);
    let stop = second.stop.expect("stop recorded");
    assert_eq!(stop.trigger, LoopTrigger::RepeatedFailure);
    assert_eq!(stop.ordinal, 1);
    assert_eq!(stop.evidence.len(), 1);
    let evidence = &stop.evidence[0];
    assert_eq!(evidence.kind, StepKind::Failure);
    assert_eq!(evidence.fingerprint, "fail-1");
    assert_eq!(evidence.occurrences, 2);
    assert_eq!((evidence.first_seq, evidence.last_seq), (1, 2));
    assert_eq!((evidence.first_step, evidence.last_step), (1, 2));

    let blocked = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    assert_eq!(blocked.status, TaskStatus::Blocked);
    assert_eq!(blocked.wait_reason.as_deref(), Some(LOOP_STOP_REASON));
    assert_eq!(blocked.version, fixture.claim.task.version + 1);
    assert!(
        fixture
            .orch
            .database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    let replay = fixture
        .orch
        .database()
        .replay(PROJECT, TASK, None)
        .expect("replay");
    let impkeeper_storage::ReplayOutcome::Events(page) = replay else {
        panic!("unexpected resync");
    };
    let stop_event = page
        .events
        .iter()
        .find(|event| {
            event.event_type == EventType::TaskStatusChanged
                && event.payload["reason"] == LOOP_STOP_REASON
        })
        .expect("loop stop event");
    assert_eq!(stop_event.payload["to"], "blocked");
    assert_eq!(stop_event.payload["loop_trigger"], "repeated_failure");
    assert_eq!(stop_event.payload["loop_ordinal"], 1);
    assert_eq!(stop_event.payload["loop_evidence_count"], 1);

    drop(fixture.orch);
    let mut reopened = open_orch(&fixture.path, &fixture.clock);
    let outcomes = reopened
        .list_step_outcomes(PROJECT, TASK)
        .expect("outcomes");
    assert_eq!(outcomes.len(), 2);
    let stops = reopened.list_loop_stops(PROJECT, TASK).expect("stops");
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].evidence, stop.evidence);
    assert_eq!(
        reopened
            .database()
            .get_task(PROJECT, TASK)
            .expect("task")
            .status,
        TaskStatus::Blocked
    );

    fixture.clock.advance(100);
    let mut receiver = NoopReceiver;
    let checks = HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]);
    let report = reopened
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            None,
            &fixture.clock,
            &Redactor::empty(),
        )
        .expect("recover");
    assert!(report.resumed.is_empty());
    let blocked_entry = report
        .blocked
        .iter()
        .find(|entry| entry.task_id == TASK)
        .expect("blocked report");
    assert_eq!(blocked_entry.reason, LOOP_STOP_REASON);
    assert_eq!(blocked_entry.status, TaskStatus::Blocked);
    let after_recovery = reopened.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after_recovery.status, TaskStatus::Blocked);
    assert_eq!(after_recovery.version, blocked.version);
    assert!(
        reopened
            .claim_next(PROJECT, "worker-2", 30, &fixture.clock, &Redactor::empty())
            .expect("claim")
            .is_none()
    );
    assert_eq!(
        reopened
            .list_step_outcomes(PROJECT, TASK)
            .expect("outcomes")
            .len(),
        2
    );
    assert_eq!(
        reopened
            .list_loop_stops(PROJECT, TASK)
            .expect("stops")
            .len(),
        1
    );

    // One failure, two distinct failures and distinct progress outcomes stay running.
    let claim_b = create_claim(&mut reopened, &fixture.clock, "task-b", "worker-b", 30);
    let fence_b = DelegationFence::from_claim(&claim_b).expect("fence");
    let redactor = Redactor::empty();
    let single = reopened
        .record_step_outcome(
            StepOutcomeInput {
                fence: fence_b,
                kind: StepKind::Failure,
                fingerprint: "distinct-a",
                step: 1,
            },
            &fixture.clock,
            &redactor,
        )
        .expect("record");
    assert!(single.stop.is_none());
    let fence_b = DelegationFence::from_claim(&claim_b).expect("fence");
    let distinct = reopened
        .record_step_outcome(
            StepOutcomeInput {
                fence: fence_b,
                kind: StepKind::Failure,
                fingerprint: "distinct-b",
                step: 2,
            },
            &fixture.clock,
            &redactor,
        )
        .expect("record");
    assert!(distinct.stop.is_none());
    let task_b = reopened
        .database()
        .get_task(PROJECT, "task-b")
        .expect("task-b");
    assert_eq!(task_b.status, TaskStatus::Running);
    assert!(
        reopened
            .list_loop_stops(PROJECT, "task-b")
            .expect("stops")
            .is_empty()
    );
}

#[test]
fn repeated_outcome_thresholds_and_oscillation_produce_exact_evidence() {
    assert_eq!(loop_threshold(StepKind::Failure), 2);
    assert_eq!(loop_threshold(StepKind::ToolCall), 3);
    assert_eq!(loop_threshold(StepKind::Rewrite), 3);
    assert_eq!(loop_threshold(StepKind::Read), 3);
    assert_eq!(loop_threshold(StepKind::Delegation), 3);
    assert_eq!(loop_threshold(StepKind::Narration), 3);
    assert_eq!(loop_threshold(StepKind::Spend), 3);
    assert_eq!(loop_threshold(StepKind::Compression), 4);
    assert!(serde_json::from_value::<StepKind>(json!("bogus")).is_err());
    assert_eq!(
        "task_strategy_changed".parse::<EventType>().expect("event"),
        EventType::TaskStrategyChanged
    );
    for kind in [
        StepKind::ToolCall,
        StepKind::Rewrite,
        StepKind::Delegation,
        StepKind::Narration,
        StepKind::Spend,
    ] {
        let threshold = loop_threshold(kind);
        let mut kind_fixture = new_fixture(30);
        for step in 1..threshold {
            assert!(
                record(&mut kind_fixture, kind, "same-outcome", step as i64)
                    .stop
                    .is_none(),
                "kind {kind:?} stops before its threshold"
            );
        }
        let stop = record(&mut kind_fixture, kind, "same-outcome", threshold as i64)
            .stop
            .expect("threshold outcome stops");
        assert_eq!(stop.trigger, LoopTrigger::RepeatedOutcome);
        assert_eq!(stop.evidence.len(), 1);
        assert_eq!(stop.evidence[0].kind, kind);
        assert_eq!(stop.evidence[0].fingerprint, "same-outcome");
        assert_eq!(stop.evidence[0].occurrences as usize, threshold);
        assert_eq!(stop.evidence[0].first_seq, 1);
        assert_eq!(stop.evidence[0].last_seq, threshold as u32);
    }

    let mut read_fixture = new_fixture(30);
    assert!(
        record(&mut read_fixture, StepKind::Read, "same-read", 1)
            .stop
            .is_none()
    );
    assert!(
        record(&mut read_fixture, StepKind::Read, "same-read", 2)
            .stop
            .is_none()
    );
    let stop = record(&mut read_fixture, StepKind::Read, "same-read", 3)
        .stop
        .expect("third identical read stops");
    assert_eq!(stop.trigger, LoopTrigger::RepeatedOutcome);
    assert_eq!(stop.evidence.len(), 1);
    assert_eq!(stop.evidence[0].occurrences, 3);
    assert_eq!(stop.evidence[0].first_seq, 1);
    assert_eq!(stop.evidence[0].last_seq, 3);
    assert_eq!(stop.evidence[0].first_step, 1);
    assert_eq!(stop.evidence[0].last_step, 3);

    let mut compression_fixture = new_fixture(30);
    for step in 1..=3 {
        assert!(
            record(
                &mut compression_fixture,
                StepKind::Compression,
                "compress-1",
                step
            )
            .stop
            .is_none()
        );
    }
    let stop = record(
        &mut compression_fixture,
        StepKind::Compression,
        "compress-1",
        4,
    )
    .stop
    .expect("fourth identical compression stops");
    assert_eq!(stop.trigger, LoopTrigger::RepeatedOutcome);
    assert_eq!(stop.evidence[0].occurrences, 4);

    let mut oscillation_fixture = new_fixture(30);
    assert!(
        record(&mut oscillation_fixture, StepKind::ToolCall, "ping", 1)
            .stop
            .is_none()
    );
    assert!(
        record(&mut oscillation_fixture, StepKind::ToolCall, "pong", 2)
            .stop
            .is_none()
    );
    assert!(
        record(&mut oscillation_fixture, StepKind::ToolCall, "ping", 3)
            .stop
            .is_none()
    );
    let stop = record(&mut oscillation_fixture, StepKind::ToolCall, "pong", 4)
        .stop
        .expect("alternating tool calls stop");
    assert_eq!(stop.trigger, LoopTrigger::Oscillation);
    assert_eq!(stop.evidence.len(), 2);
    assert_eq!(stop.evidence[0].fingerprint, "ping");
    assert_eq!(stop.evidence[0].occurrences, 2);
    assert_eq!(
        (stop.evidence[0].first_seq, stop.evidence[0].last_seq),
        (1, 3)
    );
    assert_eq!(stop.evidence[1].fingerprint, "pong");
    assert_eq!(stop.evidence[1].occurrences, 2);
    assert_eq!(
        (stop.evidence[1].first_seq, stop.evidence[1].last_seq),
        (2, 4)
    );
    assert_eq!(stop.evidence[0].position, 0);
    assert_eq!(stop.evidence[1].position, 1);
}

#[test]
fn slow_healthy_job_is_never_blocked_by_elapsed_time_heartbeats_or_distinct_progress() {
    let mut fixture = new_fixture(60);
    let mut outcomes = 0;
    for index in 0..10 {
        fixture.clock.advance(20);
        let proof = impkeeper_storage::LeaseProof {
            owner: &fixture.claim.lease.owner,
            lease_epoch: fixture.claim.lease.lease_epoch,
        };
        fixture
            .orch
            .heartbeat(PROJECT, TASK, proof, 60, &fixture.clock)
            .expect("heartbeat");
        assert!(
            record(
                &mut fixture,
                StepKind::ToolCall,
                &format!("progress-{index}"),
                index,
            )
            .stop
            .is_none()
        );
        outcomes += 1;
    }
    let task = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert!(
        fixture
            .orch
            .list_loop_stops(PROJECT, TASK)
            .expect("stops")
            .is_empty()
    );
    assert_eq!(
        fixture
            .orch
            .list_step_outcomes(PROJECT, TASK)
            .expect("outcomes")
            .len(),
        outcomes
    );

    fixture.clock.advance(61);
    let mut receiver = NoopReceiver;
    let checks = HashMap::from([(TASK.to_string(), TaskRevalidation::all_clear())]);
    let report = fixture
        .orch
        .recover(
            PROJECT,
            &mut receiver,
            &checks,
            None,
            &fixture.clock,
            &Redactor::empty(),
        )
        .expect("recover");
    assert!(
        report
            .resumed
            .iter()
            .any(|entry| { entry.task_id == TASK && entry.reason == "stale_lease_reclaimed" })
    );
    let claimable = fixture
        .orch
        .claim_next(PROJECT, "worker-2", 30, &fixture.clock, &Redactor::empty())
        .expect("claim")
        .expect("slow healthy job remains claimable");
    assert_eq!(claimable.task.status, TaskStatus::Running);
    assert!(
        fixture
            .orch
            .list_loop_stops(PROJECT, TASK)
            .expect("stops")
            .is_empty()
    );
}

#[test]
fn invalid_input_fences_redaction_and_record_limit_reject_without_partial_writes() {
    let mut fixture = new_fixture(30);
    let redactor = Redactor::empty();
    let fence = DelegationFence::from_claim(&fixture.claim).expect("fence");
    let label = |error: OrchestratorError| error.label();
    let long_fingerprint = "x".repeat(129);
    for (fingerprint, step, expected) in [
        ("", 1, "loop_fingerprint"),
        ("bad/fingerprint", 1, "loop_fingerprint"),
        (long_fingerprint.as_str(), 1, "loop_fingerprint"),
        ("ok-fp", -1, "loop_step"),
    ] {
        let error = label(
            fixture
                .orch
                .record_step_outcome(
                    StepOutcomeInput {
                        fence,
                        kind: StepKind::Failure,
                        fingerprint,
                        step,
                    },
                    &fixture.clock,
                    &redactor,
                )
                .expect_err("invalid outcome rejected"),
        );
        assert_eq!(error, expected);
    }
    let canary_redactor = Redactor::new(["CANARY_FP_TOKEN"]).expect("redactor");
    let error = label(
        fixture
            .orch
            .record_step_outcome(
                StepOutcomeInput {
                    fence,
                    kind: StepKind::Failure,
                    fingerprint: "CANARY_FP_TOKEN",
                    step: 1,
                },
                &fixture.clock,
                &canary_redactor,
            )
            .expect_err("redaction change fails closed"),
    );
    assert_eq!(error, "loop_redaction");
    assert!(
        fixture
            .orch
            .list_step_outcomes(PROJECT, TASK)
            .expect("outcomes")
            .is_empty()
    );
    assert_eq!(
        fixture
            .orch
            .database()
            .get_task(PROJECT, TASK)
            .expect("task")
            .version,
        fixture.claim.task.version
    );

    // Stale fence after a checkpoint version bump refuses before any write.
    fixture
        .orch
        .checkpoint(
            PROJECT,
            TASK,
            &CheckpointDraft::minimal(2, "moved goal", "next"),
            &fixture.clock,
            &redactor,
        )
        .expect("checkpoint bump");
    let error = label(
        fixture
            .orch
            .record_step_outcome(
                StepOutcomeInput {
                    fence,
                    kind: StepKind::Failure,
                    fingerprint: "stale-fp",
                    step: 1,
                },
                &fixture.clock,
                &redactor,
            )
            .expect_err("stale fence rejected"),
    );
    assert_eq!(error, "version_conflict");
    assert!(
        fixture
            .orch
            .list_step_outcomes(PROJECT, TASK)
            .expect("outcomes")
            .is_empty()
    );

    // Wrong project scope listing fails closed with the fixed label.
    let scope_error = fixture
        .orch
        .list_step_outcomes(OTHER_PROJECT, TASK)
        .expect_err("wrong project rejected");
    assert_eq!(scope_error.label(), "project_mismatch");
    let scope_error = fixture
        .orch
        .list_loop_stops(OTHER_PROJECT, TASK)
        .expect_err("wrong project rejected");
    assert_eq!(scope_error.label(), "project_mismatch");
}

#[test]
fn expired_lease_and_record_limit_reject_without_partial_writes() {
    let mut expired = new_fixture(30);
    expired.clock.advance(31);
    let fence = DelegationFence::from_claim(&expired.claim).expect("fence");
    let error = expired
        .orch
        .record_step_outcome(
            StepOutcomeInput {
                fence,
                kind: StepKind::Failure,
                fingerprint: "late-fp",
                step: 1,
            },
            &expired.clock,
            &Redactor::empty(),
        )
        .expect_err("expired lease rejected");
    assert_eq!(error.label(), "lease_expired");
    assert!(
        expired
            .orch
            .list_step_outcomes(PROJECT, TASK)
            .expect("outcomes")
            .is_empty()
    );

    let mut full = new_fixture(3600);
    let redactor = Redactor::empty();
    for index in 0..impkeeper_storage::MAX_STEP_OUTCOMES_PER_ATTEMPT {
        let fence = DelegationFence::from_claim(&full.claim).expect("fence");
        let result = full
            .orch
            .record_step_outcome(
                StepOutcomeInput {
                    fence,
                    kind: StepKind::ToolCall,
                    fingerprint: &format!("call-{index}"),
                    step: index as i64,
                },
                &full.clock,
                &redactor,
            )
            .expect("record within limit");
        assert!(result.stop.is_none());
    }
    assert_eq!(
        full.orch
            .list_step_outcomes(PROJECT, TASK)
            .expect("outcomes")
            .len(),
        impkeeper_storage::MAX_STEP_OUTCOMES_PER_ATTEMPT
    );
    let fence = DelegationFence::from_claim(&full.claim).expect("fence");
    let error = full
        .orch
        .record_step_outcome(
            StepOutcomeInput {
                fence,
                kind: StepKind::ToolCall,
                fingerprint: "call-overflow",
                step: 64,
            },
            &full.clock,
            &redactor,
        )
        .expect_err("overflow rejected");
    assert_eq!(error.label(), "loop_record_limit");
    assert_eq!(
        full.orch
            .list_step_outcomes(PROJECT, TASK)
            .expect("outcomes")
            .len(),
        impkeeper_storage::MAX_STEP_OUTCOMES_PER_ATTEMPT
    );
    let task = full.orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert!(
        full.orch
            .list_loop_stops(PROJECT, TASK)
            .expect("stops")
            .is_empty()
    );
}

#[test]
fn strategy_change_and_escalation_guards_control_retry_resume_and_restart() {
    let mut fixture = new_fixture(30);
    let redactor = Redactor::empty();
    let not_blocked = fixture
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: fixture.claim.task.version,
                attempt: 1,
                strategy: "premature-plan",
                note: "task is not blocked",
            },
            &fixture.clock,
            &redactor,
        )
        .expect_err("running task cannot record a strategy change");
    assert_eq!(not_blocked.label(), "loop_not_blocked");
    assert_eq!(
        fixture
            .orch
            .database()
            .get_task(PROJECT, TASK)
            .expect("task")
            .version,
        fixture.claim.task.version
    );
    let strategy_canary = "CANARY_STRATEGY_TOKEN";
    let strategy_redactor = Redactor::new([strategy_canary]).expect("redactor");
    block_with_two_failures(&mut fixture);
    let blocked = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    let stop_version = blocked.version;
    let redacted_strategy = fixture
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: stop_version,
                attempt: 1,
                strategy: strategy_canary,
                note: "valid note",
            },
            &fixture.clock,
            &strategy_redactor,
        )
        .expect_err("redactor change to strategy token fails closed");
    assert_eq!(redacted_strategy.label(), "loop_strategy");
    assert_eq!(
        fixture
            .orch
            .database()
            .get_task(PROJECT, TASK)
            .expect("task")
            .version,
        stop_version
    );

    let error = fixture
        .orch
        .resume(PROJECT, TASK, stop_version, &fixture.clock, &redactor)
        .expect_err("plain resume refused");
    assert_eq!(error.label(), "loop_strategy_required");
    let unchanged = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    assert_eq!(unchanged.status, TaskStatus::Blocked);
    assert_eq!(unchanged.version, stop_version);

    let stale = fixture
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: stop_version + 1,
                attempt: 1,
                strategy: "new-plan",
                note: "retry with a smaller patch",
            },
            &fixture.clock,
            &redactor,
        )
        .expect_err("stale version rejected");
    assert_eq!(stale.label(), "version_conflict");
    let wrong_attempt = fixture
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: stop_version,
                attempt: 2,
                strategy: "new-plan",
                note: "retry with a smaller patch",
            },
            &fixture.clock,
            &redactor,
        )
        .expect_err("wrong attempt rejected");
    assert_eq!(wrong_attempt.label(), "loop_attempt_mismatch");
    let bad_strategy = fixture
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: stop_version,
                attempt: 1,
                strategy: "bad strategy!",
                note: "retry",
            },
            &fixture.clock,
            &redactor,
        )
        .expect_err("invalid strategy rejected");
    assert_eq!(bad_strategy.label(), "loop_strategy");
    let empty_note = fixture
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: stop_version,
                attempt: 1,
                strategy: "new-plan",
                note: "",
            },
            &fixture.clock,
            &redactor,
        )
        .expect_err("empty note rejected");
    assert_eq!(empty_note.label(), "loop_note");
    assert_eq!(
        fixture
            .orch
            .database()
            .get_task(PROJECT, TASK)
            .expect("task")
            .version,
        stop_version
    );

    let note_canary = "CANARY_NOTE_SECRET_VALUE";
    let note_redactor = Redactor::new([note_canary]).expect("redactor");
    let change = fixture
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: stop_version,
                attempt: 1,
                strategy: "new-plan",
                note: &format!("switch approach, secret {note_canary} hidden"),
            },
            &fixture.clock,
            &note_redactor,
        )
        .expect("strategy change");
    assert_eq!(change.version, 1);
    assert_eq!(change.strategy, "new-plan");
    assert!(change.note.contains("[REDACTED]"));
    assert!(!change.note.contains(note_canary));
    let after_change = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    assert_eq!(after_change.status, TaskStatus::Blocked);
    assert_eq!(after_change.version, stop_version + 1);
    let replay = fixture
        .orch
        .database()
        .replay(PROJECT, TASK, None)
        .expect("replay");
    let impkeeper_storage::ReplayOutcome::Events(page) = replay else {
        panic!("unexpected resync");
    };
    let change_event = page
        .events
        .iter()
        .find(|event| event.event_type == EventType::TaskStrategyChanged)
        .expect("strategy change event");
    assert_eq!(change_event.payload["strategy"], "new-plan");
    assert!(
        !change_event.payload["note"]
            .as_str()
            .unwrap_or_default()
            .contains(note_canary)
    );

    let stale_resume = fixture
        .orch
        .resume(PROJECT, TASK, stop_version, &fixture.clock, &redactor)
        .expect_err("stale resume rejected");
    assert_eq!(stale_resume.label(), "version_conflict");
    let resumed = fixture
        .orch
        .resume(PROJECT, TASK, stop_version + 1, &fixture.clock, &redactor)
        .expect("resume after strategy change");
    assert_eq!(resumed.status, TaskStatus::Queued);
    let claim2 = fixture
        .orch
        .claim_next(PROJECT, "worker-2", 30, &fixture.clock, &redactor)
        .expect("claim")
        .expect("reclaimed");
    assert_eq!(claim2.task.attempt, 1);
    let fence2 = DelegationFence::from_claim(&claim2).expect("fence");
    let first = fixture
        .orch
        .record_step_outcome(
            StepOutcomeInput {
                fence: fence2,
                kind: StepKind::Failure,
                fingerprint: "fail-2",
                step: 3,
            },
            &fixture.clock,
            &redactor,
        )
        .expect("record");
    assert!(first.stop.is_none());
    let second = fixture
        .orch
        .record_step_outcome(
            StepOutcomeInput {
                fence: fence2,
                kind: StepKind::Failure,
                fingerprint: "fail-2",
                step: 4,
            },
            &fixture.clock,
            &redactor,
        )
        .expect("record");
    assert_eq!(second.stop.expect("second stop").ordinal, 2);
    let second_blocked = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    assert_eq!(second_blocked.status, TaskStatus::Blocked);
    assert_eq!(
        second_blocked.wait_reason.as_deref(),
        Some(LOOP_STOP_REASON)
    );
    let second_version = second_blocked.version;

    let strategy_after_second = fixture
        .orch
        .record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: second_version,
                attempt: 1,
                strategy: "third-plan",
                note: "escalated review",
            },
            &fixture.clock,
            &redactor,
        )
        .expect("strategy change recorded");
    assert_eq!(strategy_after_second.version, 2);
    let escalated_resume = fixture
        .orch
        .resume(PROJECT, TASK, second_version + 1, &fixture.clock, &redactor)
        .expect_err("second stop refuses resume");
    assert_eq!(escalated_resume.label(), "loop_escalation_required");
    let escalated_retry = fixture
        .orch
        .retry(
            PROJECT,
            TASK,
            second_version + 1,
            None,
            &fixture.clock,
            &redactor,
        )
        .expect_err("second stop refuses retry");
    assert_eq!(escalated_retry.label(), "loop_escalation_required");
    let still_blocked = fixture
        .orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task");
    assert_eq!(still_blocked.status, TaskStatus::Blocked);
    assert_eq!(still_blocked.version, second_version + 1);

    let restarted = fixture
        .orch
        .restart(
            PROJECT,
            TASK,
            second_version + 1,
            &json!({"strategy": "fresh-start", "limit": 1}),
            &fixture.clock,
            &redactor,
        )
        .expect("explicit restart accepted");
    assert_eq!(restarted.status, TaskStatus::Queued);
    assert_eq!(restarted.attempt, 2);
    let claim3 = fixture
        .orch
        .claim_next(PROJECT, "worker-3", 30, &fixture.clock, &redactor)
        .expect("claim")
        .expect("restarted task claims");
    assert_eq!(claim3.task.attempt, 2);
    let fence3 = DelegationFence::from_claim(&claim3).expect("fence");
    let fresh = fixture
        .orch
        .record_step_outcome(
            StepOutcomeInput {
                fence: fence3,
                kind: StepKind::Failure,
                fingerprint: "fail-2",
                step: 5,
            },
            &fixture.clock,
            &redactor,
        )
        .expect("record");
    assert!(fresh.stop.is_none());
    assert_eq!(
        fixture
            .orch
            .list_loop_stops(PROJECT, TASK)
            .expect("stops")
            .len(),
        2
    );

    // A single stop permits an explicit retry into a fresh attempt without a
    // recorded strategy change.
    let mut retry_fixture = new_fixture(30);
    block_with_two_failures(&mut retry_fixture);
    let retried = retry_fixture
        .orch
        .retry(
            PROJECT,
            TASK,
            retry_fixture
                .orch
                .database()
                .get_task(PROJECT, TASK)
                .expect("task")
                .version,
            None,
            &retry_fixture.clock,
            &redactor,
        )
        .expect("first stop permits retry");
    assert_eq!(retried.status, TaskStatus::Queued);
    assert_eq!(retried.attempt, 2);
}

#[test]
fn schema_nine_fails_closed_then_upgrades_without_inventing_loop_records() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&path).expect("raw sqlite");
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .expect("schema table");
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 9) {
        raw.execute_batch(migration.sql).expect("migration");
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            params![migration.version, migration.name],
        )
        .expect("migration row");
    }
    raw.execute(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch) VALUES ('task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0)",
        [],
    )
    .expect("task");
    raw.execute(
        "INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at) VALUES ('task-a1', 'project', 'task', 1, 'initial', '{}', 100, NULL)",
        [],
    )
    .expect("attempt");
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::empty();
    let mut db = Database::open(&path).expect("open legacy");
    assert_eq!(db.schema_version().expect("schema"), 9);
    let claim = support::legacy_claim(
        &mut db,
        &path,
        (PROJECT, TASK),
        "worker",
        30,
        &clock,
        &redactor,
    );
    let fence = DelegationFence::from_claim(&claim).expect("fence");
    let version = claim.task.version;
    let schema_refusals = [
        db.list_step_outcomes(PROJECT, TASK)
            .expect_err("list outcomes"),
        db.list_loop_stops(PROJECT, TASK).expect_err("list stops"),
        db.record_step_outcome(
            StepOutcomeInput {
                fence,
                kind: StepKind::Failure,
                fingerprint: "legacy-fp",
                step: 1,
            },
            &clock,
            &redactor,
        )
        .expect_err("record outcome"),
        db.record_strategy_change(
            StrategyChangeRequest {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: version,
                attempt: 1,
                strategy: "legacy-plan",
                note: "legacy note",
            },
            &clock,
            &redactor,
        )
        .expect_err("record strategy"),
    ];
    for error in schema_refusals {
        assert!(
            matches!(&error, StorageError::InvalidInput(reason) if reason == "loop_detection_schema"),
            "unexpected schema refusal: {error:?}"
        );
    }

    // Pre-migration checkpoint/block/resume/retry paths stay usable without the
    // new tables, even when a loop wait reason is stored.
    db.save_checkpoint(
        PROJECT,
        TASK,
        1,
        &json!({"legacy": true}),
        &clock,
        &redactor,
    )
    .expect("legacy checkpoint");
    let after_checkpoint = db.get_task(PROJECT, TASK).expect("task");
    let blocked = db
        .block_task(
            PROJECT,
            TASK,
            after_checkpoint.version,
            "loop_detected",
            &clock,
            &redactor,
        )
        .expect("legacy block");
    assert_eq!(blocked.status, TaskStatus::Blocked);
    assert_eq!(blocked.wait_reason.as_deref(), Some("loop_detected"));
    let resumed = db
        .resume_task(PROJECT, TASK, blocked.version, &clock, &redactor)
        .expect("legacy resume skips loop guards");
    assert_eq!(resumed.status, TaskStatus::Queued);
    let blocked_again = db
        .block_task(
            PROJECT,
            TASK,
            resumed.version,
            "loop_detected",
            &clock,
            &redactor,
        )
        .expect("legacy block again");
    let retried = db
        .retry_task(
            PROJECT,
            TASK,
            blocked_again.version,
            None,
            &clock,
            &redactor,
        )
        .expect("legacy retry skips loop guards");
    assert_eq!(retried.status, TaskStatus::Queued);
    assert_eq!(retried.attempt, 2);

    let applied = db.migrate(&clock).expect("migrate");
    assert_eq!(applied.len(), 42);
    assert_eq!(applied[0].name, "0010_loop_detection");
    assert_eq!(applied[1].name, "0011_triggers_scheduler");
    assert_eq!(applied[2].name, "0012_emergency_stop");
    assert_eq!(applied[3].name, "0013_session_handover");
    assert_eq!(applied[4].name, "0014_eta");
    assert_eq!(applied[5].name, "0015_quota_failover");
    assert_eq!(applied[6].name, "0016_route_scope_policy");
    assert_eq!(applied[7].name, "0017_route_health_clock");
    assert_eq!(applied[8].name, "0018_context_engine");
    assert_eq!(applied[9].name, "0019_context_profiles");
    assert_eq!(applied[10].name, "0020_context_inspector_cache");
    assert_eq!(applied[11].name, "0021_project_knowledge");
    assert_eq!(applied[12].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[13].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[14].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[15].name, "0025_knowledge_telemetry");
    assert_eq!(applied[16].name, "0026_extensions");
    assert_eq!(applied[18].name, "0028_extension_workers");
    assert_eq!(applied[19].version, 29);
    assert_eq!(applied[19].name, "0029_extension_hooks_workflows");
    assert_eq!(db.schema_version().expect("schema"), 51);
    assert!(
        db.list_step_outcomes(PROJECT, TASK)
            .expect("outcomes")
            .is_empty()
    );
    assert!(db.list_loop_stops(PROJECT, TASK).expect("stops").is_empty());
    let preserved = db.get_task(PROJECT, TASK).expect("task");
    assert_eq!(preserved.status, TaskStatus::Queued);
    assert_eq!(preserved.attempt, 2);
}
