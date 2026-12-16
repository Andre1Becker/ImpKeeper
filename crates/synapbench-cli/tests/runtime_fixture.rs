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
