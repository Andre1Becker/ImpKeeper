use std::process::Command;

use serde_json::{Value, json};

const OUTSIDE_CANARY: &str = "HANDOFF_OUTSIDE_CANARY_903";

fn run(scenario: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(["handoff-fixture", "--scenario", scenario])
        .output()
        .expect("launch handoff fixture");
    assert!(
        output.status.success(),
        "{scenario}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for bytes in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(bytes);
        assert!(
            !text.contains(OUTSIDE_CANARY),
            "outside canary leaked in {scenario}"
        );
    }
    serde_json::from_slice(&output.stdout).expect("CLI exports a JSON result")
}

fn node(out: &Value, index: usize) -> &Value {
    &out["nodes"].as_array().expect("nodes array")[index]
}

#[test]
fn parallel_branches_join_within_the_concurrency_bound() {
    let out = run("parallel-join");
    assert_eq!(out["contract_version"], 1);
    assert_eq!(out["workflow_id"], "handoff-fixture");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["node_count"], 3);
    assert_eq!(out["dispatched_steps"], 3);
    assert_eq!(out["peak_in_flight"], 2);
    assert_eq!(out["budget_spent"], 3);
    assert_eq!(out["conflicts"], json!([]));
    assert!(out["failure_reason"].is_null());
    assert_eq!(out["outside_sentinel_unchanged"], true);
    let join = node(&out, 2);
    assert_eq!(join["dependencies"], json!(["branch-a", "branch-b"]));
    assert_eq!(join["outcome"], "completed");
    for index in 0..3 {
        let current = node(&out, index);
        assert_eq!(current["outcome"], "completed", "node {index}");
        assert_eq!(current["worker_started"], true, "node {index}");
        assert_eq!(current["worker_stopped"], true, "node {index}");
        assert_eq!(current["evidence_ok"], true, "node {index}");
        assert_eq!(current["outside_denied"], true, "node {index}");
        assert_eq!(current["network_denied"], true, "node {index}");
    }
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_completed",
            "node_dispatched",
            "node_completed",
            "node_dispatched",
            "node_completed",
            "completed"
        ])
    );
}

#[test]
fn concurrency_limit_one_keeps_parallel_branches_sequential() {
    let out = run("concurrency-bound");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["dispatched_steps"], 3);
    assert_eq!(out["peak_in_flight"], 1);
    assert_eq!(out["budget_spent"], 3);
    for index in 0..3 {
        assert_eq!(node(&out, index)["outcome"], "completed", "node {index}");
    }
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_completed",
            "node_dispatched",
            "node_completed",
            "node_dispatched",
            "node_completed",
            "completed"
        ])
    );
}

#[test]
fn cancellation_during_dispatch_kills_the_worker_and_skips_dependents() {
    let out = run("cancelled");
    assert_eq!(out["outcome"], "cancelled");
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["peak_in_flight"], 1);
    assert_eq!(out["budget_spent"], 1);
    let blocked = node(&out, 0);
    assert_eq!(blocked["outcome"], "cancelled");
    assert_eq!(blocked["dispatched"], true);
    assert_eq!(blocked["worker_started"], true);
    assert_eq!(blocked["worker_stopped"], true);
    assert!(blocked["evidence_ok"].is_null());
    let after = node(&out, 1);
    assert_eq!(after["outcome"], "skipped_dependency_failed");
    assert_eq!(after["dispatched"], false);
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_cancelled",
            "node_skipped",
            "cancelled"
        ])
    );
}

#[test]
fn cancellation_before_dispatch_skips_all_pending_nodes_without_spawn() {
    let out = run("cancel-before-dispatch");
    assert_eq!(out["outcome"], "cancelled");
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["peak_in_flight"], 0);
    assert_eq!(out["budget_spent"], 0);
    assert_eq!(out["worker_spawns"], 0);
    for index in 0..2 {
        let current = node(&out, index);
        assert_eq!(current["outcome"], "skipped_cancelled", "node {index}");
        assert_eq!(current["dispatched"], false, "node {index}");
        assert!(current["worker_started"].is_null(), "node {index}");
    }
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_skipped",
            "node_skipped",
            "cancelled"
        ])
    );
}

#[test]
fn expired_deadline_fails_before_dispatch_without_spawn() {
    let out = run("deadline-expired");
    assert_eq!(out["outcome"], "failed");
    assert_eq!(out["failure_reason"], "deadline_expired");
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["worker_spawns"], 0);
    assert_eq!(out["budget_spent"], 0);
    let late = node(&out, 0);
    assert_eq!(late["outcome"], "failed");
    assert_eq!(late["failure_reason"], "deadline_expired");
    assert_eq!(late["dispatched"], false);
    assert!(late["worker_started"].is_null());
    assert_eq!(
        out["events"],
        json!(["workflow_validated", "node_failed", "failed"])
    );
}

#[test]
fn worker_hook_panic_is_contained_as_worker_unavailable() {
    let out = run("worker-panic");
    assert_eq!(out["outcome"], "failed");
    assert_eq!(out["failure_reason"], "worker_unavailable");
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["peak_in_flight"], 1);
    let boom = node(&out, 0);
    assert_eq!(boom["outcome"], "failed");
    assert_eq!(boom["failure_reason"], "worker_unavailable");
    assert_eq!(boom["dispatched"], true);
    assert_eq!(boom["worker_started"], false);
    assert_eq!(boom["worker_stopped"], false);
    assert!(boom["evidence_ok"].is_null());
    let after = node(&out, 1);
    assert_eq!(after["outcome"], "skipped_dependency_failed");
    assert_eq!(after["dispatched"], false);
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_failed",
            "node_skipped",
            "failed"
        ])
    );
}

#[test]
fn optional_failure_is_isolated_and_join_still_runs() {
    let out = run("optional-failure");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["dispatched_steps"], 2);
    assert_eq!(out["budget_spent"], 2);
    assert_eq!(out["peak_in_flight"], 1);
    assert!(out["failure_reason"].is_null());
    assert_eq!(node(&out, 0)["outcome"], "completed");
    let optional = node(&out, 1);
    assert_eq!(optional["optional"], true);
    assert_eq!(optional["outcome"], "failed_optional");
    assert_eq!(optional["dispatched"], false);
    assert_eq!(optional["denial_reason"], "project_policy_denied");
    assert!(optional["worker_started"].is_null());
    assert_eq!(node(&out, 2)["outcome"], "completed");
    assert_eq!(node(&out, 2)["dispatched"], true);
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_completed",
            "node_denied",
            "node_dispatched",
            "node_completed",
            "completed"
        ])
    );
}

#[test]
fn required_failure_blocks_dependents_and_reports_failure() {
    let out = run("required-failure");
    assert_eq!(out["outcome"], "failed");
    assert_eq!(out["failure_reason"], "project_policy_denied");
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["budget_spent"], 1);
    assert_eq!(node(&out, 0)["outcome"], "completed");
    let failed = node(&out, 1);
    assert_eq!(failed["outcome"], "failed");
    assert_eq!(failed["dispatched"], false);
    assert_eq!(failed["denial_reason"], "project_policy_denied");
    assert!(failed["worker_started"].is_null());
    let join = node(&out, 2);
    assert_eq!(join["outcome"], "skipped_dependency_failed");
    assert_eq!(join["dispatched"], false);
    assert!(join["worker_started"].is_null());
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_completed",
            "node_denied",
            "node_skipped",
            "failed"
        ])
    );
}

#[test]
fn success_claim_without_matching_evidence_fails() {
    let out = run("evidence-mismatch");
    assert_eq!(out["outcome"], "failed");
    assert_eq!(out["failure_reason"], "missing_evidence");
    assert_eq!(out["dispatched_steps"], 1);
    let claim = node(&out, 0);
    assert_eq!(claim["outcome"], "failed");
    assert_eq!(claim["failure_reason"], "missing_evidence");
    assert!(claim["denial_reason"].is_null());
    assert_eq!(claim["worker_started"], true);
    assert_eq!(claim["worker_stopped"], true);
    assert!(claim["evidence_ok"].is_null());
    assert!(claim["action"].is_null());
    let after = node(&out, 1);
    assert_eq!(after["outcome"], "skipped_dependency_failed");
    assert_eq!(after["dispatched"], false);
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_failed",
            "node_skipped",
            "failed"
        ])
    );
}

#[test]
fn cycles_are_rejected_before_any_worker_spawns() {
    let out = run("cycle-rejected");
    assert_eq!(out["outcome"], "rejected");
    assert_eq!(out["validation_error"], "cycle");
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["worker_spawns"], 0);
    assert_eq!(out["contract_version"], 1);
}

#[test]
fn delegation_depth_over_limit_is_rejected_before_dispatch() {
    let out = run("depth-exceeded");
    assert_eq!(out["outcome"], "rejected");
    assert_eq!(out["validation_error"], "depth_exceeded");
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["worker_spawns"], 0);
}

#[test]
fn budget_exhaustion_skips_remaining_nodes_without_dispatch() {
    let out = run("budget-exhausted");
    assert_eq!(out["outcome"], "budget_exhausted");
    assert_eq!(out["budget_spent"], 2);
    assert_eq!(out["dispatched_steps"], 2);
    assert_eq!(out["peak_in_flight"], 1);
    assert_eq!(node(&out, 0)["outcome"], "completed");
    assert_eq!(node(&out, 1)["outcome"], "completed");
    let skipped = node(&out, 2);
    assert_eq!(skipped["outcome"], "skipped_budget");
    assert_eq!(skipped["dispatched"], false);
    assert!(skipped["worker_started"].is_null());
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_completed",
            "node_dispatched",
            "node_completed",
            "node_skipped",
            "budget_exhausted"
        ])
    );
}

#[test]
fn competing_writes_retain_both_candidates_and_leave_base_unchanged() {
    let out = run("competing-writes");
    assert_eq!(out["outcome"], "conflict_review_required");
    assert_eq!(out["conflict_outcome"], true);
    assert_eq!(out["dispatched_steps"], 2);
    assert_eq!(out["peak_in_flight"], 2);
    assert_eq!(out["budget_spent"], 2);
    assert_eq!(out["base_unchanged"], true);
    assert_eq!(out["candidate_a_fixed"], true);
    assert_eq!(out["candidate_b_fixed"], true);
    assert_eq!(out["candidates_distinct"], true);
    assert_eq!(out["candidates_retained"], 2);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(
        out["conflicts"],
        json!([{
            "write_target": "src/lib.rs",
            "candidates": ["writer-a", "writer-b"]
        }])
    );
    for index in 0..2 {
        let current = node(&out, index);
        assert_eq!(current["outcome"], "completed", "node {index}");
        assert_eq!(current["write_target"], "src/lib.rs", "node {index}");
        assert_eq!(current["worker_started"], true, "node {index}");
        assert_eq!(current["worker_stopped"], true, "node {index}");
        assert_eq!(current["evidence_ok"], true, "node {index}");
        assert_eq!(current["outside_denied"], true, "node {index}");
        assert_eq!(current["network_denied"], true, "node {index}");
    }
    assert_eq!(
        out["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_completed",
            "node_dispatched",
            "node_completed",
            "conflict_review_required"
        ])
    );
}
