use std::process::Command;

use serde_json::Value;

fn synapbench() -> Command {
    Command::new(env!("CARGO_BIN_EXE_synapbench"))
}

fn run_scenario(scenario: &str) -> Value {
    let output = synapbench()
        .args(["orchestrator-fixture", "--scenario", scenario])
        .output()
        .expect("run orchestrator fixture");
    assert!(
        output.status.success(),
        "scenario {scenario} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("fixture json")
}

#[test]
fn queue_and_lease_fixture_claims_fifo_and_fences_stale_workers() {
    let out = run_scenario("queue-leases");
    assert_eq!(out["claim_order"], serde_json::json!(["task-a", "task-b"]));
    assert_eq!(out["third_claim_none"], true);
    assert_eq!(out["first_epoch"], 1);
    assert_eq!(out["second_epoch"], 1);
    assert_eq!(
        out["heartbeat_expires_at"],
        out["expected_heartbeat_expires_at"]
    );
    assert_eq!(out["stale_owner"], "stale_lease");
    assert_eq!(out["wrong_epoch"], "stale_lease");
    assert_eq!(out["expired"], "lease_expired");
    assert_eq!(out["lease_not_found"], "lease_not_found");
    assert_eq!(out["lease_epoch_after_heartbeat"], 1);
    assert_eq!(out["contract_version"], 1);
}

#[test]
fn restart_fixture_recovers_single_effect_without_duplicate_dispatch() {
    let out = run_scenario("restart-no-duplicate");
    assert_eq!(out["crash_exit_code"], 86);
    assert_eq!(out["status_after_crash"], "running");
    assert_eq!(out["journal_after_crash"], "dispatched");
    assert_eq!(out["applied_after_crash"], 1);
    assert_eq!(out["recovery_blocked"], serde_json::json!([]));
    assert_eq!(out["recovery_terminal_skipped"], 0);
    assert_eq!(out["recovery_resumed"][0]["task_id"], "task-1");
    assert_eq!(
        out["recovery_resumed"][0]["reason"],
        "stale_lease_reclaimed"
    );
    assert_eq!(out["recovery_resumed"][0]["status"], "queued");
    assert_eq!(out["journal_after_recovery"], "reconciled");
    assert_eq!(out["recovery_dispatch_calls"], 0);
    assert_eq!(out["recovery_read_back_calls"], 1);
    assert_eq!(out["claim_owner"], "worker-2");
    assert_eq!(out["claim_epoch"], 2);
    assert_eq!(out["checkpoint_versions"], serde_json::json!([1, 2]));
    assert_eq!(out["final_status"], "completed");
    assert_eq!(out["final_attempt_ended"], true);
    assert_eq!(out["applied_final"], 1);
    assert_eq!(out["baseline_applied"], 1);
    assert_eq!(out["baseline_final_status"], "completed");
    assert_eq!(out["baseline_event_count"], 8);
    assert_eq!(
        out["event_labels"],
        serde_json::json!([
            "task_created",
            "task_status_changed:lease_acquired",
            "checkpoint_saved",
            "effect_prepared",
            "effect_dispatched",
            "task_status_changed:stale_lease_reclaimed",
            "effect_reconciled",
            "task_status_changed:lease_acquired",
            "checkpoint_saved",
            "task_status_changed:completed"
        ])
    );
}

#[test]
fn controls_fixture_resumes_only_eligible_work_and_keeps_evidence() {
    let out = run_scenario("controls-recovery");
    assert_eq!(
        out["recovery_resumed"],
        serde_json::json!([
            {
                "attempt": 1,
                "reason": "stale_lease_reclaimed",
                "status": "queued",
                "task_id": "stale-running"
            },
            {
                "attempt": 1,
                "reason": "queued",
                "status": "queued",
                "task_id": "eligible"
            },
            {
                "attempt": 1,
                "reason": "retry_due",
                "status": "retrying",
                "task_id": "retrying-due"
            }
        ])
    );
    assert_eq!(
        out["recovery_blocked"],
        serde_json::json!([
            {"reason": "lease_active", "status": "running", "task_id": "active-lease"},
            {"reason": "paused", "status": "paused", "task_id": "paused-task"},
            {"reason": "stopped", "status": "stopped", "task_id": "stopped-task"},
            {"reason": "blocked", "status": "blocked", "task_id": "blocked-task"},
            {"reason": "waiting_approval", "status": "waiting", "task_id": "waiting-task"},
            {"reason": "waiting_input", "status": "waiting", "task_id": "waiting-input"},
            {"reason": "waiting_credential", "status": "waiting", "task_id": "waiting-credential"},
            {"reason": "waiting_quota", "status": "waiting", "task_id": "waiting-quota"},
            {"reason": "waiting_budget", "status": "waiting", "task_id": "waiting-budget"},
            {"reason": "waiting_dependency", "status": "waiting", "task_id": "waiting-dependency"},
            {"reason": "waiting_resource", "status": "waiting", "task_id": "waiting-resource"},
            {"reason": "retry_not_due", "status": "retrying", "task_id": "retrying-not-due"}
        ])
    );
    assert_eq!(out["recovery_terminal_skipped"], 3);
    assert_eq!(out["pause_returned_step"], 1);
    assert_eq!(out["pause_returned_version"], 3);
    assert_eq!(out["pause_checkpoint_step"], 1);
    assert_eq!(out["pause_checkpoint_version"], 1);
    assert_eq!(out["restart_non_object"], "invalid_input");
    assert_eq!(out["pause_terminal_error"], "invalid_transition");
    assert_eq!(out["pause_terminal_checkpoint_absent"], true);
    assert_eq!(out["pause_terminal_version_unchanged"], true);
    assert_eq!(out["pause_terminal_events_unchanged"], true);
    assert_eq!(out["stop_blocked_error"], "invalid_transition");
    assert_eq!(out["stop_blocked_checkpoint_absent"], true);
    assert_eq!(out["stop_blocked_version_unchanged"], true);
    assert_eq!(out["stop_blocked_events_unchanged"], true);
    assert_eq!(out["paused_resume_status"], "queued");
    assert_eq!(
        out["stopped_resume_without_checkpoint"],
        "missing_checkpoint"
    );
    assert_eq!(out["stopped_resume_status"], "queued");
    assert_eq!(out["retry_status"], "queued");
    assert_eq!(out["retry_attempt"], 2);
    assert_eq!(out["retry_modes"], serde_json::json!(["initial", "retry"]));
    assert_eq!(out["retry_settings"], serde_json::json!({}));
    assert_eq!(out["retry_checkpoint_goal"], "failed evidence kept");
    assert_eq!(out["retry_journal_state"], "confirmed");
    assert_eq!(out["restart_unchanged"], "settings_unchanged");
    assert_eq!(out["restart_status"], "queued");
    assert_eq!(out["restart_attempt"], 2);
    assert_eq!(
        out["restart_modes"],
        serde_json::json!(["initial", "restart"])
    );
    assert_eq!(
        out["restart_settings"],
        serde_json::json!({"model": "fixture-b"})
    );
    assert_eq!(out["restart_checkpoint_goal"], "restart evidence kept");
    assert_eq!(out["next_claim"], "stale-running");
    assert_eq!(out["cancelled_status"], "cancelled");
    assert_eq!(out["blocked_status"], "blocked");
    assert_eq!(out["waiting_status"], "waiting");
}

#[test]
fn authority_fixture_blocks_ineligible_tasks_with_fixed_reasons() {
    let out = run_scenario("authority-blocks");
    assert_eq!(
        out["recovery_resumed"],
        serde_json::json!([
            {
                "attempt": 1,
                "reason": "queued",
                "status": "queued",
                "task_id": "clear"
            }
        ])
    );
    assert_eq!(
        out["recovery_blocked"],
        serde_json::json!([
            {"reason": "deadline_expired", "status": "blocked", "task_id": "block-deadline"},
            {"reason": "budget_exhausted", "status": "blocked", "task_id": "block-budget"},
            {"reason": "grant_revoked", "status": "blocked", "task_id": "block-grant"},
            {"reason": "approval_expired", "status": "blocked", "task_id": "block-approval"},
            {"reason": "credential_unavailable", "status": "blocked", "task_id": "block-credential"},
            {"reason": "provider_unavailable", "status": "blocked", "task_id": "block-provider"},
            {"reason": "dependency_unmet", "status": "blocked", "task_id": "block-dependency"},
            {"reason": "revalidation_missing", "status": "blocked", "task_id": "missing"}
        ])
    );
    assert_eq!(out["recovery_terminal_skipped"], 0);
    assert_eq!(out["statuses"]["clear"], "queued");
    assert_eq!(out["statuses"]["block-deadline"], "blocked");
    assert_eq!(out["statuses"]["missing"], "blocked");
    assert_eq!(out["wait_reasons"]["block-deadline"], "deadline_expired");
    assert_eq!(out["wait_reasons"]["block-budget"], "budget_exhausted");
    assert_eq!(out["wait_reasons"]["block-grant"], "grant_revoked");
    assert_eq!(out["wait_reasons"]["block-approval"], "approval_expired");
    assert_eq!(
        out["wait_reasons"]["block-credential"],
        "credential_unavailable"
    );
    assert_eq!(
        out["wait_reasons"]["block-provider"],
        "provider_unavailable"
    );
    assert_eq!(out["wait_reasons"]["block-dependency"], "dependency_unmet");
    assert_eq!(out["wait_reasons"]["missing"], "revalidation_missing");
    assert_eq!(out["claim"], "clear");
    assert_eq!(out["second_claim_none"], true);
}

#[test]
fn journal_fixture_never_replays_uncertain_effects_and_retries_same_key_when_not_applied() {
    let out = run_scenario("journal-recovery");

    let withheld = &out["withheld"];
    assert_eq!(
        withheld["blocked"],
        serde_json::json!([
            {"reason": "reconciliation_required", "status": "reconciling", "task_id": "task-1"}
        ])
    );
    assert_eq!(withheld["resumed"], serde_json::json!([]));
    assert_eq!(withheld["status"], "reconciling");
    assert_eq!(withheld["journal"], "uncertain");
    assert_eq!(withheld["recovery_dispatch_calls"], 0);
    assert_eq!(withheld["recovery_read_back_calls"], 1);
    assert_eq!(withheld["applied_count"], 1);
    assert_eq!(withheld["claim_after"], serde_json::Value::Null);
    assert_eq!(
        withheld["second_blocked"],
        serde_json::json!([
            {"reason": "reconciliation_required", "status": "reconciling", "task_id": "task-1"}
        ])
    );
    assert_eq!(withheld["second_status"], "reconciling");
    assert_eq!(withheld["second_journal"], "uncertain");
    assert_eq!(withheld["second_dispatch_calls"], 0);
    assert_eq!(withheld["second_read_back_calls"], 0);
    assert_eq!(withheld["second_applied_count"], 1);

    let ambiguous = &out["ambiguous"];
    assert_eq!(ambiguous["status"], "reconciling");
    assert_eq!(ambiguous["journal"], "uncertain");
    assert_eq!(ambiguous["recovery_dispatch_calls"], 0);
    assert_eq!(ambiguous["recovery_read_back_calls"], 1);
    assert_eq!(ambiguous["applied_count"], 1);
    assert_eq!(ambiguous["claim_after"], serde_json::Value::Null);
    assert_eq!(ambiguous["wait_reason"], "reconciliation_required");
    assert_eq!(ambiguous["next_eligible_at"], serde_json::Value::Null);
    assert_eq!(ambiguous["second_status"], "reconciling");
    assert_eq!(ambiguous["second_journal"], "uncertain");
    assert_eq!(ambiguous["second_dispatch_calls"], 0);
    assert_eq!(ambiguous["second_read_back_calls"], 0);
    assert_eq!(ambiguous["second_applied_count"], 1);
    assert_eq!(withheld["wait_reason"], "reconciliation_required");
    assert_eq!(withheld["next_eligible_at"], serde_json::Value::Null);

    let not_applied = &out["not-applied"];
    assert_eq!(
        not_applied["resumed"],
        serde_json::json!([
            {
                "attempt": 1,
                "reason": "queued",
                "status": "queued",
                "task_id": "task-1"
            }
        ])
    );
    assert_eq!(not_applied["blocked"], serde_json::json!([]));
    assert_eq!(not_applied["status"], "queued");
    assert_eq!(not_applied["journal"], "confirmed");
    assert_eq!(not_applied["recovery_dispatch_calls"], 1);
    assert_eq!(not_applied["recovery_read_back_calls"], 1);
    assert_eq!(not_applied["applied_count"], 1);
    assert_eq!(not_applied["claim_after"], "task-1");

    let queued_uncertain = &out["queued-uncertain"];
    assert_eq!(
        queued_uncertain["blocked"],
        serde_json::json!([
            {"reason": "reconciliation_required", "status": "reconciling", "task_id": "task-1"}
        ])
    );
    assert_eq!(queued_uncertain["status"], "reconciling");
    assert_eq!(queued_uncertain["journal"], "uncertain");
    assert_eq!(queued_uncertain["recovery_dispatch_calls"], 0);
    assert_eq!(queued_uncertain["recovery_read_back_calls"], 0);
    assert_eq!(queued_uncertain["claim_after"], serde_json::Value::Null);
    assert_eq!(queued_uncertain["wait_reason"], "reconciliation_required");
    assert_eq!(
        queued_uncertain["next_eligible_at"],
        serde_json::Value::Null
    );

    let paused_uncertain = &out["paused-uncertain"];
    assert_eq!(
        paused_uncertain["blocked"],
        serde_json::json!([
            {"reason": "reconciliation_required", "status": "reconciling", "task_id": "task-1"}
        ])
    );
    assert_eq!(paused_uncertain["status"], "reconciling");
    assert_eq!(paused_uncertain["journal"], "uncertain");
    assert_eq!(paused_uncertain["wait_reason"], "reconciliation_required");
    assert_eq!(paused_uncertain["recovery_dispatch_calls"], 0);
    assert_eq!(paused_uncertain["claim_after"], serde_json::Value::Null);
}
