//! Golden profile achievement pages produced by the real WP17 Rust storage
//! APIs (`achievement_page` / `evaluate_achievements`), shared with the WP12 UI
//! contract tests. The TypeScript parser must accept every golden page and
//! preserve its masking, progress and timestamps; run with
//! `UPDATE_ACHIEVEMENTS_GOLDEN=1` to regenerate after an intentional contract
//! change:
//!
//! `UPDATE_ACHIEVEMENTS_GOLDEN=1 cargo test -p impkeeper-orchestrator --test achievements_ui_golden`

mod support;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use impkeeper_core::activity_achievements::{
    ApprovalDecision, InspectTargetKind, OwnerInteraction,
};
use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_storage::{
    ClaimedTask, Database, DelegationFence, FinishOutcome, LeaseProof, SteerUpdate,
};
use rusqlite::params;
use serde_json::{Value, json};

const PROFILE: &str = "owner-golden";
const PROJECT: &str = "golden-project";
/// Divisible by 60 so timestamps stay readable and deterministic.
const NOW: i64 = 1_768_010_000;
const GOLDEN_NAME: &str = "achievements-rust-golden.json";

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../ui/packages/design-system/tests/fixtures")
        .join(GOLDEN_NAME)
}

fn open(path: &Path, clock: &FixedClock) -> Database {
    let mut db =
        Database::open_migrated(path, clock, &mut DeterministicRandom::new(7)).expect("database");
    support::activate_database(&mut db);
    db
}

fn empty() -> Redactor {
    Redactor::empty()
}

fn claim(db: &mut Database, project: &str, owner: &str, clock: &FixedClock) -> ClaimedTask {
    db.claim_next_task(project, owner, 600, clock, &empty())
        .expect("claim")
        .expect("queued task")
}

fn proof(claim: &ClaimedTask) -> LeaseProof<'_> {
    LeaseProof {
        owner: &claim.lease.owner,
        lease_epoch: claim.lease.lease_epoch,
    }
}

fn finish_completed(
    db: &mut Database,
    project: &str,
    task: &str,
    claim: &ClaimedTask,
    clock: &FixedClock,
) {
    let version = db.get_task(project, task).expect("task").version;
    let finished = db
        .finish_task(
            project,
            task,
            version,
            proof(claim),
            FinishOutcome::Completed,
            clock,
            &empty(),
        )
        .expect("finish");
    assert_eq!(finished.status, impkeeper_core::task::TaskStatus::Completed);
}

fn finish_failed(
    db: &mut Database,
    project: &str,
    task: &str,
    claim: &ClaimedTask,
    clock: &FixedClock,
) {
    let version = db.get_task(project, task).expect("task").version;
    db.finish_task(
        project,
        task,
        version,
        proof(claim),
        FinishOutcome::Failed { reason: "boom" },
        clock,
        &empty(),
    )
    .expect("finish failed");
}

fn insert_raw_event(
    path: &Path,
    project: &str,
    task: &str,
    event_type: &str,
    payload: Value,
    version: u32,
    at: i64,
) {
    let conn = rusqlite::Connection::open(path).expect("raw connection");
    conn.execute(
        "INSERT INTO events
            (project_id, task_id, type, payload_json, state_version, created_at, schema_version)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            project,
            task,
            event_type,
            payload.to_string(),
            i64::from(version),
            at,
            i64::from(impkeeper_core::EVENT_SCHEMA_VERSION)
        ],
    )
    .expect("insert raw event");
}

fn hidden_unlock_database(dir: &Path, name: &str) -> (Database, FixedClock) {
    let clock = FixedClock::new(NOW);
    let mut db = open(&dir.join(format!("{name}.sqlite")), &clock);
    db.record_owner_interaction(PROFILE, OwnerInteraction::WorkspaceOpened, &clock, &empty())
        .expect("workspace opened");
    db.record_owner_interaction(
        PROFILE,
        OwnerInteraction::ReplayActivityStream {
            from_seq: 0,
            latest_seq: 1,
        },
        &clock,
        &empty(),
    )
    .expect("replay interaction");
    db.evaluate_achievements(PROFILE, &clock)
        .expect("evaluate achievements");
    (db, clock)
}

fn fully_unlocked_database(dir: &Path) -> (Database, FixedClock) {
    let clock = FixedClock::new(NOW);
    let path = dir.join("fully-unlocked.sqlite");
    let mut db = open(&path, &clock);

    // Workspace closed before the first verified completion: night-shift.
    db.record_owner_interaction(PROFILE, OwnerInteraction::WorkspaceClosed, &clock, &empty())
        .expect("workspace closed");

    // task-a: uncertain/reconciled effect, cost evidence and both handover kinds.
    db.create_task(PROJECT, "task-a", &clock, &empty())
        .expect("create task-a");
    clock.advance(1);
    let claim_a = claim(&mut db, PROJECT, "worker-a", &clock);
    let version_a = db.get_task(PROJECT, "task-a").expect("task").version;
    insert_raw_event(
        &path,
        PROJECT,
        "task-a",
        "effect_uncertain",
        json!({ "idem_key": "effect-1", "effect_id": "e1" }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    insert_raw_event(
        &path,
        PROJECT,
        "task-a",
        "effect_reconciled",
        json!({ "idem_key": "effect-1", "effect_id": "e1" }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    insert_raw_event(
        &path,
        PROJECT,
        "task-a",
        "cost_evidence_recorded",
        json!({ "cost_label": "measured", "cost_micros": 7 }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    insert_raw_event(
        &path,
        PROJECT,
        "task-a",
        "task_handover_recorded",
        json!({ "kind": "session_rotation" }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    insert_raw_event(
        &path,
        PROJECT,
        "task-a",
        "task_handover_recorded",
        json!({
            "kind": "failover",
            "source_provider": "p1",
            "source_model": "m1",
            "target_provider": "p2",
            "target_model": "m2",
        }),
        version_a,
        clock.now_unix_seconds(),
    );
    clock.advance(1);
    finish_completed(&mut db, PROJECT, "task-a", &claim_a, &clock);

    // task-h: three attempts ending in verified completion.
    db.create_task(PROJECT, "task-h", &clock, &empty())
        .expect("create task-h");
    clock.advance(1);
    for _ in 0..2 {
        let claimed = claim(&mut db, PROJECT, "worker-h", &clock);
        clock.advance(1);
        finish_failed(&mut db, PROJECT, "task-h", &claimed, &clock);
        let version = db.get_task(PROJECT, "task-h").expect("task").version;
        db.retry_task(PROJECT, "task-h", version, None, &clock, &empty())
            .expect("retry task-h");
        clock.advance(1);
    }
    let claim_h = claim(&mut db, PROJECT, "worker-h", &clock);
    clock.advance(1);
    finish_completed(&mut db, PROJECT, "task-h", &claim_h, &clock);

    // task-d: steering while running followed by verified completion.
    db.create_task(PROJECT, "task-d", &clock, &empty())
        .expect("create task-d");
    clock.advance(1);
    let claim_d = claim(&mut db, PROJECT, "worker-d", &clock);
    let version_d = db.get_task(PROJECT, "task-d").expect("task").version;
    db.steer_task(
        PROJECT,
        "task-d",
        version_d,
        &SteerUpdate {
            from_step: 0,
            invalidated_steps: Vec::new(),
            invalidated_approvals: Vec::new(),
            note: Some("steer note".to_string()),
        },
        &clock,
        &empty(),
    )
    .expect("steer task-d");
    clock.advance(1);
    finish_completed(&mut db, PROJECT, "task-d", &claim_d, &clock);

    // task-r: checkpoint, restart recovery and verified completion.
    db.create_task(PROJECT, "task-r", &clock, &empty())
        .expect("create task-r");
    clock.advance(1);
    let claim_r = claim(&mut db, PROJECT, "worker-r", &clock);
    db.save_checkpoint(
        PROJECT,
        "task-r",
        1,
        &json!({ "step": 1 }),
        &clock,
        &empty(),
    )
    .expect("save checkpoint");
    clock.advance(1);
    db.record_restart_recovery(PROFILE, PROJECT, "task-r", &clock, &empty())
        .expect("record restart recovery");
    clock.advance(1);
    finish_completed(&mut db, PROJECT, "task-r", &claim_r, &clock);

    // task-t: delegated slot with retained verified receipt.
    db.create_task(PROJECT, "task-t", &clock, &empty())
        .expect("create task-t");
    clock.advance(1);
    let claim_t = claim(&mut db, PROJECT, "worker-t", &clock);
    db.start_delegation(
        DelegationFence::from_claim(&claim_t).expect("fence"),
        "slot-verified",
        true,
        &clock,
    )
    .expect("start delegation");
    clock.advance(1);
    db.settle_verified_delegation(
        DelegationFence::from_claim(&claim_t).expect("fence"),
        "slot-verified",
        &[NonZeroU32::new(1).expect("receipt")],
        &clock,
    )
    .expect("settle verified");
    clock.advance(1);
    finish_completed(&mut db, PROJECT, "task-t", &claim_t, &clock);

    // Five more completions on a second project (steady-hands = ten).
    for index in 1..=5 {
        let task = format!("task-b{index}");
        db.create_task("golden-project-b", &task, &clock, &empty())
            .expect("create task-b");
        clock.advance(1);
        let claimed = claim(&mut db, "golden-project-b", "worker-b", &clock);
        clock.advance(1);
        finish_completed(&mut db, "golden-project-b", &task, &claimed, &clock);
    }
    db.record_owner_interaction(PROFILE, OwnerInteraction::WorkspaceOpened, &clock, &empty())
        .expect("workspace opened");

    // Four agents working at the same recorded instant: three running leads
    // plus one started shared-desk subagent.
    for task in ["lead-c1", "lead-c2", "lead-c3"] {
        db.create_task("golden-project-c", task, &clock, &empty())
            .expect("create lead");
    }
    clock.advance(1);
    let claim_c1 = claim(&mut db, "golden-project-c", "worker-c1", &clock);
    let _claim_c2 = claim(&mut db, "golden-project-c", "worker-c2", &clock);
    let _claim_c3 = claim(&mut db, "golden-project-c", "worker-c3", &clock);
    db.start_delegation(
        DelegationFence::from_claim(&claim_c1).expect("fence"),
        "slot-shared",
        false,
        &clock,
    )
    .expect("start shared delegation");
    clock.advance(1);

    // Owner interactions: receipt details, distinct inspections, approval
    // details before decision and replay from an earlier point.
    db.record_owner_interaction(
        PROFILE,
        OwnerInteraction::OpenFinishedTaskDetails {
            task_id: "task-a".to_string(),
        },
        &clock,
        &empty(),
    )
    .expect("open finished task details");
    for (kind, id) in [
        (InspectTargetKind::Task, "task-a"),
        (InspectTargetKind::Message, "message-1"),
        (InspectTargetKind::Agent, "agent-1"),
        (InspectTargetKind::Task, "task-b1"),
        (InspectTargetKind::Message, "message-2"),
    ] {
        db.record_owner_interaction(
            PROFILE,
            OwnerInteraction::InspectItem {
                target_kind: kind,
                target_id: id.to_string(),
            },
            &clock,
            &empty(),
        )
        .expect("inspect item");
    }
    db.record_owner_interaction(
        PROFILE,
        OwnerInteraction::OpenApprovalDetails {
            approval_id: "approval-1".to_string(),
        },
        &clock,
        &empty(),
    )
    .expect("open approval details");
    db.record_owner_interaction(
        PROFILE,
        OwnerInteraction::ApprovalDecisionRecorded {
            approval_id: "approval-1".to_string(),
            decision: ApprovalDecision::Approved,
        },
        &clock,
        &empty(),
    )
    .expect("approval decision");
    db.record_owner_interaction(
        PROFILE,
        OwnerInteraction::ReplayActivityStream {
            from_seq: 1,
            latest_seq: 5,
        },
        &clock,
        &empty(),
    )
    .expect("replay interaction");

    // Emergency stop activated and later released: red-button.
    let report = db
        .activate_emergency_stop(PROFILE, &clock)
        .expect("activate emergency stop");
    clock.advance(1);
    db.release_emergency_stop(PROFILE, report.state.version, &[], &clock)
        .expect("release emergency stop");

    let page = db
        .evaluate_achievements(PROFILE, &clock)
        .expect("evaluate fully unlocked page");
    assert_eq!(page.unlocked_count, 17);
    assert_eq!(page.unseen_count, 17);
    assert_eq!(
        page.goals[1]
            .progress
            .as_ref()
            .map(|progress| progress.current),
        Some(10)
    );
    assert_eq!(
        page.goals[2]
            .progress
            .as_ref()
            .map(|progress| progress.current),
        Some(4)
    );
    (db, clock)
}

fn build_cases() -> Vec<(String, Value)> {
    let dir = std::env::temp_dir().join(format!(
        "impkeeper-achievements-golden-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let mut cases: Vec<(String, Value)> = Vec::new();

    // 1. Fresh profile: hidden goals masked, bounded progress at zero.
    let clock = FixedClock::new(NOW);
    let empty_db = open(&dir.join("empty.sqlite"), &clock);
    let page = empty_db.achievement_page(PROFILE).expect("empty page");
    assert_eq!(page.unlocked_count, 0);
    assert_eq!(page.unseen_count, 0);
    cases.push((
        "empty-masked".to_string(),
        serde_json::to_value(&page).expect("serialize page"),
    ));

    // 2. Two verified completions: first-light unlocked, bounded progress.
    let clock = FixedClock::new(NOW);
    let mut progress = open(&dir.join("progress.sqlite"), &clock);
    for task in ["task-golden-a", "task-golden-b"] {
        progress
            .create_task(PROJECT, task, &clock, &empty())
            .expect("create task");
        let claimed = claim(&mut progress, PROJECT, "worker-golden", &clock);
        finish_completed(&mut progress, PROJECT, task, &claimed, &clock);
    }
    let page = progress
        .evaluate_achievements(PROFILE, &clock)
        .expect("evaluate progress page");
    assert_eq!(page.unlocked_count, 1);
    assert_eq!(page.unseen_count, 1);
    cases.push((
        "progress".to_string(),
        serde_json::to_value(&page).expect("serialize page"),
    ));

    // 3. Unlocked hidden goal: name revealed, notice sequence and timestamp set.
    let (hidden_db, _) = hidden_unlock_database(&dir, "hidden-unlocked");
    let page = hidden_db
        .achievement_page(PROFILE)
        .expect("hidden unlocked page");
    assert_eq!(page.unlocked_count, 1);
    assert_eq!(page.unseen_count, 1);
    cases.push((
        "hidden-unlocked".to_string(),
        serde_json::to_value(&page).expect("serialize page"),
    ));

    // 4. Same profile after marking notices seen: unseen count cleared.
    let (mut seen_db, clock) = hidden_unlock_database(&dir, "hidden-seen");
    let events = seen_db
        .list_app_events(PROFILE, 0, 256)
        .expect("list app events");
    let latest_seq = events.last().map(|event| event.seq).expect("app events");
    seen_db
        .mark_achievement_notices_seen(PROFILE, latest_seq, &clock)
        .expect("mark notices seen");
    let page = seen_db.achievement_page(PROFILE).expect("seen page");
    assert_eq!(page.unseen_count, 0);
    cases.push((
        "hidden-seen".to_string(),
        serde_json::to_value(&page).expect("serialize page"),
    ));

    // 5. All 17 goals unlocked with positive bounded progress (10/10, 4/4).
    let (unlocked_db, _) = fully_unlocked_database(&dir);
    let page = unlocked_db
        .achievement_page(PROFILE)
        .expect("fully unlocked page");
    assert_eq!(page.unlocked_count, 17);
    cases.push((
        "fully-unlocked".to_string(),
        serde_json::to_value(&page).expect("serialize page"),
    ));

    let _ = std::fs::remove_dir_all(&dir);
    cases
}

#[test]
fn achievement_pages_match_the_shared_golden_file() {
    let cases = build_cases();
    let current = json!({
        "schema": "impkeeper.achievements-ui-golden.v1",
        "contract_version": 1,
        "profile_id": PROFILE,
        "pages": cases
            .iter()
            .map(|(name, page)| json!({ "name": name, "page": page }))
            .collect::<Vec<_>>(),
    });
    let path = golden_path();
    if std::env::var("UPDATE_ACHIEVEMENTS_GOLDEN").as_deref() == Ok("1") {
        let text = serde_json::to_string_pretty(&current).expect("pretty golden");
        std::fs::write(&path, format!("{text}\n")).expect("write golden");
        return;
    }
    let stored: Value = serde_json::from_str(
        &std::fs::read_to_string(&path).expect("read golden; run UPDATE_ACHIEVEMENTS_GOLDEN=1"),
    )
    .expect("parse golden");
    assert_eq!(stored, current, "achievement page golden drifted");
    // Coverage: masked, progress, unlocked hidden, seen and fully unlocked.
    let pages = current["pages"].as_array().expect("pages");
    assert_eq!(pages.len(), 5);
    assert_eq!(pages[0]["page"]["unlocked_count"], json!(0));
    assert_eq!(pages[0]["page"]["goals"][0]["unlocked"], json!(false));
    assert_eq!(
        pages[1]["page"]["goals"][1]["progress"]["current"],
        json!(2)
    );
    assert_eq!(pages[2]["page"]["goals"][16]["unlocked"], json!(true));
    assert_eq!(pages[3]["page"]["unseen_count"], json!(0));
    assert_eq!(pages[4]["page"]["unlocked_count"], json!(17));
    assert_eq!(
        pages[4]["page"]["goals"][1]["progress"]["current"],
        json!(10)
    );
    assert_eq!(
        pages[4]["page"]["goals"][2]["progress"]["current"],
        json!(4)
    );
    assert_eq!(pages[4]["page"]["goals"][11]["name"], json!("Night Shift"));
}
