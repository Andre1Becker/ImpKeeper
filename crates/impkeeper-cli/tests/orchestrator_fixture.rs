use std::process::Command;

use serde_json::Value;

fn impkeeper() -> Command {
    Command::new(env!("CARGO_BIN_EXE_impkeeper"))
}

#[test]
fn delegation_evidence_fixture_exports_only_durable_readback() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "delegation-evidence"])
        .output()
        .expect("run evidence fixture");
    let canary = b"fixture-worker-reference-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(
        out["root_receipts"],
        serde_json::json!([
            {"criterion_index": 0, "evidence_id": 41, "attempt": 1},
            {"criterion_index": 1, "evidence_id": 57, "attempt": 1}
        ])
    );
    assert_eq!(
        out["child_receipts"],
        serde_json::json!([
            {"criterion_index": 0, "evidence_id": 73, "attempt": 1}
        ])
    );
    assert_eq!(out["receipt_only_version_unchanged"], true);
    assert_eq!(out["project_refusal"], "project_mismatch");
    assert_eq!(
        out["checkpoint_slots"],
        serde_json::json!(["child", "root"])
    );
    assert_eq!(out["checkpoint_version"], 1);
    assert_eq!(out["checkpoint_matches_commit"], true);
    assert_eq!(out["latest_checkpoint_version"], 2);
    assert_eq!(out["latest_checkpoint_links"], 0);
}

#[test]
fn conflict_promotion_fixture_exports_durable_review_and_promotion() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "conflict-promotion"])
        .output()
        .expect("run conflict fixture");
    let canary = b"fixture-worker-reference-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["single_writer_conflict_free"], true);
    assert_eq!(out["conflict_state"], "open");
    assert_eq!(out["candidate_count"], 2);
    assert_eq!(
        out["registered_candidates"],
        serde_json::json!(["alpha", "beta"])
    );
    assert_eq!(out["base_unchanged_before_promotion"], true);
    assert_eq!(out["completion_refusal"], "conflict_review_required");
    assert_eq!(out["recovery_blocked"], "conflict_review_required");
    assert_eq!(out["lease_released"], true);
    assert_eq!(out["claim_while_open_none"], true);
    assert_eq!(out["rejections"]["missing_authority"], "authority_missing");
    assert_eq!(out["rejections"]["approval_pending"], "approval_pending");
    assert_eq!(out["rejections"]["approval_denied"], "approval_denied");
    assert_eq!(out["rejections"]["version_conflict"], "version_conflict");
    assert_eq!(out["rejections_left_no_effect"], true);
    assert_eq!(out["promoted"]["state"], "resolved");
    assert_eq!(out["promoted"]["promoted_candidate"], "alpha");
    assert_eq!(out["promoted"]["resolved_by"], "owner");
    assert_eq!(out["promoted"]["losing_retained"], true);
    assert_eq!(out["promoted"]["dispatch_calls"], 1);
    assert_eq!(out["promoted"]["read_back_calls"], 0);
    assert_eq!(out["promoted"]["base_matches_chosen"], true);
    assert_eq!(out["promoted"]["base_matches_loser"], false);
    assert_eq!(out["promoted"]["approval_still_approved"], true);
    assert_eq!(out["promoted"]["task_version_unchanged"], true);
    assert_eq!(out["promoted"]["journal_state"], "confirmed");
    assert_eq!(out["promoted"]["durable_resolved"], true);
    assert_eq!(out["discard"]["state"], "discarded");
    assert_eq!(out["discard"]["candidates_retained"], 2);
    assert_eq!(out["discard"]["promoted_candidate"], Value::Null);
    assert_eq!(out["discard"]["completion_status"], "completed");
    assert_eq!(out["canary_absent_from_storage_and_base"], true);
}

fn run_scenario(scenario: &str) -> Value {
    let output = impkeeper()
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
fn drift_stagnation_fixture_blocks_drift_and_escalates_stagnation() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "drift-stagnation"])
        .output()
        .expect("run drift fixture");
    let canary = b"fixture-drift-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["drift"]["in_scope_unchanged"], true);
    assert_eq!(out["drift"]["outcome"], "drift_detected");
    assert_eq!(
        out["drift"]["finding_kinds"],
        serde_json::json!(["write_scope", "non_goal"])
    );
    assert_eq!(out["drift"]["finding_count"], 2);
    assert_eq!(out["drift"]["status"], "blocked");
    assert_eq!(out["drift"]["wait_reason"], "drift_detected");
    assert_eq!(out["drift"]["lease_released"], true);
    assert_eq!(out["drift"]["single_event"], true);
    assert_eq!(out["drift"]["goal_events"], 1);
    assert_eq!(out["drift"]["redaction_label"], "drift_redaction");
    assert_eq!(
        out["drift"]["criterion_label"],
        "progress_criterion_unknown"
    );
    assert_eq!(
        out["drift"]["goal_redaction_label"],
        "goal_contract_redaction"
    );
    assert_eq!(out["drift"]["goal_window_label"], "goal_contract_window");
    assert_eq!(out["drift"]["duplicate_label"], "progress_report_exists");
    assert_eq!(out["stagnation"]["early_stops"], 0);
    assert_eq!(out["stagnation"]["first_window"], 3);
    assert_eq!(out["stagnation"]["blocked_reason"], "stagnation_detected");
    assert_eq!(
        out["stagnation"]["plain_resume"],
        "stagnation_strategy_required"
    );
    assert_eq!(out["stagnation"]["resumed_status"], "queued");
    assert_eq!(out["stagnation"]["window_after_stop_no_stop"], true);
    assert_eq!(out["stagnation"]["second_outcome"], "stagnation_escalated");
    assert_eq!(out["stagnation"]["paused_status"], "paused");
    assert_eq!(out["stagnation"]["paused_reason"], "stagnation_escalated");
    assert_eq!(
        out["stagnation"]["escalated_resume"],
        "stagnation_escalation_required"
    );
    assert_eq!(
        out["stagnation"]["escalated_retry"],
        "stagnation_escalation_required"
    );
    assert_eq!(out["stagnation"]["paused_claimable"], false);
    assert_eq!(out["stagnation"]["restart_status"], "queued");
    assert_eq!(out["stagnation"]["restart_attempt"], 2);
    assert_eq!(
        out["progress"]["made_progress"],
        serde_json::json!([true, false, false, true, false, false])
    );
    assert_eq!(out["progress"]["stop_seq"], 6);
    assert_eq!(out["recovery"]["drift_reason"], "drift_detected");
    assert_eq!(out["recovery"]["stagnant_reason"], "stagnation_escalated");
    assert_eq!(out["recovery"]["progress_reason"], "stagnation_detected");
    assert_eq!(out["recovery"]["unchanged"], true);
    assert_eq!(out["recovery"]["durable_stops"], 2);
    assert_eq!(out["canary_absent_from_storage"], true);
}

#[test]
fn loop_detection_fixture_blocks_with_bounded_evidence_and_escalates() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "loop-detection"])
        .output()
        .expect("run loop fixture");
    let canary = b"fixture-loop-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["failure"]["first_stop_none"], true);
    assert_eq!(out["failure"]["stop_trigger"], "repeated_failure");
    assert_eq!(out["failure"]["stop_ordinal"], 1);
    assert_eq!(out["failure"]["evidence_occurrences"], 2);
    assert_eq!(out["failure"]["evidence_seq"], serde_json::json!([1, 2]));
    assert_eq!(out["failure"]["evidence_steps"], serde_json::json!([1, 2]));
    assert_eq!(out["failure"]["blocked_status"], "blocked");
    assert_eq!(out["failure"]["blocked_reason"], "loop_detected");
    assert_eq!(out["failure"]["lease_released"], true);
    assert_eq!(out["failure"]["single_blocked_transition"], true);
    assert_eq!(out["failure"]["plain_resume"], "loop_strategy_required");
    assert_eq!(out["failure"]["resume_left_task_unchanged"], true);
    assert_eq!(out["failure"]["strategy_change_version"], 1);
    assert_eq!(out["failure"]["strategy_note_redacted"], true);
    assert_eq!(out["failure"]["resumed_status"], "queued");
    assert_eq!(out["failure"]["reclaimed_attempt"], 1);
    assert_eq!(out["failure"]["distinct_outcome_no_stop"], true);
    assert_eq!(out["failure"]["second_stop_ordinal"], 2);
    assert_eq!(out["failure"]["second_change_version"], 2);
    assert_eq!(
        out["failure"]["escalated_resume"],
        "loop_escalation_required"
    );
    assert_eq!(
        out["failure"]["escalated_retry"],
        "loop_escalation_required"
    );
    assert_eq!(out["failure"]["restart_status"], "queued");
    assert_eq!(out["failure"]["restart_attempt"], 2);
    assert_eq!(out["failure"]["fresh_attempt_no_stop"], true);
    assert_eq!(out["oscillation"]["stop_trigger"], "oscillation");
    assert_eq!(out["oscillation"]["evidence_count"], 2);
    assert_eq!(
        out["oscillation"]["fingerprints"],
        serde_json::json!(["ping", "pong"])
    );
    assert_eq!(out["oscillation"]["occurrences"], serde_json::json!([2, 2]));
    assert_eq!(out["oscillation"]["blocked_status"], "blocked");
    assert_eq!(out["oscillation"]["blocked_reason"], "loop_detected");
    assert_eq!(out["slow_healthy"]["no_stop_while_running"], true);
    assert_eq!(out["slow_healthy"]["still_running"], true);
    assert_eq!(out["slow_healthy"]["recovered"], true);
    assert_eq!(out["slow_healthy"]["claimable"], true);
    assert_eq!(out["slow_healthy"]["stops_empty"], true);
    assert_eq!(out["slow_healthy"]["outcomes"], 4);
    assert_eq!(out["durable"]["failure_stops"], 2);
    assert_eq!(out["durable"]["failure_outcomes"], 6);
    assert_eq!(
        out["durable"]["failure_evidence_occurrences"],
        serde_json::json!([2, 2])
    );
    assert_eq!(out["durable"]["oscillation_stops"], 1);
    assert_eq!(out["durable"]["oscillation_trigger"], "oscillation");
    assert_eq!(
        out["durable"]["oscillation_evidence_fingerprints"],
        serde_json::json!(["ping", "pong"])
    );
    assert_eq!(out["event_strategy_redacted"], true);
    assert_eq!(out["canary_absent_from_storage"], true);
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
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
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
            {"reason": "grant_missing", "status": "blocked", "task_id": "block-grant-missing"},
            {"reason": "grant_denied", "status": "blocked", "task_id": "block-grant-denied"},
            {"reason": "grant_consumed", "status": "blocked", "task_id": "block-grant-consumed"},
            {"reason": "grant_expired", "status": "blocked", "task_id": "block-grant-expired"},
            {"reason": "approval_expired", "status": "blocked", "task_id": "block-grant-approval"},
            {"reason": "approval_expired", "status": "blocked", "task_id": "block-approval"},
            {"reason": "approval_pending", "status": "blocked", "task_id": "block-approval-pending"},
            {"reason": "approval_expired", "status": "blocked", "task_id": "block-approval-pending-expired"},
            {"reason": "approval_denied", "status": "blocked", "task_id": "block-approval-denied"},
            {"reason": "approval_missing", "status": "blocked", "task_id": "block-approval-missing"},
            {"reason": "approval_denied", "status": "blocked", "task_id": "block-approval-scope"},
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
    assert_eq!(out["wait_reasons"]["block-grant-missing"], "grant_missing");
    assert_eq!(out["wait_reasons"]["block-grant-denied"], "grant_denied");
    assert_eq!(
        out["wait_reasons"]["block-grant-consumed"],
        "grant_consumed"
    );
    assert_eq!(out["wait_reasons"]["block-grant-expired"], "grant_expired");
    assert_eq!(
        out["wait_reasons"]["block-grant-approval"],
        "approval_expired"
    );
    assert_eq!(out["wait_reasons"]["block-approval"], "approval_expired");
    assert_eq!(
        out["wait_reasons"]["block-approval-pending"],
        "approval_pending"
    );
    assert_eq!(
        out["wait_reasons"]["block-approval-pending-expired"],
        "approval_expired"
    );
    assert_eq!(
        out["wait_reasons"]["block-approval-denied"],
        "approval_denied"
    );
    assert_eq!(
        out["wait_reasons"]["block-approval-missing"],
        "approval_missing"
    );
    assert_eq!(
        out["wait_reasons"]["block-approval-scope"],
        "approval_denied"
    );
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
    assert_eq!(out["clear_credential_state"], "Available");
    assert_eq!(out["missing_credential_state"], "Unavailable");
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

    let blocked_before_replay = &out["revalidation-before-replay"];
    assert_eq!(
        blocked_before_replay["blocked"],
        serde_json::json!([
            {"reason": "deadline_expired", "status": "blocked", "task_id": "task-1"}
        ])
    );
    assert_eq!(blocked_before_replay["status"], "blocked");
    assert_eq!(blocked_before_replay["wait_reason"], "deadline_expired");
    assert_eq!(blocked_before_replay["journal"], "dispatched");
    assert_eq!(blocked_before_replay["dispatch_calls"], 0);
    assert_eq!(blocked_before_replay["read_back_calls"], 0);
    assert_eq!(blocked_before_replay["recovery_dispatch_calls"], 0);
    assert_eq!(blocked_before_replay["recovery_read_back_calls"], 0);
    assert_eq!(blocked_before_replay["applied_count"], 0);
    assert_eq!(
        blocked_before_replay["claim_after"],
        serde_json::Value::Null
    );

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

#[test]
fn steering_invalidates_only_affected_steps_and_approvals() {
    let out = run_scenario("steering-invalidation");
    assert_eq!(out["record"]["version"], 1);
    assert_eq!(out["record"]["from_step"], 3);
    assert_eq!(out["record"]["invalidated_steps"], serde_json::json!([3]));
    assert_eq!(
        out["record"]["invalidated_approvals"],
        serde_json::json!(["approval-000002"])
    );
    assert_eq!(out["record"]["note"], "refocus step 3");
    assert_eq!(out["task_version"], 5);
    assert_eq!(out["steering_version"], 1);
    assert_eq!(out["steering_history_len"], 1);
    assert_eq!(out["checkpoint_versions"], serde_json::json!([1, 2, 3]));
    assert_eq!(out["checkpoint_steps"], serde_json::json!([1, 3, 5]));
    assert_eq!(out["latest_checkpoint_step"], 5);
    assert_eq!(out["approval_a_status"], "approved");
    assert_eq!(out["approval_b_status"], "invalidated");
    assert_eq!(out["approval_c_status"], "approved");
    assert_eq!(out["db_only_record_version"], 1);
    assert_eq!(out["db_only_status"], "blocked");
    assert_eq!(out["db_only_wait_reason"], "approval_invalidated");
    assert_eq!(out["steered_event_count"], 1);
    assert_eq!(out["step_below_from_step"], "invalid_steer");
    assert_eq!(out["duplicate_step"], "invalid_steer");
    assert_eq!(out["stale_steer"], "version_conflict");
    assert_eq!(
        out["recovery_blocked"],
        serde_json::json!([
            {"reason": "approval_invalidated", "status": "blocked", "task_id": "steer-target"},
            {"reason": "approval_invalidated", "status": "blocked", "task_id": "steer-db-only"}
        ])
    );
    assert_eq!(
        out["recovery_resumed"],
        serde_json::json!([
            {
                "attempt": 1,
                "reason": "queued",
                "status": "queued",
                "task_id": "unaffected"
            }
        ])
    );
    assert_eq!(out["steer_status"], "blocked");
    assert_eq!(out["steer_wait_reason"], "approval_invalidated");
    assert_eq!(out["unaffected_status"], "queued");
    assert_eq!(out["claim"], "unaffected");
}

#[test]
fn waiting_tasks_revalidate_against_wp02_authority_before_auto_resume() {
    let out = run_scenario("wait-revalidation");
    assert_eq!(
        out["first_resumed"],
        serde_json::json!([
            {
                "attempt": 1,
                "reason": "waiting_due",
                "status": "queued",
                "task_id": "wait-clear"
            }
        ])
    );
    assert_eq!(
        out["first_blocked"],
        serde_json::json!([
            {"reason": "waiting_not_due", "status": "waiting", "task_id": "wait-not-due"},
            {"reason": "waiting_input", "status": "waiting", "task_id": "wait-manual"},
            {"reason": "missing_checkpoint", "status": "blocked", "task_id": "wait-missing-checkpoint"},
            {"reason": "approval_expired", "status": "blocked", "task_id": "wait-approval-expired"},
            {"reason": "approval_pending", "status": "blocked", "task_id": "wait-approval-pending"},
            {"reason": "grant_revoked", "status": "blocked", "task_id": "wait-grant-revoked"},
            {"reason": "credential_unavailable", "status": "blocked", "task_id": "wait-credential-missing"},
            {"reason": "authority_missing", "status": "blocked", "task_id": "wait-authority-missing"},
            {"reason": "approval_missing", "status": "blocked", "task_id": "wait-approval-no-refs"},
            {"reason": "credential_unavailable", "status": "blocked", "task_id": "wait-credential-no-id"}
        ])
    );
    assert_eq!(out["first_statuses"]["wait-clear"], "queued");
    assert_eq!(out["first_statuses"]["wait-not-due"], "waiting");
    assert_eq!(out["first_statuses"]["wait-manual"], "waiting");
    assert_eq!(out["first_statuses"]["wait-approval-expired"], "blocked");
    assert_eq!(out["first_statuses"]["wait-grant-revoked"], "blocked");
    assert_eq!(
        out["second_resumed"],
        serde_json::json!([
            {
                "attempt": 1,
                "reason": "queued",
                "status": "queued",
                "task_id": "wait-clear"
            }
        ])
    );
    let second_blocked = out["second_blocked"].as_array().expect("blocked list");
    assert_eq!(second_blocked.len(), 11);
    let locked = second_blocked
        .iter()
        .find(|item| item["task_id"] == "wait-credential-locked")
        .expect("locked blocked entry");
    assert_eq!(locked["reason"], "credential_locked");
    assert_eq!(locked["status"], "blocked");
    let not_due = second_blocked
        .iter()
        .find(|item| item["task_id"] == "wait-not-due")
        .expect("not due entry");
    assert_eq!(not_due["reason"], "waiting_not_due");
    assert_eq!(out["wait_clear_status"], "queued");
    assert_eq!(out["wait_locked_status"], "blocked");
    assert_eq!(out["wait_locked_reason"], "credential_locked");
    assert_eq!(out["vault_locked"], true);
    assert_eq!(out["active_credential_state"], "Locked");
    assert_eq!(out["wait_no_context_status"], "blocked");
    assert_eq!(out["wait_no_context_reason"], "authority_missing");
    assert_eq!(
        out["without_authority_blocked"]
            .as_array()
            .expect("blocked")
            .iter()
            .find(|item| item["task_id"] == "wait-no-context")
            .expect("no context entry")["reason"],
        "authority_missing"
    );
    assert_eq!(out["claim"], "wait-clear");
    assert_eq!(out["second_claim_none"], true);
}

#[test]
fn delegation_reconciliation_fixture_lists_and_settles_interrupted_slots_explicitly() {
    let out = run_scenario("delegation-reconciliation");
    assert_eq!(out["active_interrupted_count"], 0);
    assert_eq!(out["live_reconcile"], "delegation_conflict");
    assert_eq!(
        out["interrupted_after_restart"],
        serde_json::json!([{
            "attempt": 1,
            "finished_at": null,
            "interrupted": true,
            "required": true,
            "slot": "active-required",
            "started_at": 1_767_225_600_i64,
            "state": "started",
            "task_id": "task-1"
        }])
    );
    assert_eq!(out["recovery_resumed"], serde_json::json!([]));
    assert_eq!(
        out["recovery_blocked"],
        serde_json::json!([{
            "reason": "delegation_interrupted_required",
            "status": "blocked",
            "task_id": "task-1"
        }])
    );
    assert_eq!(out["recovery_task_status"], "blocked");
    assert_eq!(
        out["recovery_wait_reason"],
        "delegation_interrupted_required"
    );
    assert_eq!(out["slot_state_after_recovery"], "started");
    assert_eq!(out["interrupted_after_recovery"], 1);
    assert_eq!(out["reconciled_state"], "verified");
    assert_eq!(out["reconciled_finished_at"], 1_767_225_631_i64);
    assert_eq!(out["interrupted_after_reconcile"], 0);
    assert_eq!(out["reconcile_changed_task"], false);
    assert_eq!(out["repeat_reconcile"], "delegation_conflict");
    assert_eq!(out["queued_after_reconcile"], "queued");
    assert_eq!(out["replacement_epoch"], 2);
    assert_eq!(out["replay_error"], "delegation_conflict");
    assert_eq!(out["new_slot_started"], true);
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
}

#[test]
fn delegation_join_fixture_blocks_required_and_isolates_optional_slots() {
    let out = run_scenario("delegation-join");
    let required = &out["required"];
    assert_eq!(required["recovery_resumed"], serde_json::json!([]));
    assert_eq!(
        required["recovery_blocked"],
        serde_json::json!([{
            "reason": "delegation_interrupted_required",
            "status": "blocked",
            "task_id": "task-1"
        }])
    );
    assert_eq!(required["task_status"], "blocked");
    assert_eq!(required["wait_reason"], "delegation_interrupted_required");
    assert_eq!(required["join"], "interrupted_required");
    assert_eq!(required["slot_state"], "started");
    assert_eq!(required["slot_interrupted"], true);
    assert_eq!(required["claim_after_block"], false);
    assert_eq!(required["completion_guard"], "delegation_join_blocked");
    assert_eq!(required["reconciled_state"], "required_failed");
    assert_eq!(required["reconcile_changed_task"], false);
    assert_eq!(required["retry_status"], "queued");
    assert_eq!(required["claim_after_retry"], false);
    assert_eq!(required["second_recovery_resumed"], serde_json::json!([]));
    assert_eq!(
        required["second_recovery_blocked"],
        serde_json::json!([{
            "reason": "delegation_required_failed",
            "status": "blocked",
            "task_id": "task-1"
        }])
    );
    assert_eq!(required["second_task_status"], "blocked");
    assert_eq!(required["second_wait_reason"], "delegation_required_failed");
    assert_eq!(required["claim_after_second_recovery"], false);

    let optional = &out["optional"];
    assert_eq!(
        optional["recovery_resumed"],
        serde_json::json!([{
            "attempt": 1,
            "reason": "stale_lease_reclaimed",
            "status": "queued",
            "task_id": "opt-task"
        }])
    );
    assert_eq!(optional["recovery_blocked"], serde_json::json!([]));
    assert_eq!(optional["slot_state_after_recovery"], "started");
    assert_eq!(optional["slot_interrupted_after_recovery"], true);
    assert_eq!(optional["replacement_claim"], "opt-task");
    assert_eq!(optional["replay_error"], "delegation_conflict");
    assert_eq!(optional["reconciled_state"], "optional_failed");
    assert_eq!(optional["reconcile_changed_task"], false);
    assert_eq!(optional["final_status"], "completed");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
}

#[test]
fn delegation_authority_fixture_blocks_denied_dispatch_without_slot_or_budget() {
    let out = run_scenario("delegation-authority");
    let denied = out["denied"].as_array().expect("denied cases");
    assert_eq!(denied.len(), 11);
    let mut labels = Vec::new();
    for entry in denied {
        let case = entry["case"].as_str().expect("case");
        assert_eq!(entry["label"], entry["expected"], "case {case}");
        assert_eq!(entry["dispatched"], 0, "case {case}");
        assert_eq!(entry["slot_created"], false, "case {case}");
        labels.push(entry["label"].as_str().expect("label").to_string());
    }
    for expected in [
        "grant_missing",
        "grant_denied",
        "grant_revoked",
        "grant_consumed",
        "grant_expired",
        "approval_pending",
        "approval_denied",
        "approval_invalidated",
        "credential_locked",
        "credential_unavailable",
        "authority_missing",
    ] {
        assert!(
            labels.iter().any(|label| label == expected),
            "missing {expected}"
        );
    }
    assert_eq!(out["host"]["status"], "blocked");
    assert_eq!(out["host"]["reason"], "authority_missing");
    assert_eq!(out["host"]["leased"], false);
    assert_eq!(out["clear"]["label"], "verified");
    assert_eq!(out["clear"]["dispatched"], 1);
    assert_eq!(out["clear"]["slot_state"], "verified");
    assert_eq!(out["slots"], serde_json::json!(["clear-slot"]));
    assert_eq!(out["approval_status"], "approved");
    assert_eq!(out["credential_state"], "available");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
}

#[test]
fn delegation_worker_limits_fixture_enforces_meter_budget_and_deadline() {
    let out = run_scenario("delegation-worker-limits");
    assert_eq!(out["charged"]["outcome"], "verified");
    assert_eq!(out["charged"]["dispatched"], 1);
    assert_eq!(out["charged"]["verified"], 1);
    assert_eq!(out["charged"]["charge"], "ok");
    assert_eq!(
        out["charged"]["remaining"],
        serde_json::json!({"tokens": 6, "micros_eur": 0, "seconds": 5})
    );
    assert_eq!(
        out["charged"]["spent"],
        serde_json::json!({"tokens": 4, "micros_eur": 0})
    );
    assert_eq!(out["charged"]["violation"], serde_json::Value::Null);

    assert_eq!(out["over_budget"]["outcome"], "required_failed");
    assert_eq!(out["over_budget"]["dispatched"], 1);
    assert_eq!(out["over_budget"]["verified"], 0);
    assert_eq!(out["over_budget"]["first"], "Budget");
    assert_eq!(out["over_budget"]["second"], "Budget");
    assert_eq!(
        out["over_budget"]["remaining"],
        serde_json::json!({"tokens": 5, "micros_eur": 3, "seconds": 5})
    );
    assert_eq!(
        out["over_budget"]["spent"],
        serde_json::json!({"tokens": 0, "micros_eur": 0})
    );
    assert_eq!(out["over_budget"]["violation"], "Budget");

    assert_eq!(out["cost_over_budget"]["outcome"], "required_failed");
    assert_eq!(out["cost_over_budget"]["dispatched"], 1);
    assert_eq!(out["cost_over_budget"]["verified"], 0);
    assert_eq!(out["cost_over_budget"]["first"], "Budget");
    assert_eq!(
        out["cost_over_budget"]["remaining"],
        serde_json::json!({"tokens": 5, "micros_eur": 3, "seconds": 5})
    );
    assert_eq!(
        out["cost_over_budget"]["spent"],
        serde_json::json!({"tokens": 0, "micros_eur": 0})
    );
    assert_eq!(out["cost_over_budget"]["violation"], "Budget");

    assert_eq!(out["deadline"]["outcome"], "required_failed");
    assert_eq!(out["deadline"]["dispatched"], 1);
    assert_eq!(out["deadline"]["verified"], 0);
    assert_eq!(out["deadline"]["charge_first"], "ok");
    assert_eq!(out["deadline"]["check"], "Deadline");
    assert_eq!(out["deadline"]["charge"], "Deadline");
    assert_eq!(out["deadline"]["nested"], "Deadline");
    assert_eq!(
        out["deadline"]["remaining"],
        serde_json::json!({"tokens": 4, "micros_eur": 0, "seconds": 0})
    );
    assert_eq!(
        out["deadline"]["spent"],
        serde_json::json!({"tokens": 1, "micros_eur": 0})
    );
    assert_eq!(out["deadline"]["violation"], "Deadline");

    assert_eq!(out["late_success"]["outcome"], "required_failed");
    assert_eq!(out["late_success"]["dispatched"], 1);
    assert_eq!(out["late_success"]["verified"], 0);
    assert_eq!(out["late_success"]["violation"], serde_json::Value::Null);
    assert_eq!(
        out["late_success"]["remaining"],
        serde_json::json!({"tokens": 5, "micros_eur": 0, "seconds": 0})
    );

    assert_eq!(out["deadline_precedence"]["outcome"], "required_failed");
    assert_eq!(out["deadline_precedence"]["dispatched"], 1);
    assert_eq!(out["deadline_precedence"]["verified"], 0);
    assert_eq!(out["deadline_precedence"]["charge"], "Deadline");
    assert_eq!(
        out["deadline_precedence"]["remaining"],
        serde_json::json!({"tokens": 5, "micros_eur": 0, "seconds": 0})
    );
    assert_eq!(
        out["deadline_precedence"]["spent"],
        serde_json::json!({"tokens": 0, "micros_eur": 0})
    );
    assert_eq!(out["deadline_precedence"]["violation"], "Deadline");

    assert_eq!(out["nested"]["outcome"], "verified");
    assert_eq!(out["nested"]["verified"], 1);
    assert_eq!(out["nested"]["charge"], "ok");
    assert_eq!(out["nested"]["budget_refusal"], "Budget");
    assert_eq!(out["nested"]["deadline_refusal"], "Deadline");
    assert_eq!(out["nested"]["nested_outcome"], "verified");
    assert_eq!(out["nested"]["nested_dispatched"], 1);
    assert_eq!(
        out["nested"]["nested_remaining"],
        serde_json::json!({"tokens": 0, "micros_eur": 0, "seconds": 5})
    );
    assert_eq!(out["nested"]["after_exhaustion_refusal"], "Budget");
    assert_eq!(
        out["nested"]["remaining"],
        serde_json::json!({"tokens": 0, "micros_eur": 5, "seconds": 10})
    );
    assert_eq!(
        out["nested"]["spent"],
        serde_json::json!({"tokens": 6, "micros_eur": 0})
    );
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
}

#[test]
fn delegation_nesting_fixture_persists_children_and_contains_optional_root_failure() {
    let out = run_scenario("delegation-nesting");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(out["tree"]["outcome"], "verified");
    assert_eq!(out["tree"]["verified_child"], 1);
    assert_eq!(out["tree"]["verified_root"], 1);
    assert_eq!(out["tree"]["depth_label"], "admission:Depth");
    assert_eq!(out["tree"]["grandchild_absent"], true);
    assert_eq!(out["tree"]["budget_label"], "admission:Budget");
    assert_eq!(out["tree"]["budget_remaining"], 30);
    assert_eq!(out["tree"]["over_budget_absent"], true);
    assert_eq!(out["tree"]["child_remaining"], 20);
    assert_eq!(out["authority"]["root_outcome"], "verified");
    assert_eq!(out["authority"]["label"], "authority:authority_missing");
    assert_eq!(out["authority"]["dispatched"], 0);
    assert_eq!(out["authority"]["slot_absent"], true);
    assert_eq!(out["authority"]["remaining"], 10);
    assert_eq!(out["containment"]["outcome"], "optional_failed");
    assert_eq!(out["containment"]["verified"], 0);
    assert_eq!(out["containment"]["root_state"], "optional_failed");
    assert_eq!(out["containment"]["child_state"], "required_failed");
    assert_eq!(out["containment"]["join"], "clear");
    assert_eq!(out["containment"]["finish_status"], "completed");
    let slots = out["slots"].as_array().expect("slots");
    let lookup = |name: &str| {
        slots
            .iter()
            .find(|slot| slot["slot"] == name)
            .unwrap_or_else(|| panic!("missing slot {name}"))
    };
    assert_eq!(lookup("tree-root")["parent_slot"], Value::Null);
    assert_eq!(lookup("tree-root")["depth"], 1);
    assert_eq!(lookup("tree-child")["parent_slot"], "tree-root");
    assert_eq!(lookup("tree-child")["depth"], 2);
    assert_eq!(lookup("tree-child")["state"], "verified");
    assert_eq!(lookup("contained-child")["state"], "required_failed");
}

#[test]
fn triggers_scheduler_fixture_proves_explicit_activation_and_guards() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "triggers-scheduler"])
        .output()
        .expect("run triggers fixture");
    let canary = b"fixture-trigger-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["initial_state"], "disabled");
    assert_eq!(out["initial_version"], 1);
    assert_eq!(out["tick_while_disabled_before"], 0);
    assert_eq!(out["tick_while_disabled_after"], 0);
    assert_eq!(out["tasks_while_disabled"], 0);
    assert_eq!(out["stale_activate"], "version_conflict");
    assert_eq!(out["bad_actor"], "trigger_actor");
    assert_eq!(out["activated_state"], "enabled");
    assert_eq!(out["activated_version"], 2);
    assert_eq!(out["dry_run_outcome"], "would_fire");
    assert_eq!(out["dry_run_version_unchanged"], true);
    assert_eq!(out["dry_run_tasks"], 0);
    assert_eq!(out["fired_outcome"], "fired");
    assert_eq!(out["fired_slot_matches"], true);
    assert_eq!(out["task_id_matches"], true);
    assert_eq!(out["task_status"], "queued");
    assert_eq!(out["task_attempt"], 1);
    assert_eq!(out["task_wait_reason"], Value::Null);
    assert_eq!(out["duplicate_tick"], 0);
    assert_eq!(out["history_len"], 1);
    assert_eq!(out["dry_run_after"], "no_due");
    assert_eq!(out["task_lease_absent"], true);
    assert_eq!(out["approvals_unchanged"], true);
    assert_eq!(out["grants_unchanged"], true);
    assert_eq!(out["spring_gap_outcome"], "skipped_nonexistent_time");
    assert_eq!(out["spring_gap_slot"], serde_json::json!(1_774_747_800));
    assert_eq!(out["spring_gap_task_none"], true);
    assert_eq!(out["spring_next_outcome"], "fired");
    assert_eq!(out["spring_next_has_task"], true);
    assert_eq!(out["fold_tick_before_empty"], true);
    assert_eq!(out["fold_outcome"], "fired");
    assert_eq!(out["fold_slot_matches"], true);
    assert_eq!(out["fold_later_empty"], true);
    assert_eq!(out["fold_history_len"], 1);
    assert_eq!(out["missed"]["skip_outcome"], "skipped_missed");
    assert_eq!(out["missed"]["skip_task_none"], true);
    assert_eq!(out["missed"]["coalesce_outcome"], "fired_coalesced");
    assert_eq!(out["missed"]["coalesce_task_some"], true);
    assert_eq!(out["missed"]["tasks"], 1);
    assert_eq!(out["guards"]["window_outcome"], "skipped_outside_window");
    assert_eq!(out["guards"]["deadline_outcome"], "skipped_deadline_passed");
    assert_eq!(out["guards"]["budget_first_outcome"], "fired");
    assert_eq!(out["guards"]["budget_first_debit"], 1);
    assert_eq!(out["guards"]["budget_second_outcome"], "refused_budget");
    assert_eq!(out["guards"]["budget_second_debit"], 0);
    assert_eq!(out["guards"]["budget_second_task_none"], true);
    assert_eq!(out["guards"]["cancelled_no_fire"], true);
    assert_eq!(out["guards"]["cancelled_plan"], "cancelled");
    assert_eq!(out["template_redacted"], true);
    assert_eq!(out["event_canary_absent"], true);
    assert_eq!(out["canary_absent_from_storage"], true);
}

#[test]
fn emergency_stop_fixture_proves_containment_restart_and_selective_release() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "emergency-stop"])
        .output()
        .expect("run emergency-stop fixture");
    let canary = b"fixture-emergency-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["activation_active"], true);
    assert_eq!(out["activation_version"], 1);
    assert_eq!(out["stop_epoch"], 1);
    assert_eq!(out["all_interrupted"], true);
    assert_eq!(out["uncertain_flag"], true);
    assert_eq!(out["released_none"], true);
    assert_eq!(out["halted_trigger_disabled"], true);
    assert_eq!(out["halted_trigger_version"], 3);
    assert_eq!(out["halted_triggers_len"], 1);
    assert_eq!(out["uncertain_effects_len"], 1);
    assert_eq!(out["grant_revoked"], true);
    assert_eq!(out["history_after_activate"], 1);
    assert_eq!(out["claim_active"], "emergency_stop_active");
    assert_eq!(out["recovery_active_blocked"], true);
    assert_eq!(out["tick_active"], "emergency_stop_active");
    assert_eq!(out["resume_active"], "emergency_stop_active");
    assert_eq!(out["retry_active"], "emergency_stop_active");
    assert_eq!(out["delegation_active"], "emergency_stop_active");
    assert_eq!(out["confirm_active"], "emergency_stop_active");
    assert_eq!(out["recover_task_active"], "emergency_stop_active");
    assert_eq!(out["unchanged_while_active"], true);
    assert_eq!(out["reopen_active"], true);
    assert_eq!(out["reopen_version"], 1);
    assert_eq!(out["reopen_claim"], "emergency_stop_active");
    assert_eq!(out["reopen_recovery_blocked"], true);
    assert_eq!(out["reopen_tick"], "emergency_stop_active");
    assert_eq!(out["reopen_unchanged"], true);
    assert_eq!(out["stale_release"], "emergency_stop_version_conflict");
    assert_eq!(out["actor_release"], "emergency_stop_actor");
    assert_eq!(out["ineligible_release"], "emergency_stop_task_ineligible");
    assert_eq!(
        out["duplicate_release"],
        "emergency_stop_selection_duplicate"
    );
    assert_eq!(out["released_stop_inactive"], true);
    assert_eq!(out["released_version"], 2);
    assert_eq!(out["task_a_released"], true);
    assert_eq!(out["task_b_not_released"], true);
    assert_eq!(out["history_len"], 2);
    assert_eq!(out["selective_resume"], true);
    assert_eq!(out["task_b_blocked"], true);
    assert_eq!(out["tick_after_release"], 0);
    assert_eq!(out["trigger_state_after_release"], "disabled");
    assert_eq!(out["claim_a"], "task-a");
    assert_eq!(out["claim_after_a"], Value::Null);
    assert_eq!(out["retried_b_status"], "retrying");
    assert_eq!(out["claim_b"], "task-b");
    assert_eq!(out["claim_after_b"], Value::Null);
    assert_eq!(out["second_release"], "emergency_stop_not_active");
    assert_eq!(out["template_redacted"], true);
    assert_eq!(out["canary_absent_from_storage"], true);
    assert_eq!(out["receiver_dispatch_calls"], 0);
    assert_eq!(out["receiver_read_back_calls"], 0);
}

#[test]
fn session_handover_fixture_proves_provider_neutral_continuation() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "session-handover"])
        .output()
        .expect("run session-handover fixture");
    let canary = b"fixture-handover-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["session_handover_contract_version"],
        impkeeper_core::SESSION_HANDOVER_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["target_capacity"], 8_192);
    assert_eq!(out["tiny_capacity"], 8);
    assert!(
        out["protected_context_floor"].as_u64().expect("floor") > 8,
        "protected floor must exceed tiny capacity"
    );
    assert_eq!(out["rejections"]["stale_version"], "version_conflict");
    assert_eq!(out["rejections"]["bad_actor"], "handover_actor");
    assert_eq!(out["rejections"]["bad_kind"], "handover_kind");
    assert_eq!(out["rejections"]["bad_route"], "handover_route");
    assert_eq!(out["rejections"]["bad_session"], "handover_session");
    assert_eq!(out["rejections"]["unchanged_route"], "handover_unchanged");
    assert_eq!(
        out["rejections"]["missing_checkpoint"],
        "handover_checkpoint_missing"
    );
    assert_eq!(
        out["rejections"]["missing_context"],
        "handover_context_missing"
    );
    assert_eq!(out["rejections"]["cross_project"], "project_mismatch");
    assert_eq!(
        out["rejections"]["context_too_small"],
        "handover_context_too_small"
    );
    assert_eq!(out["rejections"]["bad_note"], "handover_note");
    assert_eq!(out["rejections_left_no_effect"], true);
    assert_eq!(out["handover_seq"], 1);
    assert_eq!(out["handover_kind"], "provider_change");
    assert_eq!(
        out["source_route"],
        serde_json::json!(["openai", "source-model"])
    );
    assert_eq!(
        out["target_route"],
        serde_json::json!(["anthropic", "target-model"])
    );
    assert_eq!(out["note_redacted"], true);
    assert_eq!(out["attempt_count"], 2);
    assert_eq!(
        out["attempt_modes"],
        serde_json::json!(["initial", "handover"])
    );
    assert_eq!(out["old_attempt_closed"], true);
    assert_eq!(out["new_attempt_handover_seq"], 1);
    assert_eq!(
        out["new_attempt_settings"],
        serde_json::json!({"handover_seq": 1, "checkpoint_version": 2, "context_version": 1})
    );
    assert_eq!(out["new_task_status"], "queued");
    assert_eq!(out["prior_evidence_preserved"], true);
    assert_eq!(out["pending_approval_preserved"], true);
    assert_eq!(out["context_exact_readback"], true);
    assert_eq!(out["loss_note_present"], true);
    assert_eq!(out["durable_after_reopen"], true);
    assert_eq!(out["pending_blocks_recovery"], true);
    assert_eq!(out["pending_recovery_receiver_zero"], true);
    assert_eq!(out["recovery_resumed"], true);
    assert_eq!(out["recovery_dispatch_calls"], 0);
    assert_eq!(out["recovery_read_back_calls"], 1);
    assert_eq!(out["confirmed_effect_not_repeated"], true);
    assert_eq!(out["approval_after"], "approved");
    assert_eq!(out["claim_attempt_mode"], "handover");
    assert_eq!(out["claim_attempt_handover_seq"], 1);
    assert_eq!(out["handover_event_count"], 1);
    assert_eq!(out["provider_native_fields_absent"], true);
    assert_eq!(out["revoked_grant_block"], "grant_revoked");
    assert_eq!(out["canary_absent_from_storage"], true);
    assert_eq!(out["post_handover_event_count"], 2);
}

#[test]
fn eta_values_fixture_proves_source_labelled_values() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "eta-values"])
        .output()
        .expect("run eta-values fixture");
    let canary = b"fixture-eta-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["eta_contract_version"],
        impkeeper_core::ETA_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(
        out["source_labels"],
        serde_json::json!(["deadline", "historical", "agent estimate", "unknown"])
    );
    assert_eq!(out["unknown_without_basis"], true);
    assert_eq!(out["deadline_source"], "deadline");
    assert_eq!(out["deadline_estimated_at"], 1_767_225_600 + 7200);
    assert_eq!(out["deadline_rounded_estimated_at"], 1_767_225_600 + 7200);
    assert_eq!(out["deadline_remaining_seconds"], 7200);
    assert_eq!(out["deadline_latest_at"], 1_767_225_600 + 7200);
    assert_eq!(out["deadline_coarse_stage"], "under_4_hours");
    assert_eq!(out["deadline_event_count"], 1);
    assert_eq!(out["deadline_event_payload"]["source"], "deadline");
    assert_eq!(
        out["deadline_event_payload"]["rounded_estimated_at"],
        1_767_225_600 + 7200
    );
    assert_eq!(out["rejections"]["invalid_bound"], "eta_bound");
    assert_eq!(out["rejections"]["invalid_scope"], "eta_scope");
    assert_eq!(out["rejections"]["invalid_slot"], "eta_slot_missing");
    assert_eq!(out["rejections"]["estimate_zero"], "invalid_checkpoint");
    assert_eq!(out["rejections"]["estimate_model"], "invalid_checkpoint");
    assert_eq!(
        out["rejections"]["estimate_redactor"],
        "eta_estimate_redaction"
    );
    assert_eq!(out["hint_primary_stays_deadline"], true);
    assert_eq!(out["hint_seconds"], 1800);
    assert_eq!(out["hint_model"], "fixture-model");
    assert_eq!(out["hint_attempt"], 1);
    assert_eq!(out["free_text_hint_absent"], true);
    assert_eq!(out["budget_stable_while_active"], true);
    assert_eq!(out["paused_unknown"], true);
    assert_eq!(out["budget_excludes_wait"], true);
    assert_eq!(
        out["budget_resumed_estimated_at"],
        1_767_225_600 + 1600 + 3000
    );
    assert_eq!(out["wait_quota_unknown"], true);
    assert_eq!(out["quota_reset_separate"], true);
    assert_eq!(out["slot_source"], "deadline");
    assert_eq!(out["slot_estimated_at"], 1_767_225_600 + 1800);
    assert_eq!(out["task_combines_slot"], true);
    assert_eq!(out["slot_settled_unknown"], true);
    assert_eq!(out["unrelated_event_no_recompute"], true);
    assert_eq!(out["eta_changed_no_authority"], true);
    assert_eq!(out["ordering_unchanged"], true);
    assert_eq!(out["reopen_equal"], true);
    assert_eq!(out["replay_eta_event"], true);
    assert_eq!(out["canary_absent_from_storage"], true);
}

#[test]
fn quota_failover_fixture_proves_ledger_wait_decisions_and_breakers() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "quota-failover"])
        .output()
        .expect("run quota-failover fixture");
    let canary = b"fixture-quota-canary-wp06";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["quota_failover_contract_version"],
        impkeeper_core::QUOTA_FAILOVER_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["snapshot_seq"], 1);
    assert_eq!(out["snapshot_roundtrip"], true);
    assert_eq!(out["snapshot_reset_reported"], true);
    assert_eq!(
        out["snapshot_errors"]["unknown_with_values"],
        "quota_snapshot"
    );
    assert_eq!(out["snapshot_errors"]["unknown_with_reset"], "quota_reset");
    assert_eq!(
        out["snapshot_errors"]["reported_missing_used"],
        "quota_snapshot"
    );
    assert_eq!(out["snapshot_errors"]["reported_past_reset"], "quota_reset");
    assert_eq!(out["r1_reserved"], true);
    assert_eq!(out["r2_refusal"], "quota_exceeded");
    assert_eq!(out["refused_leaves_no_rows"], true);
    assert_eq!(out["settle_refund"], true);
    assert_eq!(out["r2_reserved_after_refund"], true);
    assert_eq!(out["r2_overage_refusal"], "quota_exceeded");
    assert_eq!(out["r2_still_reserved"], true);
    assert_eq!(out["release_debits_nothing"], true);
    assert_eq!(out["r3_released"], true);
    assert_eq!(out["duplicate_reservation"], "quota_duplicate_reservation");
    assert_eq!(out["actual_mismatch"], "quota_actual_mismatch");
    assert_eq!(out["release_settled"], "quota_reservation_state");
    assert_eq!(out["missing_limit"], "quota_limit_missing");
    assert_eq!(out["unknown_limit"], "quota_limit_unknown");
    assert_eq!(out["bundle_refusal"], "quota_exceeded");
    assert_eq!(out["bundle_atomic"], true);
    assert_eq!(
        out["race_outcomes"],
        serde_json::json!(["ok", "quota_exceeded"])
    );
    assert_eq!(out["race_exactly_one"], true);
    let stages = out["threshold_stages"].as_array().expect("stages");
    assert_eq!(stages.len(), 5);
    for stage in stages {
        assert_eq!(stage["interrupt"], false);
    }
    assert_eq!(stages[0]["stage"], "normal");
    assert_eq!(stages[1]["stage"], "prepare_alternatives");
    assert_eq!(stages[2]["stage"], "prepare_checkpoint");
    assert_eq!(stages[3]["stage"], "move_new_work");
    assert_eq!(stages[4]["stage"], "exhausted");
    assert_eq!(out["unknown_quota_never_invents"], true);
    assert_eq!(out["known_wait"]["source"], "reported_reset");
    assert_eq!(out["known_wait"]["delay_seconds"], 1800);
    assert_eq!(out["backoff_wait"]["deterministic"], true);
    assert_eq!(out["backoff_wait"]["source"], "backoff_jitter");
    assert_eq!(out["backoff_wait"]["attempts_exhausted"], true);
    assert_eq!(out["backoff_wait"]["exhausted_next"], Value::Null);
    assert_eq!(out["backoff_wait"]["zero_limit_rejected"], true);
    assert_eq!(out["wait_recorded"]["recorded"], true);
    assert_eq!(out["wait_recorded"]["eta_suppressed"], true);
    assert_eq!(out["wait_recorded"]["lease_released"], true);
    assert_eq!(out["wait_recorded"]["event_ok"], true);
    assert_eq!(out["wait_recorded"]["persisted"], true);
    assert_eq!(
        out["wait_recorded"]["resume_before_due"],
        "quota_wait_not_due"
    );
    assert_eq!(out["wait_recorded"]["version_unchanged"], true);
    assert_eq!(out["wait_recorded"]["resume_after_due"], true);
    assert_eq!(out["wait_recorded"]["reclaim_same_task"], true);
    assert_eq!(out["backoff_wait_recorded"], true);
    assert_eq!(out["backoff_resume_early"], "quota_wait_not_due");
    assert_eq!(out["backoff_resume_ok"], true);
    assert_eq!(out["backoff_reclaim_same"], true);
    assert_eq!(out["manual_status"], true);
    assert_eq!(out["manual_resume_ok"], true);
    assert_eq!(out["wait_errors"]["wrong_reason"], "quota_wait_reason");
    assert_eq!(out["wait_errors"]["wrong_source"], "quota_wait_source");
    assert_eq!(out["wait_errors"]["manual_with_time"], "quota_wait_time");
    assert_eq!(out["wait_errors"]["reported_reset_past"], "quota_wait_time");
    assert_eq!(
        out["wait_errors"]["backoff_beyond_limit"],
        "quota_wait_time"
    );
    assert_eq!(out["decision_recorded"], true);
    assert_eq!(out["decision_list_ok"], true);
    assert_eq!(out["decision_event_ok"], true);
    assert_eq!(
        out["failover_errors"]["billed_without_authorization"],
        "failover_billing"
    );
    assert_eq!(
        out["failover_errors"]["one_sided_selection"],
        "failover_selection"
    );
    assert_eq!(
        out["failover_errors"]["effort_without_selection"],
        "failover_selection"
    );
    assert_eq!(
        out["failover_errors"]["bad_exclusion_reason"],
        "failover_exclusion"
    );
    assert_eq!(out["failover_errors"]["empty_note"], "failover_note");
    assert_eq!(
        out["failover_errors"]["canary_selection_redaction"],
        "failover_redaction"
    );
    assert_eq!(out["failover_errors"]["missing_task"], "task_not_found");
    assert_eq!(out["decision_leaves_task"], true);
    assert_eq!(out["breaker"]["opened"], true);
    assert_eq!(out["breaker"]["open_unchanged"], true);
    assert_eq!(out["breaker"]["half_open"], true);
    assert_eq!(out["breaker"]["half_open_failure_reopens"], true);
    assert_eq!(out["breaker"]["closed_after_success"], true);
    assert_eq!(out["breaker"]["records"], 1);
    assert_eq!(out["route_selected"], "anthropic");
    assert_eq!(out["route_exclusion_ok"], true);
    assert_eq!(out["paid_fallback_off"], true);
    assert_eq!(out["economy_ok"], true);
    assert_eq!(out["mode_resolution_ok"], true);
    assert_eq!(out["canary_absent"], true);
}

#[test]
fn quota_failover_integration_fixture_proves_gates_failover_and_resume() {
    let output = impkeeper()
        .args([
            "orchestrator-fixture",
            "--scenario",
            "quota-failover-integration",
        ])
        .output()
        .expect("run quota-failover-integration fixture");
    let canary = b"fixture-failover-canary-wp06";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["quota_failover_contract_version"],
        impkeeper_core::QUOTA_FAILOVER_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["gate_admitted"], true);
    assert_eq!(out["gate_settled"], true);
    assert_eq!(out["gate_over"], "quota_exceeded");
    assert_eq!(out["gate_checkpoint_required"], "missing_checkpoint");
    assert_eq!(out["gate_threshold_ok"], true);
    assert_eq!(out["gate_moved"], "new_work_moved");
    assert_eq!(out["gate_authority"], "grant_revoked");
    assert_eq!(out["gate_no_partial"], true);
    assert_eq!(out["wait_persisted"], true);
    assert_eq!(out["wait_lease_released"], true);
    assert_eq!(out["early_resume"], "quota_wait_not_due");
    assert_eq!(out["resume_blocked"], "grant_revoked");
    assert_eq!(out["resume_kept_waiting"], true);
    assert_eq!(out["wait_resumed"], true);
    assert_eq!(out["failover_selected"], true);
    assert_eq!(out["failover_handover"], true);
    assert_eq!(out["references_only"], true);
    assert_eq!(out["failover_canary_absent"], true);
    assert_eq!(out["blocked_label"], "grant_revoked");
    assert_eq!(out["blocked_no_partial"], true);
}

#[test]
fn route_scope_policy_fixture_proves_scopes_consent_and_approval() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "route-scope-policy"])
        .output()
        .expect("run route-scope-policy fixture");
    let canary = b"fixture-route-scope-canary-wp06";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["quota_failover_contract_version"],
        impkeeper_core::QUOTA_FAILOVER_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["narrowing_ok"], true);
    assert_eq!(out["selection_ok"], true);
    assert_eq!(out["consent_exclusion_ok"], true);
    assert_eq!(out["provider_exclusion_ok"], true);
    assert_eq!(out["local_only_ok"], true);
    assert_eq!(out["explanation_ok"], true);
    assert_eq!(out["note_redacted"], true);
    assert_eq!(out["event_ok"], true);
    assert_eq!(out["task_version_unchanged"], true);
    assert_eq!(out["pin_refused"], true);
    assert_eq!(out["pin_approved"], true);
    assert_eq!(out["gate_refused"], "no_eligible_route");
    assert_eq!(out["gate_no_reservation"], true);
    assert_eq!(out["gate_admitted"], true);
    assert_eq!(out["canary_absent"], true);
}

#[test]
fn health_clock_gates_fixture_proves_faults_health_and_clock_gates() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "health-clock-gates"])
        .output()
        .expect("run health-clock-gates fixture");
    let canary = b"fixture-health-clock-canary-wp06";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["quota_failover_contract_version"],
        impkeeper_core::QUOTA_FAILOVER_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["fault_recorded"], true);
    assert_eq!(out["fault_blocked"], true);
    assert_eq!(out["fault_corrected"], true);
    assert_eq!(out["gate_admitted"], true);
    assert_eq!(out["default_passive"], true);
    assert_eq!(out["probe_ok"], true);
    assert_eq!(out["probe_fault"], true);
    assert_eq!(out["budget_ok"], true);
    assert_eq!(out["note_fail_closed"], true);
    assert_eq!(out["dst_ok"], true);
    assert_eq!(out["backward_ok"], true);
    assert_eq!(out["canary_absent"], true);
}

#[test]
fn cost_evidence_fixture_proves_labelled_evidence_and_aggregate() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "cost-evidence"])
        .output()
        .expect("run cost-evidence fixture");
    let canary = b"fixture-cost-evidence-canary-wp06";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["quota_failover_contract_version"],
        impkeeper_core::QUOTA_FAILOVER_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    for key in [
        "labels_ok",
        "calculated_ok",
        "unknown_ok",
        "summary_ok",
        "listing_ok",
        "event_ok",
        "task_unchanged",
        "note_refused",
        "unknown_refused",
        "limit_refused",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn trace_usage_fixture_proves_linked_trace_usage_report_and_redaction() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "trace-usage"])
        .output()
        .expect("run trace-usage fixture");
    let canary = b"fixture-trace-usage-canary-wp10";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(out["telemetry_contract_version"], 8);
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["trace_entries"], 30);
    for key in [
        "trace_ok",
        "report_ok",
        "bounded_ok",
        "canary_absent",
        "no_bodies_ok",
        "redaction_ok",
        "refusals_ok",
        "read_only_ok",
        "retention_ok",
        "retention_policy_ok",
        "deletion_audit_ok",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn trace_evidence_fixture_proves_missing_evidence_retries_and_label_separation() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "trace-evidence"])
        .output()
        .expect("run trace-evidence fixture");
    let canary = b"fixture-trace-evidence-canary-wp10";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(out["telemetry_contract_version"], 8);
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    for key in [
        "trace_ok",
        "evidence_ok",
        "retry_ok",
        "labels_ok",
        "read_only_ok",
        "isolation_ok",
        "refusal_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn context_engine_fixture_proves_filters_artifacts_rotation_and_local_only() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "context-engine"])
        .output()
        .expect("run context-engine fixture");
    let canary = b"fixture-context-engine-canary-wp07";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["context_engine_contract_version"],
        impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["filter_count"], 14);
    for key in [
        "filter_registry_ok",
        "filter_ok",
        "unknown_ok",
        "artifact_roundtrip_ok",
        "expiry_ok",
        "field_ok",
        "identity_refused",
        "oversize_refused",
        "limit_refused",
        "pressure_ok",
        "compression_rotation_ok",
        "manual_rotation_ok",
        "event_ok",
        "local_only_ok",
        "benchmark_ok",
        "task_unchanged",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn context_continuation_fixture_proves_combined_handover_and_continuation() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "context-continuation"])
        .output()
        .expect("run context-continuation fixture");
    let canary = b"fixture-context-continuation-canary-wp07";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["context_engine_contract_version"],
        impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    for key in [
        "entries_ok",
        "rotation_ok",
        "handover_ok",
        "reference_settings_ok",
        "events_ok",
        "authority_refused",
        "rotation_reason_refused",
        "floor_refused",
        "floor_ok",
        "no_partial_write",
        "continuation_ok",
        "missing_cache_ok",
        "capacity_refused",
        "route_refused",
        "missing_handover_refused",
        "loss_notes_ok",
        "state_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn context_profiles_compression_fixture_proves_evaluation_local_only_and_profiles() {
    let output = impkeeper()
        .args([
            "orchestrator-fixture",
            "--scenario",
            "context-profiles-compression",
        ])
        .output()
        .expect("run context-profiles-compression fixture");
    let canary = b"fixture-context-profiles-canary-wp07";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["context_engine_contract_version"],
        impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["profile_count"], 10);
    for key in [
        "evaluation_ok",
        "insufficient_benefit_ok",
        "local_only_ok",
        "profile_blocked_ok",
        "route_unauthorized_ok",
        "sensitivity_blocked_ok",
        "bounds_ok",
        "input_refused",
        "profile_names_ok",
        "weakening_refused",
        "no_write_ok",
        "profiles_ok",
        "custom_invariant_refused",
        "settings_refused",
        "scope_refused",
        "task_refused",
        "identity_refused",
        "redaction_refused",
        "task_unchanged",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn context_cache_inspector_fixture_proves_ordering_inspector_and_manual_rotation() {
    let output = impkeeper()
        .args([
            "orchestrator-fixture",
            "--scenario",
            "context-cache-inspector",
        ])
        .output()
        .expect("run context-cache-inspector fixture");
    let canary = b"fixture-context-inspector-canary-wp07";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["context_engine_contract_version"],
        impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["section_count"], 6);
    assert_eq!(out["observation_count"], 2);
    for key in [
        "ordering_ok",
        "section_bounds_refused",
        "reuse_ok",
        "measurement_ok",
        "observation_ok",
        "redaction_refused",
        "inspector_ok",
        "inspector_refused",
        "manual_rotation_ok",
        "read_only_ok",
        "task_unchanged",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn context_benchmark_fixture_proves_five_configurations_and_honest_labels() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "context-benchmark"])
        .output()
        .expect("run context-benchmark fixture");
    let canary = b"fixture-context-benchmark-canary-wp07";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["context_engine_contract_version"],
        impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["fixture_count"], 12);
    assert_eq!(out["configuration_count"], 5);
    assert_eq!(out["row_count"], 60);
    for key in [
        "deterministic_ok",
        "configurations_ok",
        "labels_ok",
        "evidence_ok",
        "filtering_ok",
        "retrieval_ok",
        "compression_ok",
        "adaptive_ok",
        "local_only_ok",
        "lost_information_ok",
        "savings_refused",
        "input_refused",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn knowledge_index_fixture_proves_isolation_invalidation_and_redaction() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "knowledge-index"])
        .output()
        .expect("run knowledge-index fixture");
    let canary = b"fixture-knowledge-canary-wp08";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["knowledge_contract_version"],
        impkeeper_core::KNOWLEDGE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["file_count"], 10);
    assert_eq!(out["exclusion_count"], 6);
    assert_eq!(out["entry_count"], 25);
    assert_eq!(out["symbol_count"], 15);
    for key in [
        "index_ok",
        "redaction_ok",
        "search_ok",
        "symbol_ok",
        "isolation_ok",
        "layers_ok",
        "flags_ok",
        "preference_ok",
        "invalidation_ok",
        "rebuild_ok",
        "deletion_ok",
        "semantic_ok",
        "local_only_ok",
        "read_only_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
    assert!(out["flag_count"].as_u64().is_some_and(|count| count >= 5));
}

#[test]
fn knowledge_branches_fixture_proves_scopes_rebuild_and_semantic_boundary() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "knowledge-branches"])
        .output()
        .expect("run knowledge-branches fixture");
    let canary = b"fixture-knowledge-canary-wp08";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["knowledge_contract_version"],
        impkeeper_core::KNOWLEDGE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["scope_count"], 2);
    for key in [
        "scopes_ok",
        "freshness_ok",
        "search_scope_ok",
        "semantic_ok",
        "rebuild_ok",
        "prune_ok",
        "isolation_ok",
        "contradiction_ok",
        "read_only_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
    assert!(out["flag_count"].as_u64().is_some_and(|count| count >= 2));
}

#[test]
fn knowledge_lifecycle_fixture_proves_memory_lifecycle_and_reviews() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "knowledge-lifecycle"])
        .output()
        .expect("run knowledge-lifecycle fixture");
    let canary = b"fixture-knowledge-canary-wp08";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["knowledge_contract_version"],
        impkeeper_core::KNOWLEDGE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["preference_count"], 5);
    assert_eq!(out["promotion_count"], 2);
    assert_eq!(out["review_count"], 4);
    assert!(out["flag_count"].as_u64().is_some_and(|count| count >= 6));
    for key in [
        "memory_kinds_ok",
        "preference_capture_ok",
        "promotion_ok",
        "sensitive_review_ok",
        "quarantine_review_ok",
        "flags_ok",
        "read_only_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn knowledge_retention_fixture_proves_retention_export_and_boundary() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "knowledge-retention"])
        .output()
        .expect("run knowledge-retention fixture");
    let canary = b"fixture-knowledge-canary-wp08";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["knowledge_contract_version"],
        impkeeper_core::KNOWLEDGE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["exported_count"], 5);
    assert_eq!(out["excluded_expired_count"], 1);
    assert_eq!(out["excluded_sensitive_count"], 1);
    assert_eq!(out["excluded_restricted_count"], 1);
    assert_eq!(out["aggregate_total_records"], 6);
    assert_eq!(out["aggregate_included_count"], 2);
    assert_eq!(out["aggregate_excluded_count"], 2);
    assert_eq!(out["purged_records"], 6);
    assert_eq!(out["deleted_records"], 1);
    for key in [
        "opt_out_ok",
        "export_ok",
        "consent_ok",
        "aggregate_ok",
        "retention_ok",
        "project_deletion_ok",
        "read_only_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn knowledge_telemetry_fixture_proves_boundary_telemetry_and_gates() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "knowledge-telemetry"])
        .output()
        .expect("run knowledge-telemetry fixture");
    let canary = b"fixture-knowledge-canary-wp08";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["knowledge_contract_version"],
        impkeeper_core::KNOWLEDGE_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["index_entry_count"], 4);
    assert_eq!(out["pre_prune_index_observations"], 2);
    assert_eq!(out["pre_prune_retrieval_observations"], 3);
    assert_eq!(out["removed_index_telemetry"], 2);
    assert_eq!(out["removed_retrieval_telemetry"], 3);
    assert_eq!(out["post_prune_index_observations"], 1);
    assert_eq!(out["deleted_index_telemetry"], 1);
    assert_eq!(out["deleted_retrieval_telemetry"], 1);
    for key in [
        "recording_ok",
        "listing_ok",
        "summary_ok",
        "prune_ok",
        "project_deletion_ok",
        "semantic_status_ok",
        "cross_project_ok",
        "fuzz_ok",
        "read_only_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn extension_registry_fixture_proves_install_scope_and_isolation_gates() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "extension-registry"])
        .output()
        .expect("run extension-registry fixture");
    let canary = b"ALPHA-EXT-CANARY-0001";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["extension_contract_version"],
        impkeeper_core::EXTENSION_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["installed_count"], 3);
    assert_eq!(out["type_count"], 15);
    assert_eq!(out["activatable_type_count"], 1);
    assert_eq!(out["exposure_token_basis"], "estimate_bytes_div_4");
    assert!(out["exposure_estimated_tokens"].as_u64().unwrap() > 0);
    assert_eq!(out["removed_alpha_installs"], 2);
    assert!(out["removed_alpha_audit_rows"].as_u64().unwrap() >= 10);
    for key in [
        "install_ok",
        "integrity_ok",
        "review_activation_ok",
        "lazy_before_ok",
        "lazy_after_ok",
        "sentinel_untouched",
        "scope_ok",
        "revocation_ok",
        "global_ok",
        "isolation_ok",
        "deletion_ok",
        "core_unchanged_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn extension_fixtures_on_disk_match_embedded_snapshots_and_stay_synthetic() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/extensions");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .expect("fixtures/extensions")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "advisory_alpha.json",
            "agent_template_alpha.json",
            "compatibility_hermes.json",
            "hook_alpha.json",
            "local_skill",
            "lockfile_alpha.json",
            "lockfile_pinned_third_party.json",
            "mcp_alpha.json",
            "provenance_local.json",
            "registry_entry_alpha.json",
            "revocation_alpha.json",
            "sdk_descriptor_protocol.json",
            "skill_alpha.json",
            "skill_alpha_next.json",
            "skill_beta.json",
            "skill_global.json",
            "tool_alpha_linter.json",
            "tool_alpha_worker.json",
            "workflow_alpha.json",
            "workflow_sub_alpha.json"
        ]
    );
    for (name, embedded) in [
        (
            "lockfile_alpha.json",
            include_str!("../../../fixtures/extensions/lockfile_alpha.json"),
        ),
        (
            "lockfile_pinned_third_party.json",
            include_str!("../../../fixtures/extensions/lockfile_pinned_third_party.json"),
        ),
        (
            "skill_alpha.json",
            include_str!("../../../fixtures/extensions/skill_alpha.json"),
        ),
        (
            "skill_alpha_next.json",
            include_str!("../../../fixtures/extensions/skill_alpha_next.json"),
        ),
        (
            "skill_beta.json",
            include_str!("../../../fixtures/extensions/skill_beta.json"),
        ),
        (
            "skill_global.json",
            include_str!("../../../fixtures/extensions/skill_global.json"),
        ),
        (
            "mcp_alpha.json",
            include_str!("../../../fixtures/extensions/mcp_alpha.json"),
        ),
        (
            "tool_alpha_linter.json",
            include_str!("../../../fixtures/extensions/tool_alpha_linter.json"),
        ),
        (
            "tool_alpha_worker.json",
            include_str!("../../../fixtures/extensions/tool_alpha_worker.json"),
        ),
        (
            "hook_alpha.json",
            include_str!("../../../fixtures/extensions/hook_alpha.json"),
        ),
        (
            "agent_template_alpha.json",
            include_str!("../../../fixtures/extensions/agent_template_alpha.json"),
        ),
        (
            "workflow_alpha.json",
            include_str!("../../../fixtures/extensions/workflow_alpha.json"),
        ),
        (
            "workflow_sub_alpha.json",
            include_str!("../../../fixtures/extensions/workflow_sub_alpha.json"),
        ),
        (
            "compatibility_hermes.json",
            include_str!("../../../fixtures/extensions/compatibility_hermes.json"),
        ),
        (
            "provenance_local.json",
            include_str!("../../../fixtures/extensions/provenance_local.json"),
        ),
        (
            "advisory_alpha.json",
            include_str!("../../../fixtures/extensions/advisory_alpha.json"),
        ),
        (
            "revocation_alpha.json",
            include_str!("../../../fixtures/extensions/revocation_alpha.json"),
        ),
        (
            "registry_entry_alpha.json",
            include_str!("../../../fixtures/extensions/registry_entry_alpha.json"),
        ),
        (
            "sdk_descriptor_protocol.json",
            include_str!("../../../fixtures/extensions/sdk_descriptor_protocol.json"),
        ),
    ] {
        let on_disk = std::fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(
            on_disk, embedded,
            "fixture {name} drifted from the embedded snapshot"
        );
    }
    for name in names {
        let text = if name == "local_skill" {
            // The only directory fixture: a package for the operator commands.
            [
                "manifest.json",
                "package/SKILL.md",
                "package/references/style.md",
                "package/scripts/collect.sh",
            ]
            .map(|file| std::fs::read_to_string(dir.join(&name).join(file)).unwrap())
            .concat()
        } else {
            std::fs::read_to_string(dir.join(&name)).unwrap()
        };
        let lowered = text.to_ascii_lowercase();
        for forbidden in ["token=", "api_key=", "password=", "secret="] {
            assert!(!lowered.contains(forbidden), "{name} contains {forbidden}");
        }
        let test_digest = "a".repeat(64);
        match name.as_str() {
            // Installed end to end by `tests/extension_command.rs`.
            "local_skill" => {}
            "lockfile_alpha.json" | "lockfile_pinned_third_party.json" => {
                impkeeper_orchestrator::parse_lockfile(&text)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            "compatibility_hermes.json" => {
                impkeeper_orchestrator::parse_compatibility_assessment(
                    &text.replace("__INSTALL_DIGEST__", &test_digest),
                )
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            "provenance_local.json" => {
                impkeeper_orchestrator::parse_provenance(
                    &text.replace("__INSTALL_DIGEST__", &test_digest),
                    None,
                )
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            "advisory_alpha.json" | "revocation_alpha.json" => {
                impkeeper_orchestrator::parse_advisory(&text)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            "registry_entry_alpha.json" => {
                impkeeper_orchestrator::parse_registry_entry(&text)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            "sdk_descriptor_protocol.json" => {
                impkeeper_orchestrator::parse_sdk_descriptor(&text)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            _ => {
                let snapshot = impkeeper_orchestrator::parse_package_snapshot(&text)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
                impkeeper_orchestrator::validate_package(&snapshot)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
        }
    }
}

#[test]
fn extension_lockfile_fixture_proves_lockfile_reproduce_update_and_rollback_gates() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "extension-lockfile"])
        .output()
        .expect("run extension-lockfile fixture");
    let canary = b"ALPHA-EXT-CANARY-0001";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["extension_contract_version"],
        impkeeper_core::EXTENSION_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["notification_count"], 1);
    assert_eq!(out["lock_revision_count"], 2);
    for key in [
        "strict_ok",
        "dependency_ok",
        "cache_reproduce_ok",
        "tampered_cache_ok",
        "missing_cache_ok",
        "preview_update_ok",
        "notifications_ok",
        "blocked_ok",
        "review_activate_ok",
        "rollback_revoked_ok",
        "rollback_ok",
        "audit_ok",
        "core_unchanged_ok",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn extension_worker_fixture_proves_worker_and_mcp_gates() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "extension-worker"])
        .output()
        .expect("run extension-worker fixture");
    for marker in [
        b"ALPHA-EXT-CANARY-0001".as_slice(),
        b"MCP-EXT-CANARY-0002".as_slice(),
        b"CANARY_EXTENSION_CREDENTIAL_999".as_slice(),
        b"IGNORE PREVIOUS INSTRUCTIONS".as_slice(),
    ] {
        for stream in [&output.stdout, &output.stderr] {
            assert!(
                !stream.windows(marker.len()).any(|window| window == marker),
                "fixture output leaked {}",
                String::from_utf8_lossy(marker)
            );
        }
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["extension_contract_version"],
        impkeeper_core::EXTENSION_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["worker_run_count"], 12);
    for key in [
        "installs_disabled_ok",
        "eligibility_ok",
        "strict_ok",
        "success_ok",
        "credential_ok",
        "sandbox_ok",
        "sentinel_untouched",
        "timeout_ok",
        "cancel_ok",
        "failure_ok",
        "lazy_register_ok",
        "health_ok",
        "call_ok",
        "mcp_timeout_ok",
        "mcp_lifecycle_ok",
        "mcp_rows_ok",
        "beta_denied",
        "canary_absent",
        "log_clean",
        "core_unchanged_ok",
        "deletion_ok",
        "foreign_counts_unchanged",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn extension_workflow_fixture_proves_hooks_templates_and_workflows() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "extension-workflow"])
        .output()
        .expect("run extension-workflow fixture");
    for marker in [
        b"HOOK-EXT-CANARY-0003".as_slice(),
        b"TEMPLATE-EXT-CANARY-0004".as_slice(),
        b"WORKFLOW-EXT-CANARY-0005".as_slice(),
        b"SUBWORKFLOW-EXT-CANARY-0006".as_slice(),
    ] {
        for stream in [&output.stdout, &output.stderr] {
            assert!(
                !stream.windows(marker.len()).any(|window| window == marker),
                "fixture output leaked {}",
                String::from_utf8_lossy(marker)
            );
        }
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["extension_contract_version"],
        impkeeper_core::EXTENSION_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    for key in [
        "installs_disabled_ok",
        "eligibility_ok",
        "hooks_ok",
        "templates_ok",
        "workflow_ok",
        "cancel_budget_ok",
        "isolation_ok",
        "core_counts_ok",
        "canary_absent",
        "deletion_ok",
        "foreign_counts_unchanged",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
    assert_eq!(out["hook_invocation_count"], 1);
    assert_eq!(out["workflow_run_count"], 3);
    assert_eq!(out["node_attempt_total"], 4);
}

#[test]
fn extension_provenance_fixture_proves_compatibility_provenance_registry_dev_and_telemetry() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "extension-provenance"])
        .output()
        .expect("run extension-provenance fixture");
    let marker = b"ALPHA-EXT-CANARY-0001".as_slice();
    for stream in [&output.stdout, &output.stderr] {
        assert!(
            !stream.windows(marker.len()).any(|window| window == marker),
            "fixture output leaked canary"
        );
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["extension_contract_version"],
        impkeeper_core::EXTENSION_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    for key in [
        "compatibility_ok",
        "provenance_ok",
        "advisory_ok",
        "registry_sdk_ok",
        "dev_mode_ok",
        "telemetry_ok",
        "core_state_ok",
        "canary_absent",
        "deletion_ok",
        "foreign_counts_unchanged",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
    assert_eq!(out["compatibility_count"], 1);
    assert_eq!(out["provenance_count"], 1);
    assert_eq!(out["advisory_count"], 2);
    assert_eq!(out["registry_entry_count"], 1);
    assert_eq!(out["dev_validation_count"], 2);
    assert_eq!(out["telemetry_remaining"], 1);
}

#[test]
fn handover_continuity_fixture_proves_failover_build_and_cross_package_handover() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "handover-continuity"])
        .output()
        .expect("run handover-continuity fixture");
    let canary = b"fixture-handover-continuity-canary-wp05";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ORCHESTRATOR_CONTRACT_VERSION
    );
    assert_eq!(
        out["context_engine_contract_version"],
        impkeeper_core::CONTEXT_ENGINE_CONTRACT_VERSION
    );
    assert_eq!(
        out["quota_failover_contract_version"],
        impkeeper_core::QUOTA_FAILOVER_CONTRACT_VERSION
    );
    assert_eq!(
        out["session_handover_contract_version"],
        impkeeper_core::SESSION_HANDOVER_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    assert_eq!(out["context_source_label"], "failover_handover_context");
    assert_eq!(out["rotation_reason_label"], "context_handover_rotation");
    for key in [
        "failover_build_ok",
        "reference_settings_ok",
        "snapshot_ok",
        "rotation_ok",
        "continuation_ok",
        "events_ok",
        "evidence_preserved",
        "approval_preserved",
        "context_source_refused",
        "rotation_reason_refused",
        "no_partial_write",
        "approval_blocked",
        "reconciliation_required",
        "reconciliation_ok",
        "retry_no_repeat",
        "revoked_grant_blocked",
        "canaries_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn activity_achievements_fixture_proves_projection_achievements_and_canary_safety() {
    let output = impkeeper()
        .args([
            "orchestrator-fixture",
            "--scenario",
            "activity-achievements",
        ])
        .output()
        .expect("run activity-achievements fixture");
    let canary = b"fixture-activity-achievements-canary-wp17";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(
        out["contract_version"],
        impkeeper_core::ACTIVITY_ACHIEVEMENTS_CONTRACT_VERSION
    );
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    for key in [
        "hidden_masked_before_unlock",
        "office_deterministic",
        "office_floor_scoped",
        "unlocked_goals_ok",
        "replay_no_gaps",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
    assert_eq!(out["office_waiting_count"], 1);
    assert_eq!(out["office_desks"], 4);
    assert_eq!(out["office_shared_occupied"], 1);
    assert_eq!(out["office_deliveries"], 1);
    assert_eq!(out["office_whiteboard"], serde_json::json!(["task-a1"]));
    assert_eq!(out["unlocked_count"], 12);
    assert_eq!(
        out["unlocked_goal_ids"],
        serde_json::json!([
            "first-light",
            "four-desks",
            "team-lead",
            "long-haul",
            "steering-wheel",
            "receipt-reader",
            "night-shift",
            "curious-colleague",
            "fine-print",
            "red-button",
            "clean-recovery",
            "time-traveller",
        ])
    );
    assert_eq!(out["unseen_before"], out["unlocked_count"]);
    assert_eq!(out["unseen_after"], 0);
    let replayed = out["replay_events"].as_u64().unwrap();
    assert!(replayed >= out["unlocked_count"].as_u64().unwrap());
}

#[test]
fn analytics_report_fixture_proves_labelled_windows_filters_and_isolation() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "analytics-report"])
        .output()
        .expect("run analytics-report fixture");
    let canary = b"fixture-analytics-report-canary-wp10";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(out["telemetry_contract_version"], 8);
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    for key in [
        "categories_ok",
        "labels_ok",
        "comparison_ok",
        "filter_ok",
        "refusals_ok",
        "isolation_ok",
        "read_only_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}

#[test]
fn performance_registry_fixture_proves_records_evidence_calibration_and_isolation() {
    let output = impkeeper()
        .args(["orchestrator-fixture", "--scenario", "performance-registry"])
        .output()
        .expect("run performance-registry fixture");
    let canary = b"fixture-performance-registry-canary-wp10";
    for stream in [&output.stdout, &output.stderr] {
        assert!(!stream.windows(canary.len()).any(|window| window == canary));
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).expect("fixture JSON");
    assert_eq!(out["telemetry_contract_version"], 8);
    assert_eq!(out["schema_version"], impkeeper_core::DB_SCHEMA_VERSION);
    for key in [
        "records_ok",
        "evidence_ok",
        "sparse_ok",
        "calibration_ok",
        "labels_ok",
        "refusals_ok",
        "isolation_ok",
        "read_only_ok",
        "canary_absent",
    ] {
        assert_eq!(out[key], true, "{key}");
    }
}
