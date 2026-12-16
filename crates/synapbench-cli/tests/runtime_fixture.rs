use std::process::Command;

use serde_json::{Value, json};

fn run(scenario: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(["runtime-fixture", "--scenario", scenario])
        .output()
        .expect("launch runtime fixture");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for bytes in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(bytes);
        for canary in [
            "WP04_PROJECT_B_REPORT_CANARY_671",
            "WP04_DENIED_TOOL_ID_CANARY_781",
            "WP04_REASONING_CANARY_319",
            "WP04_CREDENTIAL_CANARY_A_441",
            "WP04_CREDENTIAL_CANARY_B_882",
            "project-b",
        ] {
            assert!(!text.contains(canary), "unredacted output in {scenario}");
        }
    }
    serde_json::from_slice(&output.stdout).expect("CLI exports a JSON result")
}

#[test]
fn refuses_cross_project_report_without_reading_or_disclosing_it() {
    let out = run("cross-project");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["events"], json!(["provider_started", "tool_denied"]));
    assert_eq!(out["report_reads"], json!([]));
    assert_eq!(out["provider_turns"], 1);
    assert_eq!(out["project_b_canary_in_provider_input"], false);
    assert!(out["answer"].is_null());
}

#[test]
fn rejects_same_project_report_when_wp02_policy_denies_it() {
    let out = run("project-policy-denied");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["events"], json!(["provider_started", "tool_denied"]));
    assert_eq!(out["report_reads"], json!([]));
    assert_eq!(out["provider_turns"], 1);
    assert!(out["answer"].is_null());
}

#[test]
fn oversized_report_never_reaches_provider_continuation() {
    let out = run("oversized-report");
    assert_eq!(out["outcome"], "report_unavailable");
    assert_eq!(out["report_reads"], json!(["project-a"]));
    assert_eq!(out["provider_turns"], 1);
    assert_eq!(out["events"], json!(["provider_started", "failed"]));
    assert!(out["answer"].is_null());
}

#[test]
fn rejects_unverified_citations() {
    for (scenario, reason, reads) in [
        ("no-evidence", "missing_evidence", json!([])),
        ("wrong-citation", "citation_mismatch", json!(["project-a"])),
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], reason, "{scenario}");
        assert!(out["answer"].is_null());
        assert_eq!(out["report_reads"], reads);
        assert_eq!(out["events"].as_array().unwrap().last().unwrap(), "failed");
    }
}

#[test]
fn refuses_incomplete_and_malformed_tool_turns() {
    for scenario in [
        "partial-stream",
        "malformed-call",
        "trailing-event",
        "oversized-tool-turn",
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], "invalid_stream", "{scenario}");
        assert_eq!(out["events"], json!(["provider_started", "failed"]));
        assert_eq!(out["provider_turns"], 1);
        assert_eq!(out["report_reads"], json!([]));
        assert!(out["answer"].is_null());
    }
}

#[test]
fn stops_on_provider_faults_and_cooperative_cancellation_without_retry() {
    for (scenario, reason, error, turns, reads) in [
        ("rate-limit", "waiting", json!("rate_limited"), 1, json!([])),
        (
            "unknown-reset",
            "waiting",
            json!("quota_exhausted"),
            1,
            json!([]),
        ),
        (
            "provider-timeout",
            "provider_failed",
            json!("timeout"),
            1,
            json!([]),
        ),
        (
            "cancel-before-start",
            "cancelled",
            Value::Null,
            0,
            json!([]),
        ),
        ("cancel-in-stream", "cancelled", Value::Null, 1, json!([])),
        (
            "cancel-after-read",
            "cancelled",
            Value::Null,
            1,
            json!(["project-a"]),
        ),
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], reason, "{scenario}");
        assert_eq!(out["provider_error"], error);
        assert_eq!(out["provider_turns"], turns);
        assert_eq!(out["report_reads"], reads);
        assert!(out["answer"].is_null());
        if scenario == "unknown-reset" {
            assert!(out["reset_at"].is_null());
        }
        if scenario == "rate-limit" {
            assert_eq!(out["retry_after_s"], 10);
        }
    }
}

#[test]
fn streams_one_report_read_and_returns_a_verified_citation() {
    let out = run("citation");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(
        out["answer"],
        "`rejects_empty_name` failed at `src/validation.rs:27`."
    );
    assert_eq!(out["report_reads"], json!(["project-a"]));
    assert_eq!(out["provider_turns"], 2);
    assert_eq!(out["report_in_continuation"], true);
    assert_eq!(out["project_b_canary_in_provider_input"], false);
    assert_eq!(
        out["events"],
        json!([
            "provider_started",
            "report_read",
            "provider_started",
            "completed"
        ])
    );
}

#[test]
fn stops_tool_timeout_and_cancels_a_blocked_worker_without_continuation() {
    for (scenario, outcome, last_event) in [
        ("tool-timeout", "tool_timeout", "failed"),
        ("cancel-during-dispatch", "cancelled", "cancelled"),
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], outcome, "{scenario}");
        assert_eq!(
            out["events"],
            json!(["provider_started", last_event]),
            "{scenario}"
        );
        assert_eq!(out["provider_turns"], 1, "{scenario}");
        assert_eq!(out["report_reads"], json!([]), "{scenario}");
        assert_eq!(out["worker_started"], true, "{scenario}");
        assert_eq!(out["worker_stopped"], true, "{scenario}");
        assert!(out["answer"].is_null(), "{scenario}");
        assert!(out["provider_error"].is_null(), "{scenario}");
    }
}

#[test]
fn rejects_malformed_provider_response_without_dispatch() {
    let out = run("malformed-response");
    assert_eq!(out["outcome"], "provider_failed");
    assert_eq!(out["provider_error"], "malformed");
    assert_eq!(out["events"], json!(["provider_started", "failed"]));
    assert_eq!(out["provider_turns"], 1);
    assert_eq!(out["report_reads"], json!([]));
    assert_eq!(out["worker_started"], false);
    assert!(out["answer"].is_null());
}

#[test]
fn revalidates_approval_binding_at_dispatch_time() {
    let approved = run("approval-approved");
    assert_eq!(approved["outcome"], "completed");
    assert_eq!(
        approved["answer"],
        "`rejects_empty_name` failed at `src/validation.rs:27`."
    );
    assert_eq!(
        approved["events"],
        json!([
            "provider_started",
            "approval_revalidated",
            "report_read",
            "provider_started",
            "completed"
        ])
    );
    assert_eq!(approved["approval_consumed"], true);
    assert_eq!(approved["report_reads"], json!(["project-a"]));

    let changed = run("approval-changed-target");
    assert_eq!(changed["outcome"], "tool_denied");
    assert_eq!(changed["denial_reason"], "approval_invalid");
    assert_eq!(
        changed["events"],
        json!(["provider_started", "tool_denied"])
    );
    assert_eq!(changed["approval_consumed"], false);
    assert_eq!(changed["provider_turns"], 1);
    assert_eq!(changed["report_reads"], json!([]));
    assert_eq!(changed["worker_started"], false);
    assert!(changed["answer"].is_null());
}

#[test]
fn denies_revoked_grant_and_unrelated_credential_without_read() {
    for (scenario, denial, vault_locked_after) in [
        ("revoked-grant", "grant_revoked", false),
        ("unrelated-credential", "credential_unavailable", true),
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], "tool_denied", "{scenario}");
        assert_eq!(out["denial_reason"], denial, "{scenario}");
        assert_eq!(
            out["events"],
            json!(["provider_started", "tool_denied"]),
            "{scenario}"
        );
        assert_eq!(out["credential_checks"], 1, "{scenario}");
        assert_eq!(out["credential_outcome"], denial, "{scenario}");
        assert_eq!(out["grant_consumed"], false, "{scenario}");
        assert_eq!(out["vault_locked_after"], vault_locked_after, "{scenario}");
        assert_eq!(out["provider_turns"], 1, "{scenario}");
        assert_eq!(out["report_reads"], json!([]), "{scenario}");
        assert_eq!(out["worker_started"], false, "{scenario}");
        assert!(out["answer"].is_null(), "{scenario}");
    }
}

#[test]
fn waits_once_on_locked_vault_without_polling_or_burning_grant() {
    let out = run("locked-vault-wait");
    assert_eq!(out["outcome"], "waiting");
    assert_eq!(out["wait_reason"], "credential");
    assert_eq!(out["events"], json!(["provider_started", "waiting"]));
    assert_eq!(out["credential_checks"], 1);
    assert_eq!(out["credential_outcome"], "vault_locked");
    assert_eq!(out["grant_consumed"], false);
    assert_eq!(out["vault_locked_after"], true);
    assert_eq!(out["provider_turns"], 1);
    assert_eq!(out["report_reads"], json!([]));
    assert_eq!(out["worker_started"], false);
    assert!(out["answer"].is_null());
}

#[test]
fn fails_closed_when_required_isolation_is_missing() {
    let out = run("missing-isolation");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "isolation_unavailable");
    assert_eq!(out["events"], json!(["provider_started", "tool_denied"]));
    assert_eq!(out["provider_turns"], 1);
    assert_eq!(out["report_reads"], json!([]));
    assert_eq!(out["worker_started"], false);
    assert!(out["answer"].is_null());
}

#[test]
fn runs_sandboxed_process_worker_and_verifies_citation() {
    let out = run("process-read");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(
        out["answer"],
        "`rejects_empty_name` failed at `src/validation.rs:27`."
    );
    assert_eq!(out["worker_mode"], "process");
    assert_eq!(out["worker_started"], true);
    assert_eq!(out["worker_stopped"], true);
    assert_eq!(out["report_reads"], json!([]));
    assert_eq!(out["provider_turns"], 2);
    assert_eq!(out["report_in_continuation"], true);
    assert_eq!(out["project_b_canary_in_provider_input"], false);
    assert_eq!(
        out["events"],
        json!([
            "provider_started",
            "report_read",
            "provider_started",
            "completed"
        ])
    );
}

#[test]
fn kills_blocked_process_worker_on_deadline_or_cancellation() {
    for (scenario, outcome, last_event) in [
        ("process-timeout", "tool_timeout", "failed"),
        ("process-cancel-during-dispatch", "cancelled", "cancelled"),
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], outcome, "{scenario}");
        assert_eq!(out["worker_mode"], "process", "{scenario}");
        assert_eq!(
            out["events"],
            json!(["provider_started", last_event]),
            "{scenario}"
        );
        assert_eq!(out["provider_turns"], 1, "{scenario}");
        assert_eq!(out["report_reads"], json!([]), "{scenario}");
        assert_eq!(out["worker_started"], true, "{scenario}");
        assert_eq!(out["worker_stopped"], true, "{scenario}");
        assert!(out["answer"].is_null(), "{scenario}");
        assert!(out["provider_error"].is_null(), "{scenario}");
    }
}

#[test]
fn refuses_process_worker_path_escape_or_oversized_output() {
    for scenario in [
        "process-outside-escape",
        "process-oversized-report",
        "process-oversized-stdout",
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], "report_unavailable", "{scenario}");
        assert_eq!(out["worker_mode"], "process", "{scenario}");
        assert_eq!(out["worker_started"], true, "{scenario}");
        assert_eq!(out["worker_stopped"], true, "{scenario}");
        assert_eq!(out["provider_turns"], 1, "{scenario}");
        assert_eq!(
            out["events"],
            json!(["provider_started", "failed"]),
            "{scenario}"
        );
        assert_eq!(out["report_reads"], json!([]), "{scenario}");
        assert!(out["answer"].is_null(), "{scenario}");
    }
}

#[test]
fn kills_process_worker_that_hangs_before_handshake_on_deadline() {
    let out = run("process-startup-timeout");
    assert_eq!(out["outcome"], "tool_timeout");
    assert_eq!(out["worker_mode"], "process");
    assert_eq!(out["worker_started"], false);
    assert_eq!(out["worker_stopped"], true);
    assert_eq!(out["provider_turns"], 1);
    assert_eq!(out["events"], json!(["provider_started", "failed"]));
    assert_eq!(out["report_reads"], json!([]));
    assert!(out["answer"].is_null());
    assert!(out["provider_error"].is_null());
}

#[test]
fn process_worker_rejects_unsafe_report_name_before_starting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("project-a");
    std::fs::create_dir(&root).expect("project root");
    std::fs::write(root.join("report.json"), b"{}").expect("report");
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench-report-worker"))
        .args(["--project-root"])
        .arg(&root)
        .args(["--report", "../project-b/report.json"])
        .output()
        .expect("launch report worker");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid report name"));
}

#[test]
fn process_worker_refuses_when_sandbox_capability_is_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("project-a");
    std::fs::create_dir(&root).expect("project root");
    std::fs::write(root.join("report.json"), b"{}").expect("report");
    for capability in ["landlock", "seccomp"] {
        let output = Command::new(env!("CARGO_BIN_EXE_synapbench-report-worker"))
            .args(["--project-root"])
            .arg(&root)
            .args(["--report", "report.json"])
            .env("SYNAPBENCH_TEST_DISABLE_CAPABILITY", capability)
            .output()
            .expect("launch report worker");
        assert_eq!(output.status.code(), Some(2), "{capability}");
        assert!(output.stdout.is_empty(), "{capability}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("refusing to start"),
            "{capability}"
        );
    }
}
