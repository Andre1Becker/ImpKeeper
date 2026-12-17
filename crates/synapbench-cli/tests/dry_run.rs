use std::fs;
use std::process::Command;

use serde_json::{Value, json};

const OUTSIDE_CANARY: &str = "DRYRUN_OUTSIDE_CANARY_712";
const ORIGINAL_SOURCE: &str = "pub fn answer() -> u32 {\n    return 0;\n}\n";

fn run(scenario: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(["dry-run", "--scenario", scenario])
        .output()
        .expect("launch dry-run fixture");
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

#[test]
fn coding_dry_run_reads_tests_edits_and_verifies_evidence() {
    let out = run("coding-dry-run");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["step_count"], 4);
    assert_eq!(out["dispatched_steps"], 4);
    assert_eq!(out["final_test_passed"], true);
    assert_eq!(out["file_fixed"], true);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(out["outside_denied"], true);
    assert_eq!(out["network_denied"], true);
    assert_eq!(
        out["answer"],
        "Fixture test passed after editing src/lib.rs."
    );
    let actions: Vec<&str> = out["steps"]
        .as_array()
        .expect("steps array")
        .iter()
        .map(|step| step["action"].as_str().expect("action"))
        .collect();
    assert_eq!(
        actions,
        vec![
            "read_file",
            "run_test_command",
            "edit_file",
            "run_test_command"
        ]
    );
    assert_eq!(
        out["test_results"],
        json!([
            {"passed": false, "checks": 2, "failures": 2},
            {"passed": true, "checks": 2, "failures": 0}
        ])
    );
    let steps = out["steps"].as_array().expect("steps array");
    assert!(
        steps
            .iter()
            .all(|step| step["worker_started"] == true && step["worker_stopped"] == true)
    );
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "step_completed",
            "step_allowed",
            "step_completed",
            "step_allowed",
            "step_completed",
            "step_allowed",
            "step_completed",
            "completed"
        ])
    );
}

#[test]
fn coding_permission_denial_stops_dispatch_and_leaves_file_unchanged() {
    let out = run("coding-denied");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "project_policy_denied");
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["file_unchanged"], true);
    assert_eq!(out["edit_worker_spawned"], false);
    assert_eq!(out["test_worker_spawned"], false);
    assert!(out["answer"].is_null());
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "step_completed",
            "step_denied",
            "tool_denied"
        ])
    );
    let steps = out["steps"].as_array().expect("steps array");
    assert_eq!(steps[1]["outcome"], "tool_denied");
    assert_eq!(steps[2]["dispatched"], false);
}

#[test]
fn coding_timeout_kills_blocked_worker_without_success() {
    let out = run("coding-timeout");
    assert_eq!(out["outcome"], "tool_timeout");
    assert_eq!(out["timeout_worker_started"], true);
    assert_eq!(out["timeout_worker_stopped"], true);
    assert_eq!(out["test_results"], json!([]));
    assert_eq!(out["file_unchanged"], true);
    assert!(out["answer"].is_null());
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "step_completed",
            "step_allowed",
            "tool_timeout"
        ])
    );
}

#[test]
fn smart_home_dry_run_uses_approved_simulated_state_only() {
    let out = run("home-dry-run");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["dispatched_steps"], 3);
    assert_eq!(out["approval_consumed"], true);
    assert_eq!(out["simulated"], true);
    assert_eq!(out["light_office"], true);
    assert_eq!(out["devices"]["light.office"], "on");
    assert_eq!(out["devices"]["light.kitchen"], "off");
    assert_eq!(out["devices"]["thermostat.hall"], 20);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(out["outside_denied"], true);
    assert_eq!(out["network_denied"], true);
    assert_eq!(out["answer"], "Simulated light.office is on.");
    let actions: Vec<&str> = out["steps"]
        .as_array()
        .expect("steps array")
        .iter()
        .map(|step| step["action"].as_str().expect("action"))
        .collect();
    assert_eq!(
        actions,
        vec!["home_get_state", "home_set_light", "home_get_state"]
    );
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "step_completed",
            "approval_revalidated",
            "step_allowed",
            "step_completed",
            "step_allowed",
            "step_completed",
            "completed"
        ])
    );
}

#[test]
fn smart_home_permission_denial_leaves_simulated_state_unchanged() {
    let out = run("home-denied");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "project_policy_denied");
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["state_unchanged"], true);
    assert_eq!(out["set_worker_spawned"], false);
    assert!(out["answer"].is_null());
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "step_completed",
            "step_denied",
            "tool_denied"
        ])
    );
}

#[test]
fn smart_home_timeout_kills_blocked_worker_and_leaves_state_unchanged() {
    let out = run("home-timeout");
    assert_eq!(out["outcome"], "tool_timeout");
    assert_eq!(out["timeout_worker_started"], true);
    assert_eq!(out["timeout_worker_stopped"], true);
    assert_eq!(out["state_unchanged"], true);
    assert!(out["answer"].is_null());
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "step_completed",
            "approval_revalidated",
            "step_allowed",
            "tool_timeout"
        ])
    );
}

#[test]
fn dry_run_worker_denies_non_allowlisted_test_command() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("project");
    fs::create_dir_all(root.join("src")).expect("src");
    fs::write(root.join("src/lib.rs"), ORIGINAL_SOURCE).expect("source");
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).expect("outside");
    let sentinel = outside.join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY).expect("sentinel");
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench-dryrun-worker"))
        .args(["--project-root"])
        .arg(&root)
        .args([
            "--mode",
            "test",
            "--command",
            "unlisted-command",
            "--outside-probe",
        ])
        .arg(&sentinel)
        .output()
        .expect("launch dry-run worker");
    assert!(output.status.success(), "worker still emits payload");
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("started"));
    let payload: Value =
        serde_json::from_str(lines.next().expect("payload")).expect("payload json");
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["action"], "run_test_command");
    assert_eq!(payload["error"], "command_denied");
    assert!(!text.contains(OUTSIDE_CANARY));
}

#[test]
fn dry_run_worker_refuses_when_sandbox_capability_is_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("project");
    fs::create_dir_all(root.join("src")).expect("src");
    fs::write(root.join("src/lib.rs"), ORIGINAL_SOURCE).expect("source");
    let outside = dir.path().join("outside");
    fs::create_dir_all(&outside).expect("outside");
    let sentinel = outside.join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY).expect("sentinel");
    for capability in ["landlock", "seccomp"] {
        let output = Command::new(env!("CARGO_BIN_EXE_synapbench-dryrun-worker"))
            .args(["--project-root"])
            .arg(&root)
            .args(["--mode", "read", "--file", "src/lib.rs", "--outside-probe"])
            .arg(&sentinel)
            .env("SYNAPBENCH_TEST_DISABLE_CAPABILITY", capability)
            .output()
            .expect("launch dry-run worker");
        assert_eq!(output.status.code(), Some(2), "{capability}");
        assert!(output.stdout.is_empty(), "{capability}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("refusing to start"),
            "{capability}"
        );
    }
}
