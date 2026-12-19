use serde_json::{Value, json};
use synapbench_core::EVENT_SCHEMA_VERSION;
use synapbench_core::activity_achievements::*;
use synapbench_core::event::{EventEnvelope, EventType};
use synapbench_core::task::TaskStatus;

fn event(
    seq: i64,
    project: &str,
    task: &str,
    event_type: EventType,
    payload: Value,
    created_at: i64,
) -> EventEnvelope {
    EventEnvelope {
        seq,
        project_id: project.to_string(),
        task_id: task.to_string(),
        event_type,
        payload,
        state_version: u32::try_from(seq.max(1)).unwrap_or(1),
        created_at,
        schema_version: EVENT_SCHEMA_VERSION,
    }
}

fn created(seq: i64, project: &str, task: &str, at: i64) -> EventEnvelope {
    event(
        seq,
        project,
        task,
        EventType::TaskCreated,
        json!({ "project_id": project, "task_id": task }),
        at,
    )
}

fn status(seq: i64, project: &str, task: &str, at: i64, to: &str) -> EventEnvelope {
    event(
        seq,
        project,
        task,
        EventType::TaskStatusChanged,
        json!({ "from": "queued", "to": to }),
        at,
    )
}

fn task_fact(task_id: &str, status: TaskStatus) -> OfficeTaskFact {
    OfficeTaskFact {
        task_id: task_id.to_string(),
        status,
    }
}

#[test]
fn new_event_types_round_trip() {
    for (event_type, label) in [
        (
            EventType::OwnerInteractionRecorded,
            "owner_interaction_recorded",
        ),
        (
            EventType::RestartRecoveryRecorded,
            "restart_recovery_recorded",
        ),
        (EventType::AchievementUnlocked, "achievement_unlocked"),
    ] {
        assert_eq!(event_type.as_str(), label);
        assert_eq!(label.parse::<EventType>().expect("parse"), event_type);
    }
}

#[test]
fn office_seats_admit_in_order_wait_off_screen_and_keep_seats_through_work_changes() {
    let project = "project-a";
    let events = vec![
        created(1, project, "task-1", 10),
        created(2, project, "task-2", 11),
        created(3, project, "task-3", 12),
        created(4, project, "task-4", 13),
        created(5, project, "task-5", 14),
        created(6, project, "task-6", 15),
    ];
    let tasks = vec![
        task_fact("task-1", TaskStatus::Queued),
        task_fact("task-2", TaskStatus::Queued),
        task_fact("task-3", TaskStatus::Queued),
        task_fact("task-4", TaskStatus::Queued),
        task_fact("task-5", TaskStatus::Queued),
        task_fact("task-6", TaskStatus::Queued),
    ];
    let input = OfficeProjectionInput {
        project_id: project.to_string(),
        events,
        tasks,
        slots: Vec::new(),
    };
    let first = project_office(&input).expect("projection");
    let second = project_office(&input).expect("projection");
    assert_eq!(first, second);
    assert_eq!(first.floor.project_id, project);
    assert_eq!(first.desks.len(), PERMANENT_DESKS);
    assert_eq!(first.shared_desk.seats.len(), SHARED_SEATS);
    assert_eq!(first.waiting_count, 2);
    let seated: Vec<&str> = first
        .workers
        .iter()
        .map(|worker| worker.worker_id.as_str())
        .collect();
    assert_eq!(
        seated,
        vec!["lead:task-1", "lead:task-2", "lead:task-3", "lead:task-4"]
    );
    assert_eq!(first.workers[0].drink, OfficeDrink::Coffee);
    assert_eq!(first.workers[1].drink, OfficeDrink::Tea);
    assert_eq!(first.workers[2].drink, OfficeDrink::Water);
    assert_eq!(first.workers[3].drink, OfficeDrink::Energy);
    assert!(first.workers.iter().all(|worker| worker.laptop));
    assert_eq!(first.workers[0].state, OfficeWorkerState::Waiting);
    assert_eq!(first.workers[0].speech_bubble, "starting");
    assert!(first.ambient.plant_motion && first.ambient.window_motion);
    assert!(first.whiteboard.completed_task_ids.is_empty());
    assert!(first.deliveries.is_empty());

    // task-1 completes: desk 0 goes to the first waiting assignment task-5;
    // task-5 keeps its seat through running, steering and handover events.
    let mut events = input.events.clone();
    events.push(status(7, project, "task-1", 20, "completed"));
    events.push(status(8, project, "task-5", 21, "running"));
    events.push(event(
        9,
        project,
        "task-5",
        EventType::TaskSteered,
        json!({ "note": "CANARY_BUBBLE_TEXT" }),
        22,
    ));
    events.push(event(
        10,
        project,
        "task-5",
        EventType::TaskHandoverRecorded,
        json!({ "kind": "session_rotation" }),
        23,
    ));
    let mut tasks = input.tasks.clone();
    tasks[0] = task_fact("task-1", TaskStatus::Completed);
    tasks[4] = task_fact("task-5", TaskStatus::Running);
    let projection = project_office(&OfficeProjectionInput {
        project_id: project.to_string(),
        events,
        tasks,
        slots: Vec::new(),
    })
    .expect("projection");
    assert_eq!(projection.waiting_count, 1);
    assert_eq!(projection.whiteboard.completed_task_ids, vec!["task-1"]);
    let task5 = projection
        .workers
        .iter()
        .find(|worker| worker.task_id == "task-5")
        .expect("task-5 seated");
    assert_eq!(task5.seat.index, 0);
    assert_eq!(task5.state, OfficeWorkerState::Working);
    assert_eq!(task5.speech_bubble, "handing over");
    // Seat 0 already admitted one prior worker, so the second admission gets
    // the next drink in the fixed cycle.
    assert_eq!(task5.drink, OfficeDrink::Tea);
    let serialized = serde_json::to_string(&projection).expect("json");
    assert!(!serialized.contains("CANARY_BUBBLE_TEXT"));
    assert_eq!(projection.desks.len(), PERMANENT_DESKS);
}

#[test]
fn office_shared_seats_and_verified_receipt_deliveries_are_bounded() {
    let project = "project-a";
    let mut events = vec![
        created(1, project, "task-1", 1),
        status(2, project, "task-1", 2, "running"),
    ];
    let mut slots = vec![
        OfficeSlotFact {
            task_id: "task-1".to_string(),
            slot: "slot-a".to_string(),
            state: OfficeSlotState::Started,
            started_at: 5,
            finished_at: None,
            receipts: 0,
        },
        OfficeSlotFact {
            task_id: "task-1".to_string(),
            slot: "slot-b".to_string(),
            state: OfficeSlotState::Started,
            started_at: 5,
            finished_at: None,
            receipts: 0,
        },
        OfficeSlotFact {
            task_id: "task-1".to_string(),
            slot: "slot-c".to_string(),
            state: OfficeSlotState::Started,
            started_at: 5,
            finished_at: None,
            receipts: 0,
        },
        OfficeSlotFact {
            task_id: "task-1".to_string(),
            slot: "slot-done".to_string(),
            state: OfficeSlotState::Verified,
            started_at: 3,
            finished_at: Some(4),
            receipts: 2,
        },
        OfficeSlotFact {
            task_id: "task-1".to_string(),
            slot: "slot-legacy".to_string(),
            state: OfficeSlotState::Verified,
            started_at: 3,
            finished_at: Some(4),
            receipts: 0,
        },
    ];
    let input = OfficeProjectionInput {
        project_id: project.to_string(),
        events: events.clone(),
        tasks: vec![task_fact("task-1", TaskStatus::Running)],
        slots: slots.clone(),
    };
    let projection = project_office(&input).expect("projection");
    assert_eq!(projection.waiting_count, 1);
    let shared: Vec<&str> = projection
        .shared_desk
        .seats
        .iter()
        .map(|seat| seat.occupant.as_ref().expect("occupied").worker_id.as_str())
        .collect();
    assert_eq!(
        shared,
        vec!["subagent:task-1:slot-a", "subagent:task-1:slot-b"]
    );
    assert_eq!(
        projection.deliveries,
        vec![OfficeDelivery {
            task_id: "task-1".to_string(),
            slot: "slot-done".to_string(),
            from_desk: "shared".to_string(),
            to_desk: "lead".to_string(),
            receipts: 2,
        }]
    );

    // More than eight verified receipt slots keep only the newest eight.
    for index in 0..10 {
        let slot = format!("verified-{index:02}");
        slots.push(OfficeSlotFact {
            task_id: "task-1".to_string(),
            slot,
            state: OfficeSlotState::Verified,
            started_at: 3,
            finished_at: Some(10 + i64::from(index)),
            receipts: 1,
        });
    }
    let projection = project_office(&OfficeProjectionInput {
        project_id: project.to_string(),
        events: std::mem::take(&mut events),
        tasks: vec![task_fact("task-1", TaskStatus::Running)],
        slots,
    })
    .expect("projection");
    assert_eq!(projection.deliveries.len(), MAX_OFFICE_DELIVERIES);
    assert_eq!(projection.deliveries[0].slot, "verified-02");
    assert_eq!(projection.deliveries[7].slot, "verified-09");
}

#[test]
fn office_terminal_parent_ends_started_slots_and_desks_stay() {
    let project = "project-a";
    let events = vec![
        created(1, project, "task-1", 1),
        status(2, project, "task-1", 2, "completed"),
    ];
    let slots = vec![OfficeSlotFact {
        task_id: "task-1".to_string(),
        slot: "slot-a".to_string(),
        state: OfficeSlotState::Started,
        started_at: 2,
        finished_at: None,
        receipts: 0,
    }];
    let projection = project_office(&OfficeProjectionInput {
        project_id: project.to_string(),
        events,
        tasks: vec![task_fact("task-1", TaskStatus::Completed)],
        slots,
    })
    .expect("projection");
    assert!(projection.workers.is_empty());
    assert_eq!(projection.waiting_count, 0);
    assert_eq!(projection.desks.len(), PERMANENT_DESKS);
    assert!(projection.desks.iter().all(|desk| desk.occupant.is_none()));
    assert_eq!(projection.whiteboard.completed_task_ids, vec!["task-1"]);
    assert!(projection.ambient.plant_motion && projection.ambient.window_motion);
}

#[test]
fn office_projection_fails_closed_on_malformed_input() {
    let project = "project-a";
    let base_tasks = vec![task_fact("task-1", TaskStatus::Queued)];
    let base_events = vec![created(1, project, "task-1", 1)];
    let run = |input: OfficeProjectionInput| project_office(&input);
    assert_eq!(
        run(OfficeProjectionInput {
            project_id: project.to_string(),
            events: vec![
                created(2, project, "task-1", 1),
                created(1, project, "task-1", 2)
            ],
            tasks: base_tasks.clone(),
            slots: Vec::new(),
        }),
        Err(ActivityError::new("activity_projection_payload"))
    );
    let mut cross = created(2, "project-b", "task-1", 2);
    cross.project_id = "project-b".to_string();
    assert_eq!(
        run(OfficeProjectionInput {
            project_id: project.to_string(),
            events: vec![created(1, project, "task-1", 1), cross],
            tasks: base_tasks.clone(),
            slots: Vec::new(),
        }),
        Err(ActivityError::new("activity_projection_payload"))
    );
    let mut bad_status = status(2, project, "task-1", 2, "running");
    bad_status.payload = json!({ "to": "invented_status" });
    assert_eq!(
        run(OfficeProjectionInput {
            project_id: project.to_string(),
            events: vec![created(1, project, "task-1", 1), bad_status],
            tasks: base_tasks.clone(),
            slots: Vec::new(),
        }),
        Err(ActivityError::new("activity_projection_payload"))
    );
    assert_eq!(
        run(OfficeProjectionInput {
            project_id: project.to_string(),
            events: base_events.clone(),
            tasks: vec![task_fact("task-1", TaskStatus::Running)],
            slots: Vec::new(),
        }),
        Err(ActivityError::new("activity_projection_payload"))
    );
    assert_eq!(
        run(OfficeProjectionInput {
            project_id: project.to_string(),
            events: base_events.clone(),
            tasks: base_tasks.clone(),
            slots: vec![OfficeSlotFact {
                task_id: "missing".to_string(),
                slot: "slot-a".to_string(),
                state: OfficeSlotState::Started,
                started_at: 1,
                finished_at: None,
                receipts: 0,
            }],
        }),
        Err(ActivityError::new("activity_projection_payload"))
    );
    assert_eq!(
        run(OfficeProjectionInput {
            project_id: project.to_string(),
            events: base_events.clone(),
            tasks: base_tasks.clone(),
            slots: vec![OfficeSlotFact {
                task_id: "task-1".to_string(),
                slot: "slot-a".to_string(),
                state: OfficeSlotState::Started,
                started_at: 1,
                finished_at: Some(2),
                receipts: 0,
            }],
        }),
        Err(ActivityError::new("activity_projection_payload"))
    );
    assert_eq!(
        run(OfficeProjectionInput {
            project_id: project.to_string(),
            events: vec![event(
                1,
                project,
                "task-1",
                EventType::OwnerInteractionRecorded,
                json!({}),
                1,
            )],
            tasks: base_tasks,
            slots: Vec::new(),
        }),
        Err(ActivityError::new("activity_projection_payload"))
    );
}

fn app_event(
    seq: i64,
    profile: &str,
    event_type: EventType,
    payload: Value,
    at: i64,
) -> AppEventRecord {
    AppEventRecord {
        seq,
        profile_id: profile.to_string(),
        event_type,
        payload,
        created_at: at,
        schema_version: EVENT_SCHEMA_VERSION,
    }
}

fn interaction(seq: i64, profile: &str, value: OwnerInteraction, at: i64) -> AppEventRecord {
    let payload = value.to_payload().expect("payload");
    app_event(
        seq,
        profile,
        EventType::OwnerInteractionRecorded,
        payload,
        at,
    )
}

/// Comprehensive facts unlocking all 17 catalogue goals.
fn all_goals_facts(profile: &str) -> AchievementFacts {
    let mut project_events = Vec::new();
    let mut seq = 0i64;
    let mut next = || {
        seq += 1;
        seq
    };
    // project-a task-one: completion with steering, look-before-leaping,
    // session-rotation and failover handovers, cost evidence, checkpoint and
    // restart recovery.
    project_events.push(created(next(), "project-a", "task-one", 100));
    project_events.push(status(next(), "project-a", "task-one", 101, "running"));
    project_events.push(event(
        next(),
        "project-a",
        "task-one",
        EventType::TaskSteered,
        json!({ "note": "secret steering note" }),
        102,
    ));
    project_events.push(event(
        next(),
        "project-a",
        "task-one",
        EventType::EffectUncertain,
        json!({ "idem_key": "k1", "effect_id": "e1" }),
        103,
    ));
    project_events.push(event(
        next(),
        "project-a",
        "task-one",
        EventType::EffectReconciled,
        json!({ "idem_key": "k1", "effect_id": "e1" }),
        104,
    ));
    project_events.push(event(
        next(),
        "project-a",
        "task-one",
        EventType::CheckpointSaved,
        json!({ "step": 1 }),
        105,
    ));
    project_events.push(event(
        next(),
        "project-a",
        "task-one",
        EventType::CostEvidenceRecorded,
        json!({ "cost_label": "measured", "cost_micros": 5 }),
        106,
    ));
    project_events.push(event(
        next(),
        "project-a",
        "task-one",
        EventType::TaskHandoverRecorded,
        json!({ "kind": "session_rotation" }),
        107,
    ));
    project_events.push(event(
        next(),
        "project-a",
        "task-one",
        EventType::TaskHandoverRecorded,
        json!({
            "kind": "failover",
            "source_provider": "p1",
            "source_model": "m1",
            "target_provider": "p2",
            "target_model": "m2",
        }),
        108,
    ));
    project_events.push(status(next(), "project-a", "task-one", 109, "completed"));

    // project-b: ten distinct verified completions in total (task-one plus
    // task-02..task-10); nine more completions on project-b, and three tasks
    // running at the same recorded instant for four-desks.
    for index in 2..=10 {
        let task = format!("task-{index:02}");
        let base = 200 + i64::from(index) * 10;
        project_events.push(created(next(), "project-b", &task, base));
        project_events.push(status(next(), "project-b", &task, base + 1, "running"));
        if index == 2 {
            project_events.push(event(
                next(),
                "project-b",
                &task,
                EventType::CostEvidenceRecorded,
                json!({ "cost_label": "provider_reported", "cost_micros": 1 }),
                base + 2,
            ));
        }
        project_events.push(status(next(), "project-b", &task, base + 3, "completed"));
    }
    // project-c: three leads plus one started subagent at t = 500.
    for task in ["lead-a", "lead-b", "lead-c"] {
        project_events.push(created(next(), "project-c", task, 490));
        project_events.push(status(next(), "project-c", task, 500, "running"));
    }
    project_events.push(status(next(), "project-c", "lead-a", 510, "completed"));

    let attempts = vec![
        AchievementAttemptFact {
            project_id: "project-a".to_string(),
            task_id: "task-one".to_string(),
            attempt_number: 1,
        },
        AchievementAttemptFact {
            project_id: "project-a".to_string(),
            task_id: "task-one".to_string(),
            attempt_number: 2,
        },
        AchievementAttemptFact {
            project_id: "project-a".to_string(),
            task_id: "task-one".to_string(),
            attempt_number: 3,
        },
    ];
    let slots = vec![
        OfficeSlotFact {
            task_id: "lead-a".to_string(),
            slot: "slot-active".to_string(),
            state: OfficeSlotState::Started,
            started_at: 500,
            finished_at: None,
            receipts: 0,
        },
        OfficeSlotFact {
            task_id: "task-one".to_string(),
            slot: "slot-verified".to_string(),
            state: OfficeSlotState::Verified,
            started_at: 104,
            finished_at: Some(105),
            receipts: 2,
        },
    ];
    let verified_receipts = vec![VerifiedReceiptFact {
        project_id: "project-a".to_string(),
        task_id: "task-one".to_string(),
        slot: "slot-verified".to_string(),
        criteria: 2,
    }];
    let emergency_actions = vec![
        EmergencyActionFact {
            action: "activated".to_string(),
            recorded_at: 150,
        },
        EmergencyActionFact {
            action: "released".to_string(),
            recorded_at: 160,
        },
    ];
    let app_events = vec![
        interaction(1, profile, OwnerInteraction::WorkspaceClosed, 90),
        interaction(2, profile, OwnerInteraction::WorkspaceOpened, 200),
        interaction(
            3,
            profile,
            OwnerInteraction::OpenFinishedTaskDetails {
                task_id: "task-one".to_string(),
            },
            205,
        ),
        interaction(
            4,
            profile,
            OwnerInteraction::InspectItem {
                target_kind: InspectTargetKind::Task,
                target_id: "task-one".to_string(),
            },
            206,
        ),
        interaction(
            5,
            profile,
            OwnerInteraction::InspectItem {
                target_kind: InspectTargetKind::Message,
                target_id: "message-1".to_string(),
            },
            207,
        ),
        interaction(
            6,
            profile,
            OwnerInteraction::InspectItem {
                target_kind: InspectTargetKind::Agent,
                target_id: "agent-1".to_string(),
            },
            208,
        ),
        interaction(
            7,
            profile,
            OwnerInteraction::InspectItem {
                target_kind: InspectTargetKind::Task,
                target_id: "task-02".to_string(),
            },
            209,
        ),
        interaction(
            8,
            profile,
            OwnerInteraction::InspectItem {
                target_kind: InspectTargetKind::Message,
                target_id: "message-2".to_string(),
            },
            210,
        ),
        interaction(
            9,
            profile,
            OwnerInteraction::OpenApprovalDetails {
                approval_id: "approval-1".to_string(),
            },
            211,
        ),
        interaction(
            10,
            profile,
            OwnerInteraction::ApprovalDecisionRecorded {
                approval_id: "approval-1".to_string(),
                decision: ApprovalDecision::Approved,
            },
            212,
        ),
        interaction(
            11,
            profile,
            OwnerInteraction::ReplayActivityStream {
                from_seq: 1,
                latest_seq: 5,
            },
            213,
        ),
        app_event(
            12,
            profile,
            EventType::RestartRecoveryRecorded,
            RestartRecoveryRecord {
                project_id: "project-a".to_string(),
                task_id: "task-one".to_string(),
            }
            .to_payload()
            .expect("payload"),
            106,
        ),
    ];
    AchievementFacts {
        project_events,
        attempts,
        slots,
        verified_receipts,
        emergency_actions,
        app_events,
    }
}

#[test]
fn reducer_unlocks_all_seventeen_goals_from_recorded_facts() {
    let profile = "owner-1";
    let evaluations =
        evaluate_achievement_facts(profile, &all_goals_facts(profile)).expect("evaluation");
    assert_eq!(evaluations.len(), 17);
    for (evaluation, goal) in evaluations.iter().zip(ACHIEVEMENT_GOALS.iter()) {
        assert_eq!(evaluation.goal_id, goal.id);
        assert!(evaluation.unlocked, "expected {} unlocked", goal.id);
    }
    let steady = &evaluations[1];
    assert_eq!(
        steady.progress,
        Some(AchievementProgress {
            current: 10,
            target: 10
        })
    );
    let four_desks = &evaluations[2];
    assert_eq!(
        four_desks.progress,
        Some(AchievementProgress {
            current: 4,
            target: 4
        })
    );
    for evaluation in evaluations.iter().skip(3) {
        assert!(evaluation.progress.is_none());
    }
    assert_eq!(ACHIEVEMENT_GOALS.len(), 17);
    assert_eq!(
        ACHIEVEMENT_GOALS
            .iter()
            .filter(|goal| goal.kind == AchievementKind::Hidden)
            .count(),
        6
    );
}

#[test]
fn reducer_does_not_unlock_from_activity_without_recorded_triggers() {
    let profile = "owner-1";
    let mut project_events = vec![
        created(1, "project-a", "task-1", 10),
        status(2, "project-a", "task-1", 11, "running"),
    ];
    // A steering event while not running never unlocks steering-wheel.
    project_events.push(status(3, "project-a", "task-1", 12, "waiting"));
    project_events.push(event(
        4,
        "project-a",
        "task-1",
        EventType::TaskSteered,
        json!({ "note": "not running" }),
        13,
    ));
    // Uncertain effect followed by a retry before reconciliation never
    // unlocks look-before-leaping.
    project_events.push(event(
        5,
        "project-a",
        "task-1",
        EventType::EffectUncertain,
        json!({ "idem_key": "k1", "effect_id": "e1" }),
        14,
    ));
    project_events.push(status(6, "project-a", "task-1", 15, "queued"));
    project_events.push(event(
        7,
        "project-a",
        "task-1",
        EventType::TaskStatusChanged,
        json!({ "from": "queued", "to": "retrying", "reason": "retry_scheduled" }),
        16,
    ));
    project_events.push(event(
        8,
        "project-a",
        "task-1",
        EventType::EffectReconciled,
        json!({ "idem_key": "k1", "effect_id": "e1" }),
        17,
    ));
    // Failover handover to the same route never unlocks another-road.
    project_events.push(event(
        9,
        "project-a",
        "task-1",
        EventType::TaskHandoverRecorded,
        json!({
            "kind": "failover",
            "source_provider": "p1",
            "source_model": "m1",
            "target_provider": "p1",
            "target_model": "m1",
        }),
        18,
    ));
    // Budget wait and budget exclusion block within-budget.
    project_events.push(event(
        10,
        "project-a",
        "task-1",
        EventType::CostEvidenceRecorded,
        json!({ "cost_label": "measured", "cost_micros": 3 }),
        19,
    ));
    project_events.push(event(
        11,
        "project-a",
        "task-1",
        EventType::FailoverDecisionRecorded,
        json!({ "exclusions": [{ "reason": "budget_insufficient" }] }),
        20,
    ));
    project_events.push(event(
        12,
        "project-a",
        "task-1",
        EventType::TaskStatusChanged,
        json!({ "from": "running", "to": "waiting_for_quota", "reason": "budget" }),
        21,
    ));
    // Failed completion never counts.
    project_events.push(status(13, "project-a", "task-1", 22, "failed"));
    let facts = AchievementFacts {
        project_events,
        attempts: vec![
            AchievementAttemptFact {
                project_id: "project-a".to_string(),
                task_id: "task-1".to_string(),
                attempt_number: 1,
            },
            AchievementAttemptFact {
                project_id: "project-a".to_string(),
                task_id: "task-1".to_string(),
                attempt_number: 2,
            },
        ],
        slots: vec![OfficeSlotFact {
            task_id: "task-1".to_string(),
            slot: "slot-1".to_string(),
            state: OfficeSlotState::Verified,
            started_at: 1,
            finished_at: Some(2),
            receipts: 0,
        }],
        verified_receipts: Vec::new(),
        emergency_actions: vec![EmergencyActionFact {
            action: "released".to_string(),
            recorded_at: 5,
        }],
        app_events: vec![
            interaction(
                1,
                profile,
                OwnerInteraction::InspectItem {
                    target_kind: InspectTargetKind::Task,
                    target_id: "a".to_string(),
                },
                30,
            ),
            interaction(
                2,
                profile,
                OwnerInteraction::InspectItem {
                    target_kind: InspectTargetKind::Task,
                    target_id: "a".to_string(),
                },
                31,
            ),
            interaction(
                3,
                profile,
                OwnerInteraction::InspectItem {
                    target_kind: InspectTargetKind::Task,
                    target_id: "b".to_string(),
                },
                32,
            ),
            interaction(
                4,
                profile,
                OwnerInteraction::InspectItem {
                    target_kind: InspectTargetKind::Task,
                    target_id: "c".to_string(),
                },
                33,
            ),
            interaction(
                5,
                profile,
                OwnerInteraction::InspectItem {
                    target_kind: InspectTargetKind::Task,
                    target_id: "d".to_string(),
                },
                34,
            ),
            interaction(
                6,
                profile,
                OwnerInteraction::ApprovalDecisionRecorded {
                    approval_id: "approval-1".to_string(),
                    decision: ApprovalDecision::Denied,
                },
                35,
            ),
            interaction(
                7,
                profile,
                OwnerInteraction::OpenApprovalDetails {
                    approval_id: "approval-1".to_string(),
                },
                36,
            ),
            interaction(8, profile, OwnerInteraction::WorkspaceClosed, 40),
        ],
    };
    let evaluations = evaluate_achievement_facts(profile, &facts).expect("evaluation");
    for evaluation in &evaluations {
        assert!(
            !evaluation.unlocked,
            "unexpected unlock {}",
            evaluation.goal_id
        );
    }
    let steady = &evaluations[1];
    assert_eq!(
        steady.progress,
        Some(AchievementProgress {
            current: 0,
            target: 10
        })
    );
    let four = &evaluations[2];
    assert_eq!(
        four.progress,
        Some(AchievementProgress {
            current: 1,
            target: 4
        })
    );
}

#[test]
fn night_shift_counts_same_second_closure_and_clean_recovery_needs_earlier_checkpoint() {
    let profile = "owner-1";
    let project_events = vec![
        created(1, "project-a", "task-1", 50),
        status(2, "project-a", "task-1", 51, "completed"),
    ];
    let app_events = vec![
        interaction(1, profile, OwnerInteraction::WorkspaceClosed, 51),
        app_event(
            2,
            profile,
            EventType::RestartRecoveryRecorded,
            RestartRecoveryRecord {
                project_id: "project-b".to_string(),
                task_id: "task-2".to_string(),
            }
            .to_payload()
            .expect("payload"),
            1,
        ),
    ];
    let facts = AchievementFacts {
        project_events: project_events.clone(),
        attempts: Vec::new(),
        slots: Vec::new(),
        verified_receipts: Vec::new(),
        emergency_actions: Vec::new(),
        app_events,
    };
    let evaluations = evaluate_achievement_facts(profile, &facts).expect("evaluation");
    let night_shift = evaluations
        .iter()
        .find(|evaluation| evaluation.goal_id == "night-shift")
        .expect("goal");
    assert!(night_shift.unlocked);
    let clean_recovery = evaluations
        .iter()
        .find(|evaluation| evaluation.goal_id == "clean-recovery")
        .expect("goal");
    assert!(!clean_recovery.unlocked);

    // A restart recovery recorded before any checkpoint does not qualify even
    // when the task later completes.
    let facts = AchievementFacts {
        project_events: vec![
            created(1, "project-a", "task-1", 50),
            status(2, "project-a", "task-1", 60, "completed"),
        ],
        attempts: Vec::new(),
        slots: Vec::new(),
        verified_receipts: Vec::new(),
        emergency_actions: Vec::new(),
        app_events: vec![
            app_event(
                1,
                profile,
                EventType::RestartRecoveryRecorded,
                RestartRecoveryRecord {
                    project_id: "project-a".to_string(),
                    task_id: "task-1".to_string(),
                }
                .to_payload()
                .expect("payload"),
                51,
            ),
            interaction(2, profile, OwnerInteraction::WorkspaceOpened, 52),
        ],
    };
    let evaluations = evaluate_achievement_facts(profile, &facts).expect("evaluation");
    let clean_recovery = evaluations
        .iter()
        .find(|evaluation| evaluation.goal_id == "clean-recovery")
        .expect("goal");
    assert!(!clean_recovery.unlocked);
    let night_shift = evaluations
        .iter()
        .find(|evaluation| evaluation.goal_id == "night-shift")
        .expect("goal");
    assert!(!night_shift.unlocked);
}

#[test]
fn page_masks_hidden_goals_until_unlock_and_keeps_unlock_timestamps() {
    let evaluations = ACHIEVEMENT_GOALS
        .iter()
        .map(|goal| GoalEvaluation {
            goal_id: goal.id.to_string(),
            unlocked: goal.id == "red-button",
            progress: None,
        })
        .collect::<Vec<_>>();
    let unlocks = vec![PersistedUnlock {
        goal_id: "red-button".to_string(),
        unlocked_at: 4242,
    }];
    let unlock_events = vec![(7i64, "red-button", 4242i64)];
    let page = assemble_achievement_page("owner-1", &evaluations, &unlocks, &unlock_events, 0)
        .expect("page");
    assert_eq!(page.total_count, 17);
    assert_eq!(page.unlocked_count, 1);
    assert_eq!(page.unseen_count, 1);
    let hidden: Vec<&AchievementGoalView> = page
        .goals
        .iter()
        .filter(|goal| goal.kind == AchievementKind::Hidden)
        .collect();
    assert_eq!(hidden.len(), 6);
    assert_eq!(hidden[0].slot, "hidden_1");
    assert_eq!(hidden[0].name, "???");
    assert_eq!(hidden[0].id, None);
    assert_eq!(hidden[0].progress, None);
    let red_button = page
        .goals
        .iter()
        .find(|goal| goal.id.as_deref() == Some("red-button"))
        .expect("unlocked hidden goal");
    assert!(red_button.unlocked);
    assert_eq!(red_button.name, "Red Button");
    assert_eq!(red_button.unlocked_at, Some(4242));
    assert_eq!(red_button.notice_seq, Some(7));

    let seen = assemble_achievement_page("owner-1", &evaluations, &unlocks, &unlock_events, 7)
        .expect("page");
    assert_eq!(seen.unseen_count, 0);

    // A persisted unlock without its matching app event fails closed.
    assert!(assemble_achievement_page("owner-1", &evaluations, &unlocks, &[], 0).is_err());
    assert!(
        assemble_achievement_page(
            "owner-1",
            &evaluations,
            &unlocks,
            &[(7, "red-button", 99)],
            0
        )
        .is_err()
    );
    assert!(
        assemble_achievement_page(
            "owner-1",
            &evaluations,
            &unlocks,
            &[(7, "red-button", 4242), (8, "red-button", 4242)],
            0
        )
        .is_err()
    );
}

#[test]
fn app_event_payloads_validate_exact_keys_and_bounds() {
    let interactions = vec![
        OwnerInteraction::WorkspaceClosed,
        OwnerInteraction::WorkspaceOpened,
        OwnerInteraction::OpenFinishedTaskDetails {
            task_id: "task-1".to_string(),
        },
        OwnerInteraction::InspectItem {
            target_kind: InspectTargetKind::Agent,
            target_id: "agent-1".to_string(),
        },
        OwnerInteraction::OpenApprovalDetails {
            approval_id: "approval-1".to_string(),
        },
        OwnerInteraction::ApprovalDecisionRecorded {
            approval_id: "approval-1".to_string(),
            decision: ApprovalDecision::Denied,
        },
        OwnerInteraction::ReplayActivityStream {
            from_seq: 2,
            latest_seq: 5,
        },
    ];
    for interaction in interactions {
        let payload = interaction.to_payload().expect("payload");
        assert_eq!(
            OwnerInteraction::from_payload(&payload).expect("parse"),
            interaction
        );
        let mut with_extra = payload.clone();
        with_extra
            .as_object_mut()
            .expect("object")
            .insert("extra".to_string(), json!("x"));
        assert_eq!(
            OwnerInteraction::from_payload(&with_extra),
            Err(ActivityError::new("activity_payload"))
        );
    }
    assert!(
        OwnerInteraction::ReplayActivityStream {
            from_seq: 5,
            latest_seq: 5
        }
        .to_payload()
        .is_err()
    );
    assert!(
        OwnerInteraction::InspectItem {
            target_kind: InspectTargetKind::Task,
            target_id: "bad token".to_string(),
        }
        .to_payload()
        .is_err()
    );
    let recovery = RestartRecoveryRecord {
        project_id: "project-a".to_string(),
        task_id: "task-1".to_string(),
    };
    let payload = recovery.to_payload().expect("payload");
    assert_eq!(
        RestartRecoveryRecord::from_payload(&payload).expect("parse"),
        recovery
    );
    let unlock = AchievementUnlockRecord {
        goal_id: "first-light",
        unlocked_at: 12,
    };
    let payload = unlock.to_payload();
    assert_eq!(
        AchievementUnlockRecord::from_payload(&payload).expect("parse"),
        unlock
    );
    assert!(
        AchievementUnlockRecord::from_payload(&json!({
            "goal_id": "invented-goal",
            "unlocked_at": 1
        }))
        .is_err()
    );
    // Profile app events only accept the three app event types.
    let record = app_event(1, "owner-1", EventType::TaskCreated, json!({}), 10);
    assert_eq!(
        validate_app_event_record(&record),
        Err(ActivityError::new("activity_payload"))
    );
    let record = app_event(
        2,
        "owner-1",
        EventType::AchievementUnlocked,
        json!({ "goal_id": "first-light", "unlocked_at": 5 }),
        10,
    );
    assert!(validate_app_event_record(&record).is_ok());
}

#[test]
fn four_desks_counts_same_second_lead_transition_settled_slots_and_ended_parent_slots() {
    let profile = "owner-1";
    // Four leads become working at the same second, the fourth immediately
    // records a waiting status in the same second; the working transition
    // moment still counts all four.
    let mut project_events = vec![
        created(1, "project-a", "t1", 5),
        created(2, "project-a", "t2", 5),
        created(3, "project-a", "t3", 5),
        created(4, "project-a", "t4", 5),
        status(5, "project-a", "t1", 10, "running"),
        status(6, "project-a", "t2", 10, "running"),
        status(7, "project-a", "t3", 10, "running"),
        status(8, "project-a", "t4", 10, "running"),
        status(9, "project-a", "t4", 10, "waiting"),
    ];
    let facts = AchievementFacts {
        project_events: std::mem::take(&mut project_events),
        attempts: Vec::new(),
        slots: Vec::new(),
        verified_receipts: Vec::new(),
        emergency_actions: Vec::new(),
        app_events: Vec::new(),
    };
    let evaluations = evaluate_achievement_facts(profile, &facts).expect("evaluation");
    let four = evaluations
        .iter()
        .find(|evaluation| evaluation.goal_id == "four-desks")
        .unwrap();
    assert!(four.unlocked);
    assert_eq!(four.progress.as_ref().unwrap().current, 4);

    // A settled slot counts over its recorded [started_at, finished_at)
    // interval while three leads are working.
    let facts = AchievementFacts {
        project_events: vec![
            created(1, "project-a", "t1", 5),
            created(2, "project-a", "t2", 5),
            created(3, "project-a", "t3", 5),
            status(4, "project-a", "t1", 10, "running"),
            status(5, "project-a", "t2", 10, "running"),
            status(6, "project-a", "t3", 10, "running"),
        ],
        attempts: Vec::new(),
        slots: vec![OfficeSlotFact {
            task_id: "t1".to_string(),
            slot: "settled".to_string(),
            state: OfficeSlotState::Verified,
            started_at: 8,
            finished_at: Some(12),
            receipts: 0,
        }],
        verified_receipts: Vec::new(),
        emergency_actions: Vec::new(),
        app_events: Vec::new(),
    };
    let evaluations = evaluate_achievement_facts(profile, &facts).expect("evaluation");
    assert!(
        evaluations
            .iter()
            .find(|evaluation| evaluation.goal_id == "four-desks")
            .unwrap()
            .unlocked
    );

    // A still-started slot under a terminal parent ends at the parent's
    // terminal timestamp and must not create a fourth worker later.
    let facts = AchievementFacts {
        project_events: vec![
            created(1, "project-a", "t1", 1),
            created(2, "project-a", "t2", 5),
            created(3, "project-a", "t3", 5),
            created(4, "project-a", "t4", 5),
            status(5, "project-a", "t2", 10, "running"),
            status(6, "project-a", "t3", 10, "running"),
            status(7, "project-a", "t1", 12, "completed"),
            status(8, "project-a", "t4", 15, "running"),
        ],
        attempts: Vec::new(),
        slots: vec![OfficeSlotFact {
            task_id: "t1".to_string(),
            slot: "open".to_string(),
            state: OfficeSlotState::Started,
            started_at: 8,
            finished_at: None,
            receipts: 0,
        }],
        verified_receipts: Vec::new(),
        emergency_actions: Vec::new(),
        app_events: Vec::new(),
    };
    let evaluations = evaluate_achievement_facts(profile, &facts).expect("evaluation");
    let four = evaluations
        .iter()
        .find(|evaluation| evaluation.goal_id == "four-desks")
        .unwrap();
    assert!(!four.unlocked);
    assert_eq!(four.progress.as_ref().unwrap().current, 3);
}

#[test]
fn look_before_leaping_checks_later_clean_pairs_and_fine_print_uses_total_order() {
    let profile = "owner-1";
    let project_events = vec![
        created(1, "project-a", "task-1", 10),
        status(2, "project-a", "task-1", 11, "running"),
        event(
            3,
            "project-a",
            "task-1",
            EventType::EffectUncertain,
            json!({ "idem_key": "k1" }),
            12,
        ),
        event(
            4,
            "project-a",
            "task-1",
            EventType::TaskStatusChanged,
            json!({ "from": "running", "to": "retrying", "reason": "retry_scheduled" }),
            13,
        ),
        event(
            5,
            "project-a",
            "task-1",
            EventType::EffectReconciled,
            json!({ "idem_key": "k1" }),
            14,
        ),
        event(
            6,
            "project-a",
            "task-1",
            EventType::EffectUncertain,
            json!({ "idem_key": "k1" }),
            15,
        ),
        event(
            7,
            "project-a",
            "task-1",
            EventType::EffectReconciled,
            json!({ "idem_key": "k1" }),
            16,
        ),
        status(8, "project-a", "task-1", 17, "completed"),
    ];
    // The decision app event has a lower sequence but a later recorded_at
    // than the approval-details interaction; the total order still sees the
    // details opened first.
    let app_events = vec![
        interaction(
            1,
            profile,
            OwnerInteraction::ApprovalDecisionRecorded {
                approval_id: "approval-1".to_string(),
                decision: ApprovalDecision::Approved,
            },
            200,
        ),
        interaction(
            2,
            profile,
            OwnerInteraction::OpenApprovalDetails {
                approval_id: "approval-1".to_string(),
            },
            100,
        ),
    ];
    let facts = AchievementFacts {
        project_events,
        attempts: Vec::new(),
        slots: Vec::new(),
        verified_receipts: Vec::new(),
        emergency_actions: Vec::new(),
        app_events,
    };
    let evaluations = evaluate_achievement_facts(profile, &facts).expect("evaluation");
    let look = evaluations
        .iter()
        .find(|evaluation| evaluation.goal_id == "look-before-leaping")
        .unwrap();
    assert!(look.unlocked);
    let fine_print = evaluations
        .iter()
        .find(|evaluation| evaluation.goal_id == "fine-print")
        .unwrap();
    assert!(fine_print.unlocked);
}

#[test]
fn reducer_fails_closed_on_malformed_recorded_facts() {
    let profile = "owner-1";
    let base = AchievementFacts {
        project_events: vec![
            created(1, "project-a", "task-1", 10),
            status(2, "project-a", "task-1", 11, "completed"),
        ],
        attempts: Vec::new(),
        slots: Vec::new(),
        verified_receipts: Vec::new(),
        emergency_actions: Vec::new(),
        app_events: Vec::new(),
    };
    // Unsorted project events fail closed instead of being reordered.
    let unsorted = AchievementFacts {
        project_events: vec![
            created(2, "project-a", "task-1", 11),
            created(1, "project-a", "task-1", 10),
        ],
        ..base.clone()
    };
    assert_eq!(
        evaluate_achievement_facts(profile, &unsorted),
        Err(ActivityError::new("activity_payload"))
    );
    // A failover handover route field must be a bounded token, not free text.
    let bad_route = AchievementFacts {
        project_events: vec![
            created(1, "project-a", "task-1", 10),
            event(
                2,
                "project-a",
                "task-1",
                EventType::TaskHandoverRecorded,
                json!({
                    "kind": "failover",
                    "source_provider": "free text provider",
                    "source_model": "m1",
                    "target_provider": "p2",
                    "target_model": "m2",
                }),
                11,
            ),
        ],
        ..base.clone()
    };
    assert_eq!(
        evaluate_achievement_facts(profile, &bad_route),
        Err(ActivityError::new("activity_payload"))
    );
    // A measured cost evidence event without cost_micros is malformed, as is
    // an unknown cost label.
    for payload in [
        json!({ "cost_label": "measured" }),
        json!({ "cost_label": "bogus", "cost_micros": 1 }),
    ] {
        let malformed_cost = AchievementFacts {
            project_events: vec![
                created(1, "project-a", "task-1", 10),
                event(
                    2,
                    "project-a",
                    "task-1",
                    EventType::CostEvidenceRecorded,
                    payload,
                    11,
                ),
            ],
            ..base.clone()
        };
        assert_eq!(
            evaluate_achievement_facts(profile, &malformed_cost),
            Err(ActivityError::new("activity_payload"))
        );
    }
}

#[test]
fn zero_length_assignment_does_not_occupy_a_seat_or_advance_ordinal() {
    let project = "project-a";
    let events = vec![
        created(1, project, "task-0", 5),
        status(2, project, "task-0", 5, "completed"),
        created(3, project, "task-1", 6),
    ];
    let tasks = vec![
        task_fact("task-0", TaskStatus::Completed),
        task_fact("task-1", TaskStatus::Queued),
    ];
    let projection = project_office(&OfficeProjectionInput {
        project_id: project.to_string(),
        events,
        tasks,
        slots: Vec::new(),
    })
    .expect("projection");
    assert_eq!(projection.workers.len(), 1);
    assert_eq!(projection.workers[0].worker_id, "lead:task-1");
    assert_eq!(projection.workers[0].seat.index, 0);
    assert_eq!(projection.workers[0].drink, OfficeDrink::Coffee);
    assert_eq!(projection.whiteboard.completed_task_ids, vec!["task-0"]);
}

#[test]
fn hidden_goals_stay_fully_masked_until_unlock() {
    let evaluations = ACHIEVEMENT_GOALS
        .iter()
        .map(|goal| GoalEvaluation {
            goal_id: goal.id.to_string(),
            unlocked: false,
            progress: None,
        })
        .collect::<Vec<_>>();
    let page = assemble_achievement_page("owner-1", &evaluations, &[], &[], 0).expect("page");
    let hidden: Vec<&AchievementGoalView> = page
        .goals
        .iter()
        .filter(|goal| goal.kind == AchievementKind::Hidden)
        .collect();
    assert_eq!(hidden.len(), 6);
    for (index, goal) in hidden.iter().enumerate() {
        assert_eq!(goal.slot, format!("hidden_{}", index + 1));
        assert_eq!(goal.id, None);
        assert_eq!(goal.name, "???");
        assert_eq!(goal.unlocked_at, None);
        assert_eq!(goal.progress, None);
        assert_eq!(goal.notice_seq, None);
    }
    // An unlock row naming an unknown goal and an unlock event without an
    // unlock row both fail closed.
    let unknown = vec![PersistedUnlock {
        goal_id: "invented-goal".to_string(),
        unlocked_at: 1,
    }];
    assert!(assemble_achievement_page("owner-1", &evaluations, &unknown, &[], 0).is_err());
    assert!(
        assemble_achievement_page("owner-1", &evaluations, &[], &[(1, "first-light", 5)], 0)
            .is_err()
    );
}
