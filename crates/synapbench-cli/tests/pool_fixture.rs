use std::process::Command;

use serde_json::{Value, json};

const OUTSIDE_CANARY: &str = "POOL_OUTSIDE_CANARY_451";

fn run(scenario: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(["pool-fixture", "--scenario", scenario])
        .output()
        .expect("launch pool fixture");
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

fn assert_drained(out: &Value) {
    assert_eq!(out["contract_version"], 1);
    assert_eq!(out["pool"]["contract_version"], 1);
    assert_eq!(out["pool"]["active"], 0, "no lease may stay active");
    assert_eq!(out["pool"]["queued"], 0, "queue must drain");
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn shared_pool_bounds_concurrent_workflows_and_queues_second_workflow() {
    let out = run("workflow-contention");
    assert_drained(&out);
    assert_eq!(out["queued_seen"], true);
    assert_eq!(out["queued_snapshot"]["active"], 1);
    assert_eq!(out["queued_snapshot"]["queued"], 1);
    assert_eq!(out["queued_snapshot"]["peak_in_flight"], 1);
    assert_eq!(out["queued_snapshot"]["peak_queued"], 1);
    assert_eq!(out["pool"]["peak_in_flight"], 1);
    assert_eq!(out["pool"]["peak_queued"], 1);
    assert_eq!(out["pool"]["max_workers"], 1);
    assert_eq!(out["pool"]["spawned"], 2);
    assert_eq!(out["pool"]["completed"], 1);
    assert_eq!(out["pool"]["cancelled"], 1);
    assert_eq!(out["pool"]["per_tool"], json!({"read_file": 2}));
    assert_eq!(
        out["events"],
        json!(["worker_completed", "worker_cancelled"])
    );

    let workflow_a = &out["workflow_a"];
    assert_eq!(workflow_a["outcome"], "cancelled");
    assert_eq!(workflow_a["dispatched_steps"], 1);
    assert_eq!(workflow_a["nodes"][0]["id"], "blocked-a");
    assert_eq!(workflow_a["nodes"][0]["outcome"], "cancelled");
    assert_eq!(workflow_a["nodes"][0]["dispatched"], true);
    assert_eq!(workflow_a["nodes"][0]["worker_started"], true);
    assert_eq!(workflow_a["nodes"][0]["worker_stopped"], true);

    let workflow_b = &out["workflow_b"];
    assert_eq!(workflow_b["outcome"], "completed");
    assert_eq!(workflow_b["dispatched_steps"], 1);
    assert_eq!(workflow_b["nodes"][0]["id"], "queued-b");
    assert_eq!(workflow_b["nodes"][0]["outcome"], "completed");
    assert_eq!(workflow_b["nodes"][0]["dispatched"], true);
    assert_eq!(workflow_b["nodes"][0]["worker_started"], true);
    assert_eq!(workflow_b["nodes"][0]["worker_stopped"], true);
    assert_eq!(workflow_b["nodes"][0]["evidence_ok"], true);
    assert_eq!(
        workflow_b["events"],
        json!([
            "workflow_validated",
            "node_dispatched",
            "node_completed",
            "completed"
        ])
    );
}

#[test]
fn workflow_node_rejected_by_saturated_pool_fails_without_spawn_or_budget() {
    let out = run("workflow-saturated");
    assert_drained(&out);
    assert_eq!(out["saturated_snapshot"]["active"], 1);
    assert_eq!(out["saturated_snapshot"]["queued"], 0);
    assert_eq!(out["saturated_snapshot"]["saturated"], 1);
    assert_eq!(out["pool"]["max_queue"], 0);
    assert_eq!(out["pool"]["saturated"], 1);
    assert_eq!(out["pool"]["spawned"], 1);
    assert_eq!(out["pool"]["cancelled"], 1);

    let workflow_b = &out["workflow_b"];
    assert_eq!(workflow_b["outcome"], "failed");
    assert_eq!(workflow_b["failure_reason"], "pool_saturated");
    assert_eq!(workflow_b["budget_spent"], 0, "rejected dispatch refunds");
    assert_eq!(workflow_b["dispatched_steps"], 0);
    assert_eq!(workflow_b["nodes"][0]["outcome"], "failed");
    assert_eq!(workflow_b["nodes"][0]["failure_reason"], "pool_saturated");
    assert_eq!(workflow_b["nodes"][0]["dispatched"], false);
    assert!(workflow_b["nodes"][0]["worker_started"].is_null());
    assert_eq!(
        workflow_b["events"],
        json!(["workflow_validated", "node_failed", "failed"])
    );

    let workflow_a = &out["workflow_a"];
    assert_eq!(workflow_a["outcome"], "cancelled");
    assert_eq!(workflow_a["nodes"][0]["worker_stopped"], true);
}

#[test]
fn queue_bound_rejects_extra_jobs_without_spawning() {
    let out = run("saturation");
    assert_drained(&out);
    assert_eq!(out["saturating_snapshot"]["active"], 1);
    assert_eq!(out["saturating_snapshot"]["queued"], 1);
    assert_eq!(out["saturating_snapshot"]["peak_in_flight"], 1);
    assert_eq!(out["saturating_snapshot"]["peak_queued"], 1);
    assert_eq!(out["saturated_job_spawns"], 0);
    assert_eq!(out["pool"]["saturated"], 1);
    assert_eq!(out["pool"]["spawned"], 2);
    assert_eq!(out["pool"]["completed"], 1);
    assert_eq!(out["pool"]["cancelled"], 1);
    assert_eq!(out["pool"]["peak_in_flight"], 1);
    assert_eq!(out["pool"]["peak_queued"], 1);
    assert_eq!(
        out["events"],
        json!(["pool_saturated", "worker_completed", "worker_cancelled"])
    );

    assert_eq!(out["run_a"]["outcome"], "cancelled");
    assert_eq!(out["run_a"]["queued"], false);
    assert_eq!(out["run_a"]["worker_started"], true);
    assert_eq!(out["run_a"]["worker_stopped"], true);

    assert_eq!(out["run_b"]["outcome"], "ready");
    assert_eq!(out["run_b"]["queued"], true);
    assert_eq!(out["run_b"]["worker_started"], true);
    assert_eq!(out["run_b"]["worker_stopped"], true);
    assert_eq!(out["run_b"]["evidence_ok"], true);
    assert_eq!(out["run_b"]["outside_denied"], true);
    assert_eq!(out["run_b"]["network_denied"], true);

    assert_eq!(out["run_c"]["outcome"], "saturated");
    assert_eq!(out["run_c"]["queued"], false);
    assert_eq!(out["run_c"]["worker_started"], false);
    assert_eq!(out["run_c"]["worker_stopped"], false);
}

#[test]
fn queued_deadline_and_clockless_deadline_expire_without_spawn() {
    let out = run("queue-timeout");
    assert_drained(&out);
    assert_eq!(out["timed_out_job_spawns"], 0);
    assert_eq!(out["pool"]["queue_timeout"], 2);
    assert_eq!(out["pool"]["spawned"], 2);
    assert_eq!(out["pool"]["completed"], 1);
    assert_eq!(out["pool"]["cancelled"], 1);
    assert_eq!(out["pool"]["peak_in_flight"], 1);
    assert_eq!(
        out["events"],
        json!(["pool_queue_timeout", "worker_completed", "worker_cancelled"])
    );

    assert_eq!(out["run_b"]["outcome"], "queue_timeout");
    assert_eq!(out["run_b"]["queued"], true);
    assert_eq!(out["run_b"]["worker_started"], false);
    assert_eq!(out["run_b"]["worker_stopped"], false);

    assert_eq!(out["run_d"]["outcome"], "queue_timeout");
    assert_eq!(out["run_d"]["queued"], false);
    assert_eq!(out["run_d"]["worker_started"], false);

    assert_eq!(out["run_a"]["outcome"], "cancelled");
    assert_eq!(out["run_a"]["worker_started"], true);
    assert_eq!(out["run_a"]["worker_stopped"], true);

    assert_eq!(out["run_e"]["outcome"], "ready");
    assert_eq!(out["run_e"]["worker_started"], true);
    assert_eq!(out["run_e"]["evidence_ok"], true);
}

#[test]
fn queued_cancellation_never_spawns_and_pool_stays_usable() {
    let out = run("queue-cancel");
    assert_drained(&out);
    assert_eq!(out["cancelled_job_spawns"], 0);
    assert_eq!(out["pool"]["queue_cancelled"], 1);
    assert_eq!(out["pool"]["spawned"], 2);
    assert_eq!(out["pool"]["completed"], 1);
    assert_eq!(out["pool"]["cancelled"], 1);
    assert_eq!(
        out["events"],
        json!([
            "pool_queue_cancelled",
            "worker_completed",
            "worker_cancelled"
        ])
    );

    assert_eq!(out["run_b"]["outcome"], "queue_cancelled");
    assert_eq!(out["run_b"]["queued"], true);
    assert_eq!(out["run_b"]["worker_started"], false);
    assert_eq!(out["run_b"]["worker_stopped"], false);

    assert_eq!(out["run_a"]["outcome"], "cancelled");
    assert_eq!(out["run_a"]["worker_stopped"], true);
    assert_eq!(out["run_c"]["outcome"], "ready");
    assert_eq!(out["run_c"]["worker_stopped"], true);
    assert_eq!(out["run_c"]["evidence_ok"], true);
}

#[test]
fn closed_pool_rejects_queued_and_new_jobs_while_inflight_finishes() {
    let out = run("close-pool");
    assert_drained(&out);
    assert_eq!(out["pool"]["closed"], true);
    assert_eq!(out["pool"]["closed_rejected"], 3);
    assert_eq!(out["pool"]["spawned"], 1);
    assert_eq!(out["pool"]["cancelled"], 1);
    assert_eq!(out["pool"]["peak_queued"], 1);
    assert_eq!(out["events"], json!(["pool_closed", "worker_cancelled"]));

    assert_eq!(out["run_b"]["outcome"], "closed");
    assert_eq!(out["run_b"]["queued"], true);
    assert_eq!(out["run_b"]["worker_started"], false);
    assert_eq!(out["run_c"]["outcome"], "closed");
    assert_eq!(out["run_c"]["queued"], false);
    assert_eq!(out["run_c"]["worker_started"], false);
    assert_eq!(out["run_d"]["outcome"], "closed");
    assert_eq!(out["run_d"]["worker_started"], false);

    assert_eq!(out["run_a"]["outcome"], "cancelled");
    assert_eq!(out["run_a"]["worker_started"], true);
    assert_eq!(out["run_a"]["worker_stopped"], true);
}

#[test]
fn different_sandboxed_tools_share_pool_with_isolated_roots() {
    let out = run("multi-tool");
    assert_drained(&out);
    assert_eq!(out["pool"]["max_workers"], 2);
    assert_eq!(out["pool"]["peak_in_flight"], 2);
    assert_eq!(out["pool"]["spawned"], 4);
    assert_eq!(out["pool"]["completed"], 4);
    assert_eq!(out["pool"]["unavailable"], 0);
    assert_eq!(
        out["pool"]["per_tool"],
        json!({
            "browser_navigate": 1,
            "file_edit": 1,
            "file_read": 1,
            "report_read": 1
        })
    );
    assert_eq!(out["edit_applied_in_project_b"], true);
    assert_eq!(out["project_a_unchanged"], true);

    let runs = &out["runs"];
    for tool in ["browser_navigate", "file_edit", "file_read", "report_read"] {
        let current = &runs[tool];
        assert_eq!(current["tool"], tool);
        assert_eq!(current["outcome"], "ready", "{tool}");
        assert_eq!(current["worker_started"], true, "{tool}");
        assert_eq!(current["worker_stopped"], true, "{tool}");
        let payload_bytes = current["payload_bytes"]
            .as_u64()
            .unwrap_or_else(|| panic!("{tool} must report a bounded payload"));
        assert!(payload_bytes > 0 && payload_bytes <= 4096, "{tool}");
    }
    let report = &runs["report_read"];
    assert_eq!(report["report_test"], "rejects_empty_name");
    assert_eq!(report["report_file"], "src/validation.rs");
    assert_eq!(report["report_line"], 27);

    for tool in ["file_read", "file_edit", "browser_navigate"] {
        assert_eq!(runs[tool]["evidence_ok"], true, "{tool}");
        assert_eq!(runs[tool]["outside_denied"], true, "{tool}");
        assert_eq!(runs[tool]["network_denied"], true, "{tool}");
    }
    assert_eq!(runs["file_read"]["evidence_action"], "read_file");
    assert_eq!(runs["file_read"]["file_lines"], 3);
    assert_eq!(runs["file_edit"]["evidence_action"], "edit_file");
    assert_eq!(
        runs["browser_navigate"]["evidence_action"],
        "browser_navigate"
    );
    assert_eq!(runs["browser_navigate"]["host"], "fixture.example");
    assert_eq!(runs["browser_navigate"]["page_lines"], 3);
}

#[test]
fn timeout_and_panic_release_leases_for_later_jobs() {
    let out = run("timeout-and-panic-release");
    assert_drained(&out);
    assert_eq!(out["pool"]["peak_in_flight"], 1);
    assert_eq!(out["pool"]["spawned"], 4);
    assert_eq!(out["pool"]["completed"], 1);
    assert_eq!(out["pool"]["timed_out"], 1);
    assert_eq!(out["pool"]["unavailable"], 2);
    assert_eq!(out["pool"]["per_tool"], json!({"file_read": 4}));
    assert_eq!(
        out["events"],
        json!(["worker_completed", "worker_timed_out", "worker_unavailable"])
    );
    assert_eq!(
        out["orphan_workers_after_panic"], 0,
        "panicking hook must kill and reap the spawned child"
    );
    assert_eq!(
        out["supervisor_panic_orphans"], 0,
        "panicking supervisor closure must kill and reap the spawned child"
    );
    let supervisor_panic = &out["supervisor_panic"];
    assert_eq!(supervisor_panic["outcome"], "unavailable");
    assert_eq!(supervisor_panic["worker_started"], false);
    assert_eq!(supervisor_panic["worker_stopped"], false);

    assert_eq!(out["run_a"]["outcome"], "timed_out");
    assert_eq!(out["run_a"]["worker_started"], true);
    assert_eq!(out["run_a"]["worker_stopped"], true);

    assert_eq!(out["run_b"]["outcome"], "unavailable");
    assert_eq!(out["run_b"]["worker_started"], false);
    assert_eq!(out["run_b"]["worker_stopped"], false);

    assert_eq!(out["run_c"]["outcome"], "ready");
    assert_eq!(out["run_c"]["worker_started"], true);
    assert_eq!(out["run_c"]["worker_stopped"], true);
    assert_eq!(out["run_c"]["evidence_ok"], true);
}

#[test]
fn budget_refund_requeues_skipped_node_without_leaving_budget_skips() {
    let out = run("workflow-budget-refund");
    assert_drained(&out);
    assert_eq!(out["pool"]["saturated"], 1);
    assert_eq!(out["pool"]["spawned"], 1);
    assert_eq!(out["pool"]["cancelled"], 1);
    let workflow = &out["workflow_b"];
    assert_eq!(workflow["outcome"], "failed");
    assert_eq!(workflow["failure_reason"], "pool_saturated");
    assert_eq!(workflow["budget_spent"], 0);
    assert_eq!(workflow["dispatched_steps"], 0);
    let x = &workflow["nodes"][0];
    assert_eq!(x["id"], "x");
    assert_eq!(x["outcome"], "failed");
    assert_eq!(x["failure_reason"], "pool_saturated");
    assert_eq!(x["dispatched"], false);
    assert!(x["worker_started"].is_null());
    let y = &workflow["nodes"][1];
    assert_eq!(y["id"], "y");
    assert_eq!(
        y["outcome"], "skipped_after_failure",
        "refund re-queues the node and the required sibling failure skips it instead of budget"
    );
    assert_eq!(y["dispatched"], false);
    assert_eq!(
        workflow["events"],
        json!([
            "workflow_validated",
            "node_failed",
            "node_skipped",
            "failed"
        ])
    );
    assert_eq!(out["run_a"]["outcome"], "cancelled");
}

#[test]
fn workflow_peak_counts_dispatch_tasks_while_pool_reports_workers() {
    let out = run("workflow-peak");
    assert_drained(&out);
    assert_eq!(out["workflow"]["outcome"], "completed");
    assert_eq!(out["workflow"]["dispatched_steps"], 2);
    assert_eq!(out["workflow_peak"], 2);
    assert_eq!(out["pool_peak"], 1);
    assert_eq!(out["workflow_peak_exceeds_pool"], true);
    assert_eq!(out["pool"]["spawned"], 2);
    assert_eq!(out["pool"]["completed"], 2);
}

#[test]
fn fifo_queue_order_and_queued_hook_panic_do_not_leak_capacity() {
    let out = run("queue-order");
    assert_drained(&out);
    assert_eq!(out["queued_snapshot"]["active"], 1);
    assert_eq!(out["queued_snapshot"]["queued"], 2);
    assert_eq!(out["queued_snapshot"]["peak_queued"], 2);
    assert_eq!(out["spawn_order"], json!(["b", "c"]));
    assert_eq!(out["pool"]["peak_in_flight"], 1);
    assert_eq!(out["pool"]["peak_queued"], 2);
    assert_eq!(out["pool"]["spawned"], 3);
    assert_eq!(out["pool"]["completed"], 2);
    assert_eq!(out["pool"]["cancelled"], 1);
    assert_eq!(out["run_a"]["outcome"], "cancelled");
    assert_eq!(out["run_b"]["outcome"], "ready");
    assert_eq!(out["run_b"]["queued"], true);
    assert_eq!(out["run_b"]["evidence_ok"], true);
    assert_eq!(out["run_c"]["outcome"], "ready");
    assert_eq!(out["run_c"]["queued"], true);
    assert_eq!(out["run_c"]["evidence_ok"], true);
}

#[test]
fn queue_head_removal_after_non_head_removal_does_not_stall_waiters() {
    let out = run("queue-head-removal");
    assert_drained(&out);
    assert_eq!(out["queued_snapshot"]["active"], 1);
    assert_eq!(out["queued_snapshot"]["queued"], 1);
    assert_eq!(out["run_c"]["outcome"], "queue_cancelled");
    assert_eq!(out["run_c"]["queued"], true);
    assert_eq!(out["run_b"]["outcome"], "queue_cancelled");
    assert_eq!(out["run_b"]["queued"], true);
    assert_eq!(out["run_a"]["outcome"], "cancelled");
    assert_eq!(out["run_d"]["outcome"], "ready");
    assert_eq!(out["run_d"]["queued"], true);
    assert_eq!(out["run_d"]["evidence_ok"], true);
    assert_eq!(out["pool"]["queue_cancelled"], 2);
    assert_eq!(out["pool"]["spawned"], 2);
    assert_eq!(out["pool"]["completed"], 1);
    assert_eq!(out["pool"]["cancelled"], 1);
    assert_eq!(out["pool"]["peak_in_flight"], 1);
    assert_eq!(out["pool"]["peak_queued"], 2);
}

#[test]
fn invalid_limits_and_tool_labels_fail_closed_without_spawn() {
    let out = run("invalid-limits");
    assert_drained(&out);
    assert_eq!(out["zero_workers"], "invalid_limits");
    assert_eq!(out["too_many_workers"], "invalid_limits");
    assert_eq!(out["too_long_queue"], "invalid_limits");
    assert_eq!(out["pool"]["spawned"], 0);
    assert_eq!(out["pool"]["peak_in_flight"], 0);
    assert_eq!(out["pool"]["invalid_jobs"], 1);
    assert_eq!(out["events"], json!(["pool_invalid_job"]));
    assert_eq!(out["invalid_label"]["outcome"], "invalid_job");
    assert_eq!(out["invalid_label"]["queued"], false);
    assert_eq!(out["invalid_label"]["worker_started"], false);
    assert_eq!(out["invalid_label"]["worker_stopped"], false);
}
