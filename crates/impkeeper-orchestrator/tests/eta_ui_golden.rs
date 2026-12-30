//! Golden `eta_updated` envelopes produced by the real WP05 read model, shared
//! with the WP12 UI contract tests. The UI parser must accept every payload
//! the Rust builder emits; run with `UPDATE_ETA_GOLDEN=1` to regenerate after
//! an intentional contract change:
//!
//! `UPDATE_ETA_GOLDEN=1 cargo test -p impkeeper-orchestrator --test eta_ui_golden`

mod support;
use std::path::PathBuf;

use impkeeper_core::clock::FixedClock;
use impkeeper_core::event::{EventEnvelope, EventType};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::{AgentEstimate, CheckpointDraft, EtaBoundDraft, Orchestrator};
use impkeeper_storage::{DelegationFence, FinishOutcome, LeaseProof, ReplayOutcome, WaitRequest};
use serde_json::{Value, json};

const PROJECT: &str = "golden-project";
/// Divisible by 300 so the 5-minute rounding grid is exact.
const NOW: i64 = 1_767_225_600;
const GOLDEN_NAME: &str = "eta-rust-golden.json";

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../ui/packages/design-system/tests/fixtures")
        .join(GOLDEN_NAME)
}

fn open(path: &std::path::Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create(orch: &mut Orchestrator, clock: &FixedClock, task: &str) {
    orch.database_mut()
        .create_task(PROJECT, task, clock, &Redactor::empty())
        .expect("create task");
}

fn deadline_draft<'a>(task: &'a str, at: i64) -> EtaBoundDraft<'a> {
    EtaBoundDraft {
        project_id: PROJECT,
        task_id: task,
        scope: "task",
        slot: "",
        deadline_at: Some(at),
        time_budget_seconds: None,
    }
}

fn hint_draft(step: i64, seconds: u64, model: &str) -> CheckpointDraft {
    let mut draft = CheckpointDraft::minimal(step, "golden goal", "continue");
    draft.agent_estimate = Some(AgentEstimate {
        remaining_seconds: seconds,
        model: model.to_string(),
    });
    draft
}

fn task_version(orch: &Orchestrator, task: &str) -> u32 {
    orch.database()
        .get_task(PROJECT, task)
        .expect("get task")
        .version
}

fn all_events(orch: &Orchestrator, task: &str) -> Vec<EventEnvelope> {
    match orch.database().replay(PROJECT, task, None).expect("replay") {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn eta_records(orch: &Orchestrator, task: &str) -> Vec<Value> {
    all_events(orch, task)
        .into_iter()
        .filter(|event| event.event_type == EventType::EtaUpdated)
        .map(|event| {
            json!({
                "seq": event.seq,
                "project_id": event.project_id,
                "task_id": event.task_id,
                "type": event.event_type.as_str(),
                "payload": event.payload,
                "state_version": event.state_version,
                "created_at": event.created_at,
                "schema_version": event.schema_version,
            })
        })
        .collect()
}

fn generate(clock: &FixedClock) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let redactor = Redactor::empty();
    let mut records = Vec::new();

    // Task-scope deadline, attempt-scope deadline after a claim, then an agent
    // hint and a changed deadline (the hint is carried in the emitted payload),
    // then pause (`unknown`) and resume (recomputed deadline).
    let deadline_dir = tempfile::tempdir()?;
    let mut deadline = open(&deadline_dir.path().join("deadline.sqlite"), clock);
    create(&mut deadline, clock, "golden-deadline");
    deadline.set_eta_bound(
        deadline_draft("golden-deadline", NOW + 7200),
        clock,
        &redactor,
    )?;
    let claim = deadline
        .claim_next(PROJECT, "worker", 3600, clock, &redactor)?
        .ok_or("deadline claim missing")?;
    if claim.task.task_id != "golden-deadline" {
        return Err("unexpected claim order".into());
    }
    deadline.checkpoint(
        PROJECT,
        "golden-deadline",
        &hint_draft(1, 1800, "golden-model"),
        clock,
        &redactor,
    )?;
    deadline.set_eta_bound(
        deadline_draft("golden-deadline", NOW + 8400),
        clock,
        &redactor,
    )?;
    clock.advance(300);
    let paused_version = task_version(&deadline, "golden-deadline");
    deadline.pause(
        PROJECT,
        "golden-deadline",
        paused_version,
        &CheckpointDraft::minimal(2, "golden goal", "after pause"),
        clock,
        &redactor,
    )?;
    clock.advance(600);
    let resumed_version = task_version(&deadline, "golden-deadline");
    deadline.resume(
        PROJECT,
        "golden-deadline",
        resumed_version,
        clock,
        &redactor,
    )?;
    records.extend(eta_records(&deadline, "golden-deadline"));

    // Task-scope time budget (active-work deadline) and a quota wait that keeps
    // `next_eligible_at` on the task row rather than in the ETA value.
    let wait_dir = tempfile::tempdir()?;
    let mut wait = open(&wait_dir.path().join("wait.sqlite"), clock);
    create(&mut wait, clock, "golden-wait");
    wait.set_eta_bound(
        EtaBoundDraft {
            project_id: PROJECT,
            task_id: "golden-wait",
            scope: "task",
            slot: "",
            deadline_at: None,
            time_budget_seconds: Some(3600),
        },
        clock,
        &redactor,
    )?;
    let wait_claim = wait
        .claim_next(PROJECT, "worker", 3600, clock, &redactor)?
        .ok_or("wait claim missing")?;
    if wait_claim.task.task_id != "golden-wait" {
        return Err("unexpected claim order".into());
    }
    clock.advance(600);
    wait.checkpoint(
        PROJECT,
        "golden-wait",
        &CheckpointDraft::minimal(1, "golden goal", "continue"),
        clock,
        &redactor,
    )?;
    let wait_version = task_version(&wait, "golden-wait");
    wait.database_mut().mark_waiting(
        &WaitRequest {
            project_id: PROJECT,
            task_id: "golden-wait",
            expected_version: wait_version,
            reason: WaitReason::Quota,
            resume_policy: ResumePolicy::Manual,
            next_eligible_at: Some(NOW + 2200),
        },
        clock,
        &redactor,
    )?;
    let waited = wait.database().get_task(PROJECT, "golden-wait")?;
    if waited.status != TaskStatus::Waiting {
        return Err("expected generic waiting status".into());
    }
    if waited.next_eligible_at != Some(NOW + 2200) {
        return Err("expected recorded next_eligible_at".into());
    }
    records.extend(eta_records(&wait, "golden-wait"));

    // Delegation slot bound.
    let slot_dir = tempfile::tempdir()?;
    let mut slot = open(&slot_dir.path().join("slot.sqlite"), clock);
    create(&mut slot, clock, "golden-slot");
    let slot_claim = slot
        .claim_next(PROJECT, "worker", 3600, clock, &redactor)?
        .ok_or("slot claim missing")?;
    if slot_claim.task.task_id != "golden-slot" {
        return Err("unexpected claim order".into());
    }
    let fence = DelegationFence::from_claim(&slot_claim)?;
    slot.database_mut()
        .start_delegation(fence, "slot-a", true, clock)?;
    slot.set_eta_bound(
        EtaBoundDraft {
            project_id: PROJECT,
            task_id: "golden-slot",
            scope: "slot",
            slot: "slot-a",
            deadline_at: Some(NOW + 1800),
            time_budget_seconds: None,
        },
        clock,
        &redactor,
    )?;
    records.extend(eta_records(&slot, "golden-slot"));

    // Historical estimate from five completed tasks (ADR 0184).
    let history_dir = tempfile::tempdir()?;
    let mut history = open(&history_dir.path().join("history.sqlite"), clock);
    let timed = FixedClock::new(NOW);
    for (index, seconds) in [600, 900, 1200, 1500, 1800].into_iter().enumerate() {
        let task = format!("golden-done-{index}");
        create(&mut history, &timed, &task);
        let claim = history
            .claim_next(PROJECT, "worker", 3600, &timed, &redactor)?
            .ok_or("history claim missing")?;
        timed.advance(seconds);
        let version = task_version(&history, &task);
        history.database_mut().finish_task(
            PROJECT,
            &task,
            version,
            LeaseProof {
                owner: "worker",
                lease_epoch: claim.lease.lease_epoch,
            },
            FinishOutcome::Completed,
            &timed,
            &redactor,
        )?;
    }
    create(&mut history, &timed, "golden-historical");
    records.extend(eta_records(&history, "golden-historical"));

    Ok(records)
}

#[test]
fn ui_golden_eta_payloads_match_rust_output() {
    let clock = FixedClock::new(NOW);
    let records = generate(&clock).expect("generate golden records");
    let kinds: Vec<(String, String, String)> = records
        .iter()
        .map(|record| {
            (
                record["payload"]["scope"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
                record["payload"]["source"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
                record["payload"]["coarse_stage"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect();
    // The golden set must cover task, attempt and slot scopes, deadline and
    // unknown sources, and at least one advisory agent hint.
    assert!(
        kinds
            .iter()
            .any(|(scope, source, _)| scope == "task" && source == "deadline")
    );
    assert!(
        kinds
            .iter()
            .any(|(scope, source, _)| scope == "attempt" && source == "deadline")
    );
    assert!(kinds.iter().any(|(scope, _, _)| scope == "slot"));
    assert!(kinds.iter().any(|(_, source, _)| source == "unknown"));
    assert!(kinds.iter().any(|(_, source, _)| source == "historical"));
    assert!(
        records
            .iter()
            .any(|record| record["payload"]["agent_model"] == "golden-model")
    );

    let value = json!({
        "generated_by": "cargo test -p impkeeper-orchestrator --test eta_ui_golden (UPDATE_ETA_GOLDEN=1)",
        "contract": "docs/contracts/eta-contracts.md",
        "records": records,
    });
    let path = golden_path();
    if std::env::var("UPDATE_ETA_GOLDEN").is_ok() {
        std::fs::create_dir_all(path.parent().expect("golden parent")).expect("golden dir");
        std::fs::write(
            &path,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&value).expect("serialize golden")
            ),
        )
        .expect("write golden");
    }
    let on_disk: Value = serde_json::from_str(
        &std::fs::read_to_string(&path)
            .expect("golden file missing: run UPDATE_ETA_GOLDEN=1 cargo test -p impkeeper-orchestrator --test eta_ui_golden"),
    )
    .expect("golden json");
    assert_eq!(
        on_disk, value,
        "the UI golden file drifted from Rust output; regenerate it with UPDATE_ETA_GOLDEN=1"
    );
}
