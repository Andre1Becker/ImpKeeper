//! Golden office projections produced by the real WP17 Rust projector
//! (`project_office`), shared with the WP12 UI contract tests. The TypeScript
//! projector must match every golden case; run with `UPDATE_OFFICE_GOLDEN=1`
//! to regenerate after an intentional contract change:
//!
//! `UPDATE_OFFICE_GOLDEN=1 cargo test -p synapbench-core --test office_ui_golden`

use std::path::PathBuf;

use serde_json::{Value, json};
use synapbench_core::EVENT_SCHEMA_VERSION;
use synapbench_core::activity_achievements::{
    OfficeProjectionInput, OfficeSlotFact, OfficeSlotState, OfficeTaskFact, project_office,
};
use synapbench_core::event::{EventEnvelope, EventType};
use synapbench_core::task::TaskStatus;

const PROJECT: &str = "project-tidepool";
const BASE_TIME: i64 = 1_768_000_000;
const GOLDEN_NAME: &str = "office-rust-golden.json";

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../ui/packages/design-system/tests/fixtures")
        .join(GOLDEN_NAME)
}

fn event(seq: i64, task: &str, event_type: EventType, payload: Value) -> EventEnvelope {
    EventEnvelope {
        seq,
        project_id: PROJECT.to_string(),
        task_id: task.to_string(),
        event_type,
        payload,
        state_version: u32::try_from(seq.max(1)).unwrap_or(1),
        created_at: BASE_TIME + seq * 60,
        schema_version: EVENT_SCHEMA_VERSION,
    }
}

fn status(seq: i64, task: &str, to: &str) -> EventEnvelope {
    event(
        seq,
        task,
        EventType::TaskStatusChanged,
        json!({ "from": "queued", "to": to }),
    )
}

fn eta(seq: i64, task: &str, scope: &str) -> EventEnvelope {
    event(
        seq,
        task,
        EventType::EtaUpdated,
        json!({ "scope": scope, "source": "unknown" }),
    )
}

fn task(task_id: &str, status: TaskStatus) -> OfficeTaskFact {
    OfficeTaskFact {
        task_id: task_id.to_string(),
        status,
    }
}

fn slot(
    task_id: &str,
    slot: &str,
    state: OfficeSlotState,
    started_at: i64,
    finished_at: Option<i64>,
    receipts: u32,
) -> OfficeSlotFact {
    OfficeSlotFact {
        task_id: task_id.to_string(),
        slot: slot.to_string(),
        state,
        started_at,
        finished_at,
        receipts,
    }
}

fn input(
    tasks: Vec<OfficeTaskFact>,
    events: Vec<EventEnvelope>,
    slots: Vec<OfficeSlotFact>,
) -> OfficeProjectionInput {
    OfficeProjectionInput {
        project_id: PROJECT.to_string(),
        events,
        tasks,
        slots,
    }
}

fn question_case() -> OfficeProjectionInput {
    let task_id = "task-cache-question";
    input(
        vec![task(task_id, TaskStatus::Completed)],
        vec![
            event(
                1,
                task_id,
                EventType::TaskCreated,
                json!({ "title": "Read cache lifetime" }),
            ),
            status(2, task_id, "running"),
            event(
                3,
                task_id,
                EventType::CheckpointSaved,
                json!({ "step": "read config" }),
            ),
            status(4, task_id, "completed"),
        ],
        vec![],
    )
}

fn coding_case() -> OfficeProjectionInput {
    let task_id = "task-coding-ttl";
    input(
        vec![task(task_id, TaskStatus::WaitingForApproval)],
        vec![
            event(
                5,
                task_id,
                EventType::TaskCreated,
                json!({ "title": "Shorten cache lifetime" }),
            ),
            status(6, task_id, "running"),
            event(
                7,
                task_id,
                EventType::CheckpointSaved,
                json!({ "step": "prepare patch" }),
            ),
            status(8, task_id, "waiting_for_approval"),
        ],
        vec![],
    )
}

fn goal_case() -> OfficeProjectionInput {
    let build = "task-goal-build";
    let verify = "task-goal-verify";
    input(
        vec![
            task(build, TaskStatus::Completed),
            task(verify, TaskStatus::Blocked),
        ],
        vec![
            event(
                9,
                build,
                EventType::TaskCreated,
                json!({ "title": "Prepare patch snapshot" }),
            ),
            status(10, build, "running"),
            event(
                11,
                build,
                EventType::CheckpointSaved,
                json!({ "step": "patch snapshot ready" }),
            ),
            status(12, build, "completed"),
            event(
                13,
                verify,
                EventType::TaskCreated,
                json!({ "title": "Independent verification" }),
            ),
            status(14, verify, "blocked"),
        ],
        vec![
            slot(
                build,
                "slot-check",
                OfficeSlotState::Verified,
                BASE_TIME + 9 * 60,
                Some(BASE_TIME + 12 * 60),
                1,
            ),
            slot(
                verify,
                "slot-audit",
                OfficeSlotState::Started,
                BASE_TIME + 14 * 60,
                None,
                0,
            ),
        ],
    )
}

fn eta_case() -> OfficeProjectionInput {
    let deadline = "task-eta-deadline";
    let unknown = "task-eta-unknown";
    let quota = "task-eta-quota";
    let resumed = "task-eta-resumed";
    let paused = "task-eta-paused";
    input(
        vec![
            task(deadline, TaskStatus::Running),
            task(unknown, TaskStatus::Running),
            task(quota, TaskStatus::WaitingForQuota),
            task(resumed, TaskStatus::Running),
            task(paused, TaskStatus::Paused),
        ],
        vec![
            event(
                18,
                deadline,
                EventType::TaskCreated,
                json!({ "title": "Migrate tide archive" }),
            ),
            status(19, deadline, "running"),
            eta(20, deadline, "task"),
            eta(21, deadline, "attempt"),
            event(
                22,
                deadline,
                EventType::CheckpointSaved,
                json!({ "step": "copy archive part 1" }),
            ),
            eta(23, deadline, "task"),
            event(
                24,
                unknown,
                EventType::TaskCreated,
                json!({ "title": "Index archive notes" }),
            ),
            status(25, unknown, "running"),
            event(
                26,
                quota,
                EventType::TaskCreated,
                json!({ "title": "Sync tide stations" }),
            ),
            status(27, quota, "running"),
            eta(28, quota, "task"),
            status(29, quota, "waiting_for_quota"),
            eta(30, quota, "task"),
            event(
                31,
                resumed,
                EventType::TaskCreated,
                json!({ "title": "Rebuild search index" }),
            ),
            status(32, resumed, "running"),
            eta(33, resumed, "task"),
            status(34, resumed, "paused"),
            eta(35, resumed, "task"),
            status(36, resumed, "running"),
            eta(37, resumed, "task"),
            event(
                38,
                paused,
                EventType::TaskCreated,
                json!({ "title": "Archive old logs" }),
            ),
            status(39, paused, "running"),
            eta(40, paused, "task"),
            status(41, paused, "paused"),
            eta(42, paused, "task"),
        ],
        vec![],
    )
}

fn shared_waiting_case() -> OfficeProjectionInput {
    let lead = "task-lead";
    input(
        vec![task(lead, TaskStatus::Running)],
        vec![
            event(
                1,
                lead,
                EventType::TaskCreated,
                json!({ "title": "Shared desk" }),
            ),
            status(2, lead, "running"),
        ],
        vec![
            slot(
                lead,
                "slot-zero",
                OfficeSlotState::OptionalFailed,
                100,
                Some(100),
                0,
            ),
            slot(lead, "slot-a", OfficeSlotState::Started, 100, None, 0),
            slot(lead, "slot-b", OfficeSlotState::Started, 100, None, 0),
            slot(lead, "slot-c", OfficeSlotState::Started, 100, None, 0),
        ],
    )
}

fn delivery_cap_case() -> OfficeProjectionInput {
    let lead = "task-lead";
    let mut slots = vec![slot(
        lead,
        "slot-noreceipt",
        OfficeSlotState::Verified,
        100,
        Some(150),
        0,
    )];
    for index in 0..10u32 {
        slots.push(slot(
            lead,
            &format!("slot-{index}"),
            OfficeSlotState::Verified,
            100,
            Some(200 + i64::from(index)),
            index + 1,
        ));
    }
    input(
        vec![task(lead, TaskStatus::Running)],
        vec![
            event(
                1,
                lead,
                EventType::TaskCreated,
                json!({ "title": "Delivery ledger" }),
            ),
            status(2, lead, "running"),
        ],
        slots,
    )
}

fn motion_verbs_case() -> OfficeProjectionInput {
    let paused = "task-paused";
    let stopped = "task-stopped";
    let retrying = "task-retrying";
    let verifying = "task-verifying";
    input(
        vec![
            task(paused, TaskStatus::Paused),
            task(stopped, TaskStatus::Stopped),
            task(retrying, TaskStatus::Retrying),
            task(verifying, TaskStatus::Verifying),
        ],
        vec![
            event(
                1,
                paused,
                EventType::TaskCreated,
                json!({ "title": "Paused" }),
            ),
            status(2, paused, "running"),
            status(3, paused, "paused"),
            event(
                4,
                stopped,
                EventType::TaskCreated,
                json!({ "title": "Stopped" }),
            ),
            status(5, stopped, "running"),
            status(6, stopped, "stopped"),
            event(
                7,
                retrying,
                EventType::TaskCreated,
                json!({ "title": "Retrying" }),
            ),
            status(8, retrying, "running"),
            status(9, retrying, "retrying"),
            event(
                10,
                verifying,
                EventType::TaskCreated,
                json!({ "title": "Verifying" }),
            ),
            status(11, verifying, "running"),
            status(12, verifying, "verifying"),
        ],
        vec![],
    )
}

fn effect_verbs_case() -> OfficeProjectionInput {
    let confirmed = "task-confirmed";
    let reconciled = "task-reconciled";
    let compensated = "task-compensated";
    let prepared = "task-prepared";
    input(
        vec![
            task(confirmed, TaskStatus::Running),
            task(reconciled, TaskStatus::Running),
            task(compensated, TaskStatus::Running),
            task(prepared, TaskStatus::Running),
        ],
        vec![
            event(
                1,
                confirmed,
                EventType::TaskCreated,
                json!({ "title": "Confirmed" }),
            ),
            status(2, confirmed, "running"),
            event(3, confirmed, EventType::EffectConfirmed, json!({})),
            event(
                4,
                reconciled,
                EventType::TaskCreated,
                json!({ "title": "Reconciled" }),
            ),
            status(5, reconciled, "running"),
            event(6, reconciled, EventType::EffectReconciled, json!({})),
            event(
                7,
                compensated,
                EventType::TaskCreated,
                json!({ "title": "Compensated" }),
            ),
            status(8, compensated, "running"),
            event(9, compensated, EventType::EffectCompensated, json!({})),
            event(
                10,
                prepared,
                EventType::TaskCreated,
                json!({ "title": "Prepared" }),
            ),
            status(11, prepared, "running"),
            event(12, prepared, EventType::EffectPrepared, json!({})),
        ],
        vec![],
    )
}

fn calling_verb_case() -> OfficeProjectionInput {
    let calling = "task-calling";
    input(
        vec![task(calling, TaskStatus::Running)],
        vec![
            event(
                1,
                calling,
                EventType::TaskCreated,
                json!({ "title": "Calling" }),
            ),
            status(2, calling, "running"),
            event(3, calling, EventType::EffectPrepared, json!({})),
            event(4, calling, EventType::EffectDispatched, json!({})),
        ],
        vec![],
    )
}

fn handover_verb_case() -> OfficeProjectionInput {
    let task_id = "task-handover";
    input(
        vec![task(task_id, TaskStatus::Running)],
        vec![
            event(
                1,
                task_id,
                EventType::TaskCreated,
                json!({ "title": "Handover" }),
            ),
            status(2, task_id, "running"),
            event(
                3,
                task_id,
                EventType::TaskHandoverRecorded,
                json!({ "kind": "session_rotation" }),
            ),
        ],
        vec![],
    )
}

fn reconciling_slots_case() -> OfficeProjectionInput {
    let done = "task-done";
    let reconciling = "task-reconciling";
    let queued = "task-queued";
    let packed = "task-packed";
    let uncertain = "task-uncertain";
    input(
        vec![
            task(done, TaskStatus::Completed),
            task(reconciling, TaskStatus::Reconciling),
            task(queued, TaskStatus::Queued),
            task(packed, TaskStatus::Running),
            task(uncertain, TaskStatus::Running),
        ],
        vec![
            event(1, done, EventType::TaskCreated, json!({ "title": "Done" })),
            status(2, done, "running"),
            status(3, done, "completed"),
            event(
                4,
                reconciling,
                EventType::TaskCreated,
                json!({ "title": "Reconciling" }),
            ),
            status(5, reconciling, "running"),
            status(6, reconciling, "reconciling"),
            event(
                7,
                queued,
                EventType::TaskCreated,
                json!({ "title": "Queued" }),
            ),
            event(
                8,
                packed,
                EventType::TaskCreated,
                json!({ "title": "Packed" }),
            ),
            status(9, packed, "running"),
            event(
                10,
                packed,
                EventType::ContextRotated,
                json!({ "rotated": true }),
            ),
            event(
                11,
                uncertain,
                EventType::TaskCreated,
                json!({ "title": "Uncertain" }),
            ),
            status(12, uncertain, "running"),
            event(13, uncertain, EventType::EffectUncertain, json!({})),
        ],
        vec![
            slot(done, "slot-ended", OfficeSlotState::Started, 170, None, 0),
            slot(
                done,
                "slot-zero",
                OfficeSlotState::Verified,
                50,
                Some(60),
                0,
            ),
            slot(queued, "slot-b", OfficeSlotState::Started, 100, None, 0),
            slot(packed, "slot-a", OfficeSlotState::Started, 110, None, 0),
            slot(uncertain, "slot-c", OfficeSlotState::Started, 120, None, 0),
        ],
    )
}

fn cases() -> Vec<(&'static str, OfficeProjectionInput)> {
    vec![
        ("question", question_case()),
        ("coding", coding_case()),
        ("goal", goal_case()),
        ("eta", eta_case()),
        ("shared-waiting", shared_waiting_case()),
        ("delivery-cap", delivery_cap_case()),
        ("motion-verbs", motion_verbs_case()),
        ("effect-verbs", effect_verbs_case()),
        ("calling-verb", calling_verb_case()),
        ("reconciling-slots", reconciling_slots_case()),
        ("handover-verb", handover_verb_case()),
    ]
}

#[test]
fn ui_golden_office_projections_match_rust_output() {
    let mut golden_cases = Vec::new();
    let mut has_waiting = false;
    let mut bubbles = std::collections::BTreeSet::new();
    let mut worker_states = std::collections::BTreeSet::new();
    let mut has_shared_occupant = false;
    let mut has_delivery = false;
    let mut has_whiteboard = false;
    let mut has_arrivals_after_departure = false;
    for (name, input) in cases() {
        let projection =
            project_office(&input).unwrap_or_else(|error| panic!("case {name}: {error:?}"));
        if projection.waiting_count > 0 {
            has_waiting = true;
        }
        for worker in &projection.workers {
            bubbles.insert(worker.speech_bubble.clone());
            worker_states.insert(worker.state.as_str());
        }
        if projection
            .shared_desk
            .seats
            .iter()
            .any(|seat| seat.occupant.is_some())
        {
            has_shared_occupant = true;
        }
        if !projection.deliveries.is_empty() {
            has_delivery = true;
        }
        if !projection.whiteboard.completed_task_ids.is_empty() {
            has_whiteboard = true;
        }
        if projection.workers.iter().any(|worker| {
            worker.drink == synapbench_core::activity_achievements::OfficeDrink::Tea
                || worker.drink == synapbench_core::activity_achievements::OfficeDrink::Water
        }) {
            has_arrivals_after_departure = true;
        }
        golden_cases.push(json!({
            "name": name,
            "input": input,
            "projection": projection,
        }));
    }
    assert!(
        has_waiting,
        "golden cases must cover an off-screen waiting count"
    );
    assert!(
        has_shared_occupant,
        "golden cases must cover a shared-seat subagent"
    );
    assert!(has_delivery, "golden cases must cover a verified delivery");
    assert!(
        has_whiteboard,
        "golden cases must cover a completed-task whiteboard"
    );
    assert!(
        has_arrivals_after_departure,
        "golden cases must cover varied drinks"
    );
    assert_eq!(
        worker_states.into_iter().collect::<Vec<_>>(),
        vec!["blocked", "reconciling", "waiting", "working"],
        "golden cases must cover every worker state"
    );
    assert_eq!(
        bubbles.into_iter().collect::<Vec<_>>(),
        vec![
            "adjusting",
            "blocked",
            "calling",
            "checking",
            "confirming",
            "handing over",
            "packing",
            "paused",
            "preparing",
            "recording",
            "retrying",
            "saving",
            "starting",
            "stopped",
            "verifying",
            "waiting",
            "working",
        ],
        "golden cases must cover every emitted bubble verb"
    );

    let value = json!({
        "generated_by": "cargo test -p synapbench-core --test office_ui_golden (UPDATE_OFFICE_GOLDEN=1)",
        "contract": "docs/contracts/activity-achievements-contracts.md",
        "cases": golden_cases,
    });
    let path = golden_path();
    if std::env::var("UPDATE_OFFICE_GOLDEN").is_ok() {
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
        &std::fs::read_to_string(&path).expect(
            "golden file missing: run UPDATE_OFFICE_GOLDEN=1 cargo test -p synapbench-core --test office_ui_golden",
        ),
    )
    .expect("golden json");
    assert_eq!(
        on_disk, value,
        "the UI office golden file drifted from Rust output; regenerate it with UPDATE_OFFICE_GOLDEN=1"
    );
}
