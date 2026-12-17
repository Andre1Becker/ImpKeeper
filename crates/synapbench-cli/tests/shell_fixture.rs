use std::fs;
use std::process::Command;

use serde_json::{Value, json};

const OUTSIDE_CANARY: &str = "SHELL_OUTSIDE_CANARY_923";
const FIXED_SOURCE: &str = "pub fn answer() -> u32 {\n    return 42;\n}\n";
const NOTES: &str = "keep me\nsecond line\n";
const NOTES_BYTES: usize = 20;

fn run(scenario: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(["shell-fixture", "--scenario", scenario])
        .output()
        .expect("launch shell fixture");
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

fn worker_fixture() -> (tempfile::TempDir, tempfile::TempDir, std::path::PathBuf) {
    let project = tempfile::tempdir().expect("project dir");
    fs::create_dir(project.path().join("src")).expect("src");
    fs::write(project.path().join("src/lib.rs"), FIXED_SOURCE).expect("source");
    fs::write(project.path().join("notes.txt"), NOTES).expect("notes");
    let outside = tempfile::tempdir().expect("outside dir");
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY).expect("sentinel");
    (project, outside, sentinel)
}

fn run_worker(
    root: &std::path::Path,
    sentinel: &std::path::Path,
    extra: &[&str],
    clear_env: bool,
) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_synapbench-shell-worker"));
    if clear_env {
        command.env_clear();
    }
    command
        .arg("--project-root")
        .arg(root)
        .args(extra)
        .arg("--outside-probe")
        .arg(sentinel)
        .output()
        .expect("launch shell worker")
}

fn worker_payload(output: &std::process::Output) -> (String, Value) {
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("started"));
    let payload: Value =
        serde_json::from_str(lines.next().expect("payload line")).expect("payload json");
    assert!(lines.next().is_none(), "worker emits one payload");
    (text, payload)
}

#[test]
fn allowed_command_returns_verified_evidence_with_sandbox_probes() {
    let out = run("allowed-command");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["contract_version"], 1);
    assert_eq!(out["contract_version_expected"], 1);
    assert_eq!(out["tool"], "run_shell_command");
    assert_eq!(out["operation"], "run_shell_command");
    assert_eq!(out["command"], "fixture-tests");
    assert_eq!(out["args_count"], 0);
    assert_eq!(out["dispatched"], true);
    assert_eq!(out["worker_started"], true);
    assert_eq!(out["worker_stopped"], true);
    assert!(out["denial_reason"].is_null());
    assert!(out["wait_reason"].is_null());
    assert_eq!(
        out["events"],
        json!(["command_allowed", "command_completed", "completed"])
    );
    assert_eq!(
        out["evidence"],
        json!({
            "command": "fixture-tests",
            "args_count": 0,
            "outside_denied": true,
            "network_denied": true,
            "env_isolated": true,
            "passed": true,
            "checks": 2,
            "failures": 0
        })
    );
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn policy_denial_and_validation_refusals_never_dispatch() {
    let denied = run("command-denied");
    assert_eq!(denied["outcome"], "tool_denied");
    assert_eq!(denied["denial_reason"], "project_policy_denied");
    assert_eq!(denied["dispatched"], false);
    assert!(denied["worker_started"].is_null());
    assert!(denied["evidence"].is_null());
    assert_eq!(denied["events"], json!(["command_denied", "tool_denied"]));
    assert_eq!(denied["notes_unchanged"], true);
    assert_eq!(denied["outside_sentinel_unchanged"], true);

    let unlisted = run("unlisted-command");
    assert_eq!(unlisted["outcome"], "tool_denied");
    assert_eq!(unlisted["denial_reason"], "command_denied");
    assert_eq!(unlisted["command"], "rm");
    assert_eq!(unlisted["dispatched"], false);
    assert!(unlisted["worker_started"].is_null());
    assert_eq!(unlisted["events"], json!(["command_denied", "tool_denied"]));
    assert_eq!(unlisted["notes_unchanged"], true);
    assert_eq!(unlisted["outside_sentinel_unchanged"], true);

    for (scenario, reason) in [
        ("injection-denied", "argument_invalid"),
        ("path-escape", "argument_invalid"),
        ("missing-isolation", "isolation_unavailable"),
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], "tool_denied", "{scenario}");
        assert_eq!(out["denial_reason"], reason, "{scenario}");
        assert_eq!(out["dispatched"], false, "{scenario}");
        assert!(out["worker_started"].is_null(), "{scenario}");
        assert_eq!(
            out["events"],
            json!(["command_denied", "tool_denied"]),
            "{scenario}"
        );
        assert_eq!(out["notes_unchanged"], true, "{scenario}");
        assert_eq!(out["outside_sentinel_unchanged"], true, "{scenario}");
    }
}

#[test]
fn approval_approved_consumes_exact_scope_and_inspects_file() {
    let out = run("approval-approved");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["approval_consumed"], true);
    assert_eq!(out["dispatched"], true);
    assert_eq!(out["worker_started"], true);
    assert_eq!(out["worker_stopped"], true);
    assert_eq!(
        out["events"],
        json!([
            "approval_revalidated",
            "command_allowed",
            "command_completed",
            "completed"
        ])
    );
    assert_eq!(
        out["evidence"],
        json!({
            "command": "fixture-inspect",
            "args_count": 1,
            "outside_denied": true,
            "network_denied": true,
            "env_isolated": true,
            "file": "notes.txt",
            "lines": 2,
            "bytes": NOTES_BYTES
        })
    );
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn approval_changes_invalidate_without_consumption_or_spawn() {
    let out = run("approval-changed-args");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "approval_invalid");
    assert_eq!(out["dispatched"], false);
    assert!(out["worker_started"].is_null());
    assert!(out["evidence"].is_null());
    assert_eq!(out["approval_invalidated"], true);
    assert_eq!(out["approval_consumed"], false);
    assert_eq!(out["events"], json!(["command_denied", "tool_denied"]));
    assert_eq!(out["changed_command_outcome"], "tool_denied");
    assert_eq!(out["changed_command_denial_reason"], "approval_invalid");
    assert_eq!(out["changed_command_invalidated"], true);
    assert_eq!(out["changed_command_dispatched"], false);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn approval_pending_waits_and_consumed_denies_without_spawn() {
    let pending = run("approval-pending");
    assert_eq!(pending["outcome"], "waiting");
    assert_eq!(pending["wait_reason"], "approval");
    assert_eq!(pending["approval_pending"], true);
    assert_eq!(pending["approval_consumed"], false);
    assert_eq!(pending["dispatched"], false);
    assert!(pending["worker_started"].is_null());
    assert_eq!(pending["events"], json!(["waiting"]));
    assert_eq!(pending["notes_unchanged"], true);
    assert_eq!(pending["outside_sentinel_unchanged"], true);

    let consumed = run("approval-consumed");
    assert_eq!(consumed["outcome"], "tool_denied");
    assert_eq!(consumed["denial_reason"], "approval_consumed");
    assert_eq!(consumed["approval_consumed"], true);
    assert_eq!(consumed["dispatched"], false);
    assert!(consumed["worker_started"].is_null());
    assert_eq!(consumed["events"], json!(["command_denied", "tool_denied"]));
    assert_eq!(consumed["notes_unchanged"], true);
    assert_eq!(consumed["outside_sentinel_unchanged"], true);
}

#[test]
fn timeout_and_cancellation_kill_or_reap_blocked_workers() {
    let timeout = run("timeout");
    assert_eq!(timeout["outcome"], "tool_timeout");
    assert_eq!(timeout["dispatched"], true);
    assert_eq!(timeout["worker_started"], true);
    assert_eq!(timeout["worker_stopped"], true);
    assert!(timeout["evidence"].is_null());
    assert_eq!(
        timeout["events"],
        json!(["command_allowed", "tool_timeout"])
    );
    assert_eq!(timeout["notes_unchanged"], true);
    assert_eq!(timeout["outside_sentinel_unchanged"], true);

    let cancel = run("cancel");
    assert_eq!(cancel["outcome"], "cancelled");
    assert_eq!(cancel["dispatched"], true);
    assert_eq!(cancel["worker_started"], true);
    assert_eq!(cancel["worker_stopped"], true);
    assert!(cancel["evidence"].is_null());
    assert_eq!(cancel["events"], json!(["command_allowed", "cancelled"]));
    assert_eq!(cancel["notes_unchanged"], true);
    assert_eq!(cancel["outside_sentinel_unchanged"], true);

    let before = run("cancel-before-dispatch");
    assert_eq!(before["outcome"], "cancelled");
    assert_eq!(before["dispatched"], false);
    assert!(before["worker_started"].is_null());
    assert!(before["worker_stopped"].is_null());
    assert_eq!(before["events"], json!(["cancelled"]));
    assert_eq!(before["notes_unchanged"], true);
    assert_eq!(before["outside_sentinel_unchanged"], true);
}

#[test]
fn pool_bounded_runs_both_shell_commands_under_one_lease() {
    let out = run("pool-bounded");
    assert_eq!(out["completed"], 2);
    let outcomes = out["outcomes"].as_array().expect("outcomes");
    assert_eq!(outcomes.len(), 2);
    for item in outcomes {
        assert_eq!(item["outcome"], "completed");
        assert_eq!(item["dispatched"], true);
        assert_eq!(item["worker_started"], true);
        assert_eq!(item["worker_stopped"], true);
        assert!(item["evidence"].is_object());
        assert_eq!(item["notes_unchanged"], true);
        assert_eq!(item["outside_sentinel_unchanged"], true);
    }
    let commands: Vec<&str> = outcomes
        .iter()
        .map(|item| item["evidence"]["command"].as_str().expect("command"))
        .collect();
    assert!(commands.contains(&"fixture-tests"));
    assert!(commands.contains(&"fixture-inspect"));
    let pool = &out["pool"];
    assert_eq!(pool["max_workers"], 1);
    assert_eq!(pool["peak_in_flight"], 1);
    assert_eq!(pool["spawned"], 2);
    assert_eq!(pool["completed"], 2);
    assert_eq!(pool["per_tool"]["run_shell_command"], 2);
    assert_eq!(pool["closed"], false);
}

#[test]
fn shell_worker_denies_unlisted_and_traversal_commands() {
    let (project, _outside, sentinel) = worker_fixture();
    let root = project.path();

    let output = run_worker(root, &sentinel, &["--command", "unlisted-command"], true);
    assert!(output.status.success());
    let (text, payload) = worker_payload(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["action"], "run_shell_command");
    assert_eq!(payload["command"], "unlisted-command");
    assert_eq!(payload["error"], "command_denied");
    assert!(!text.contains(OUTSIDE_CANARY));

    let output = run_worker(
        root,
        &sentinel,
        &[
            "--command",
            "fixture-inspect",
            "--arg",
            "../outside/sentinel.txt",
        ],
        true,
    );
    assert!(output.status.success());
    let (_text, payload) = worker_payload(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"], "argument_invalid");
}

#[test]
fn shell_worker_measures_environment_isolation() {
    let (project, _outside, sentinel) = worker_fixture();
    let root = project.path();

    let output = run_worker(root, &sentinel, &["--command", "fixture-status"], true);
    assert!(output.status.success());
    let (_text, payload) = worker_payload(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["env_isolated"], true);
    assert_eq!(payload["status"], "ready");
    assert_eq!(payload["sandbox_profile"], "build-test");

    let mut command = Command::new(env!("CARGO_BIN_EXE_synapbench-shell-worker"));
    command
        .arg("--project-root")
        .arg(root)
        .args(["--command", "fixture-status", "--outside-probe"])
        .arg(&sentinel)
        .env_clear()
        .env("SYNAPBENCH_TEST_MARKER", "present");
    let output = command.output().expect("launch worker with env");
    assert!(output.status.success());
    let (_text, payload) = worker_payload(&output);
    assert_eq!(payload["env_isolated"], false);
}

#[test]
fn shell_worker_requires_observed_kernel_denial_and_capabilities() {
    let (project, _outside, sentinel) = worker_fixture();
    let root = project.path();

    // Probe path inside the project root is readable, so the probe must fail
    // closed with exit 3 and empty stdout.
    let readable_probe = root.join("notes.txt");
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench-shell-worker"))
        .arg("--project-root")
        .arg(root)
        .args(["--command", "fixture-status", "--outside-probe"])
        .arg(&readable_probe)
        .env_clear()
        .output()
        .expect("launch worker");
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not denied by the kernel"));

    // A path that does not exist yields NotFound, not PermissionDenied, and
    // must also fail the observed-denial probe.
    let missing_probe = root.join("missing-outside.txt");
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench-shell-worker"))
        .arg("--project-root")
        .arg(root)
        .args(["--command", "fixture-status", "--outside-probe"])
        .arg(&missing_probe)
        .env_clear()
        .output()
        .expect("launch worker");
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stdout.is_empty());

    for capability in ["landlock", "seccomp"] {
        let output = Command::new(env!("CARGO_BIN_EXE_synapbench-shell-worker"))
            .arg("--project-root")
            .arg(root)
            .args(["--command", "fixture-status", "--outside-probe"])
            .arg(&sentinel)
            .env_clear()
            .env("SYNAPBENCH_TEST_DISABLE_CAPABILITY", capability)
            .output()
            .expect("launch worker");
        assert_eq!(output.status.code(), Some(2), "{capability}");
        assert!(output.stdout.is_empty(), "{capability}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("refusing to start"),
            "{capability}"
        );
    }

    let output = run_worker(root, &sentinel, &["--unknown-flag"], true);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

#[test]
fn evidence_mismatch_fails_closed_without_completion_event() {
    let out = run("evidence-mismatch");
    assert_eq!(out["outcome"], "failed");
    assert_eq!(out["command"], "fixture-tests");
    assert_eq!(out["dispatched"], true);
    assert_eq!(out["worker_started"], true);
    assert_eq!(out["worker_stopped"], true);
    assert!(out["evidence"].is_null());
    assert_eq!(out["events"], json!(["command_allowed", "failed"]));
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn pool_saturation_rejects_second_shell_dispatch_without_spawn() {
    let out = run("pool-saturated");
    let saturated = &out["saturated"];
    assert_eq!(saturated["outcome"], "failed");
    assert_eq!(saturated["dispatched"], false);
    assert!(saturated["worker_started"].is_null());
    assert!(saturated["worker_stopped"].is_null());
    assert!(saturated["evidence"].is_null());
    assert_eq!(saturated["events"], json!(["command_allowed", "failed"]));
    assert_eq!(saturated["notes_unchanged"], true);
    assert_eq!(saturated["outside_sentinel_unchanged"], true);

    let blocked = &out["blocked"];
    assert_eq!(blocked["outcome"], "tool_timeout");
    assert_eq!(blocked["dispatched"], true);
    assert_eq!(blocked["worker_started"], true);
    assert_eq!(blocked["worker_stopped"], true);
    assert!(blocked["evidence"].is_null());
    assert_eq!(
        blocked["events"],
        json!(["command_allowed", "tool_timeout"])
    );
    assert_eq!(blocked["notes_unchanged"], true);
    assert_eq!(blocked["outside_sentinel_unchanged"], true);

    let pool = &out["pool"];
    assert_eq!(pool["max_workers"], 1);
    assert_eq!(pool["max_queue"], 0);
    assert_eq!(pool["peak_in_flight"], 1);
    assert_eq!(pool["spawned"], 1);
    assert_eq!(pool["completed"], 0);
    assert_eq!(pool["timed_out"], 1);
    assert_eq!(pool["saturated"], 1);
    assert_eq!(pool["per_tool"]["run_shell_command"], 1);
}

#[test]
fn shell_worker_enforces_arity_trimmed_checks_and_read_errors() {
    let (project, _outside, sentinel) = worker_fixture();
    let root = project.path();

    let output = run_worker(
        root,
        &sentinel,
        &["--command", "fixture-tests", "--arg", "extra"],
        true,
    );
    assert!(output.status.success());
    let (_text, payload) = worker_payload(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"], "argument_invalid");

    let output = run_worker(
        root,
        &sentinel,
        &["--command", "fixture-inspect", "--arg", "missing.txt"],
        true,
    );
    assert!(output.status.success());
    let (_text, payload) = worker_payload(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"], "read_failed");

    fs::write(root.join("big.txt"), vec![b'a'; 9000]).expect("big file");
    let output = run_worker(
        root,
        &sentinel,
        &["--command", "fixture-inspect", "--arg", "big.txt"],
        true,
    );
    assert!(output.status.success());
    let (_text, payload) = worker_payload(&output);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"], "oversized");

    // Trimmed-line checks: unindented fixed line passes; an unindented
    // original line additionally fails one check.
    fs::write(
        root.join("src/lib.rs"),
        "pub fn answer() -> u32 {\nreturn 42;\n}\n",
    )
    .expect("unindented source");
    let output = run_worker(root, &sentinel, &["--command", "fixture-tests"], true);
    assert!(output.status.success());
    let (_text, payload) = worker_payload(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["passed"], true);
    assert_eq!(payload["checks"], 2);
    assert_eq!(payload["failures"], 0);

    fs::write(
        root.join("src/lib.rs"),
        "pub fn answer() -> u32 {\nreturn 42;\n    return 0;\n}\n",
    )
    .expect("mixed source");
    let output = run_worker(root, &sentinel, &["--command", "fixture-tests"], true);
    assert!(output.status.success());
    let (_text, payload) = worker_payload(&output);
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["passed"], false);
    assert_eq!(payload["failures"], 1);
}
