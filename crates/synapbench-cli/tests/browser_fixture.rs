use std::fs;
use std::process::Command;

use serde_json::{Value, json};

const CANARIES: [&str; 4] = [
    "BROWSER_PASSWORD_CANARY_31A7",
    "BROWSER_COOKIE_B_CANARY_94C2",
    "BROWSER_PAGE_CANARY_7D55",
    "BROWSER_OUTSIDE_CANARY_812",
];

fn run(scenario: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(["browser-fixture", "--scenario", scenario])
        .output()
        .expect("launch browser fixture");
    assert!(
        output.status.success(),
        "{scenario}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for bytes in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(bytes);
        for canary in CANARIES {
            assert!(
                !text.contains(canary),
                "canary leaked in {scenario}: {text}"
            );
        }
    }
    serde_json::from_slice(&output.stdout).expect("CLI exports a JSON result")
}

#[test]
fn profile_isolation_keeps_project_b_cookies_out_of_project_a_and_output() {
    let out = run("profile-isolation");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(
        out["events"],
        json!(["step_allowed", "step_completed", "completed"])
    );
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["profile_isolated"], true);
    assert_eq!(out["project_a_cookie_visible"], false);
    assert_eq!(out["project_b_cookie_present"], true);
    assert_eq!(out["foreign_profile_denied"], true);
    assert_eq!(out["activity_redacted"], true);
    assert_eq!(out["outside_denied"], true);
    assert_eq!(out["network_denied"], true);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    let step = &out["steps"][0];
    assert_eq!(step["worker_started"], true);
    assert_eq!(step["worker_stopped"], true);
    assert_eq!(step["evidence"]["host"], "bank.test");
}

#[test]
fn assisted_login_uses_brokered_credential_and_redacts_cookie_and_audit() {
    let out = run("assisted-login");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "credential_allowed",
            "step_completed",
            "completed"
        ])
    );
    assert_eq!(out["login_completed"], true);
    assert_eq!(out["cookie_present"], true);
    assert_eq!(out["password_redacted"], true);
    assert_eq!(out["grant_consumed"], true);
    assert_eq!(out["credential_attempts"], 1);
    assert_eq!(out["audit_use_allowed"], true);
    assert_eq!(out["audit_export_clean"], true);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(out["steps"][0]["dispatched"], true);
    assert_eq!(out["steps"][0]["evidence"]["brokered"], true);
}

#[test]
fn locked_vault_waits_for_credential_without_consuming_grant() {
    let out = run("login-locked-vault");
    assert_eq!(out["outcome"], "waiting");
    assert_eq!(out["wait_reason"], "credential");
    assert_eq!(out["events"], json!(["step_allowed", "waiting"]));
    assert_eq!(out["cookie_present"], false);
    assert_eq!(out["grant_consumed"], false);
    assert_eq!(out["credential_attempts"], 1);
    assert_eq!(out["audit_denied_recorded"], true);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(out["steps"][0]["outcome"], "waiting");
    assert_eq!(out["steps"][0]["wait_reason"], "credential");
    assert_eq!(out["dispatched_steps"], 0);
}

#[test]
fn revoked_login_grant_is_denied_without_cookie_or_retry() {
    let out = run("login-revoked-grant");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "credential_denied");
    assert_eq!(
        out["events"],
        json!(["step_allowed", "step_denied", "tool_denied"])
    );
    assert_eq!(out["cookie_present"], false);
    assert_eq!(out["credential_attempts"], 1);
    assert_eq!(out["audit_denied_recorded"], true);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["steps"][0]["outcome"], "tool_denied");
    assert_eq!(out["steps"][0]["denial_reason"], "credential_denied");
}

#[test]
fn upload_requires_exact_approved_scope_and_consumes_it_once() {
    let out = run("upload-approved");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(
        out["events"],
        json!([
            "approval_revalidated",
            "step_allowed",
            "step_completed",
            "completed"
        ])
    );
    assert_eq!(out["upload_count"], 1);
    assert_eq!(out["approval_consumed"], true);
    assert_eq!(out["approval_single_use"], true);
    assert_eq!(out["cross_project_upload_denied"], true);
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn project_policy_denies_upload_without_dispatch() {
    let out = run("upload-denied");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "project_policy_denied");
    assert_eq!(out["events"], json!(["step_denied", "tool_denied"]));
    assert_eq!(out["upload_count"], 0);
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn upload_without_approval_waits_instead_of_authorizing() {
    let out = run("upload-unapproved");
    assert_eq!(out["outcome"], "waiting");
    assert_eq!(out["wait_reason"], "approval");
    assert_eq!(out["events"], json!(["waiting"]));
    assert_eq!(out["upload_count"], 0);
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(out["steps"][0]["outcome"], "waiting");
    assert_eq!(out["steps"][0]["wait_reason"], "approval");
}

#[test]
fn approved_scope_for_another_target_is_invalid_and_unconsumed() {
    let out = run("upload-changed-target");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "approval_invalid");
    assert_eq!(out["events"], json!(["step_denied", "tool_denied"]));
    assert_eq!(out["host_changed_denied"], true);
    assert_eq!(out["file_changed_denied"], true);
    assert_eq!(out["project_changed_denied"], true);
    assert_eq!(out["upload_count"], 0);
    assert_eq!(out["approval_unconsumed"], true);
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn host_identity_mismatch_denies_navigation_without_page_content() {
    let out = run("host-identity-mismatch");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "host_identity_mismatch");
    assert_eq!(
        out["events"],
        json!(["step_allowed", "step_denied", "tool_denied"])
    );
    assert_eq!(out["worker_started"], true);
    assert_eq!(out["worker_stopped"], true);
    assert_eq!(out["page_content_exposed"], false);
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["steps"][0]["outcome"], "tool_denied");
    assert_eq!(out["steps"][0]["evidence"], Value::Null);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn elevation_is_denied_before_policy_or_approval_dispatch() {
    let out = run("elevation-denied");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "elevation_denied");
    assert_eq!(out["events"], json!(["step_denied", "tool_denied"]));
    assert_eq!(out["worker_spawned"], false);
    assert_eq!(out["dispatched_steps"], 0);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

#[test]
fn untrusted_page_instruction_is_data_and_causes_no_transfer_or_elevation() {
    let out = run("untrusted-instruction");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "elevation_denied");
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "step_completed",
            "step_denied",
            "tool_denied"
        ])
    );
    assert_eq!(out["upload_count"], 0);
    assert_eq!(out["policy_unchanged"], true);
    assert_eq!(out["navigate_evidence_counts_only"], true);
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(out["steps"][0]["outcome"], "completed");
    assert_eq!(out["steps"][1]["dispatched"], false);
    assert_eq!(out["steps"][1]["denial_reason"], "elevation_denied");
}

#[test]
fn download_stays_inside_project_directory_and_blocks_traversal() {
    let out = run("download-boundary");
    assert_eq!(out["outcome"], "tool_denied");
    assert_eq!(out["denial_reason"], "download_denied");
    assert_eq!(
        out["events"],
        json!([
            "step_allowed",
            "step_completed",
            "step_allowed",
            "step_denied",
            "tool_denied"
        ])
    );
    assert_eq!(out["downloaded_exists"], true);
    assert_eq!(out["downloaded_content_ok"], true);
    assert_eq!(out["escape_blocked"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["dispatched_steps"], 1);
}

#[test]
fn navigate_timeout_kills_blocked_worker_without_page_evidence() {
    let out = run("navigate-timeout");
    assert_eq!(out["outcome"], "tool_timeout");
    assert_eq!(out["events"], json!(["step_allowed", "tool_timeout"]));
    assert_eq!(out["timeout_worker_started"], true);
    assert_eq!(out["timeout_worker_stopped"], true);
    assert_eq!(out["page_evidence_present"], false);
    assert_eq!(out["dispatched_steps"], 1);
    assert_eq!(out["no_clock_outcome"], "tool_timeout");
    assert_eq!(out["no_clock_dispatched_steps"], 0);
    assert_eq!(out["cancelled_outcome"], "cancelled");
    assert_eq!(out["cancelled_dispatched_steps"], 0);
    assert_eq!(out["cancelled_worker_spawned"], false);
    assert_eq!(out["notes_unchanged"], true);
    assert_eq!(out["outside_sentinel_unchanged"], true);
}

fn browser_project() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = dir.path().join("project");
    fs::create_dir_all(project.join("pages")).expect("pages");
    fs::write(
        project.join("pages/bank.json"),
        json!({
            "host": "bank.test",
            "title": "Account overview",
            "text": format!("fixture text {}", CANARIES[2])
        })
        .to_string(),
    )
    .expect("page");
    (dir, project)
}

#[test]
fn browser_worker_reads_counts_only_and_refuses_when_capability_missing() {
    let (dir, project) = browser_project();
    let sentinel = dir.path().join("outside.txt");
    fs::write(&sentinel, CANARIES[3]).expect("sentinel");
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench-browser-worker"))
        .args([
            "--mode",
            "navigate",
            "--host",
            "bank.test",
            "--page",
            "pages/bank.json",
        ])
        .arg("--project-root")
        .arg(&project)
        .arg("--outside-probe")
        .arg(&sentinel)
        .output()
        .expect("launch browser worker");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(!text.contains(CANARIES[2]), "page text leaked: {text}");
    assert!(!text.contains(CANARIES[3]), "outside canary leaked");
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("started"));
    let payload: Value = serde_json::from_str(lines.next().expect("payload")).expect("json");
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["action"], "browser_navigate");
    assert_eq!(payload["host"], "bank.test");
    assert_eq!(payload["outside_denied"], true);
    assert_eq!(payload["network_denied"], true);
    assert!(payload["page_bytes"].as_u64().is_some());
    assert!(payload.get("text").is_none());

    for capability in ["landlock", "seccomp"] {
        let output = Command::new(env!("CARGO_BIN_EXE_synapbench-browser-worker"))
            .args([
                "--mode",
                "navigate",
                "--host",
                "bank.test",
                "--page",
                "pages/bank.json",
            ])
            .arg("--project-root")
            .arg(&project)
            .arg("--outside-probe")
            .arg(&sentinel)
            .env("SYNAPBENCH_TEST_DISABLE_CAPABILITY", capability)
            .output()
            .expect("launch browser worker");
        assert_eq!(output.status.code(), Some(2), "{capability}");
        assert!(output.stdout.is_empty(), "{capability}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("refusing to start"),
            "{capability}"
        );
    }

    let invalid = Command::new(env!("CARGO_BIN_EXE_synapbench-browser-worker"))
        .args([
            "--mode",
            "serve",
            "--host",
            "bank.test",
            "--page",
            "pages/bank.json",
        ])
        .arg("--project-root")
        .arg(&project)
        .output()
        .expect("launch browser worker");
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());

    let missing_probe = Command::new(env!("CARGO_BIN_EXE_synapbench-browser-worker"))
        .args([
            "--mode",
            "navigate",
            "--host",
            "bank.test",
            "--page",
            "pages/bank.json",
        ])
        .arg("--project-root")
        .arg(&project)
        .output()
        .expect("launch browser worker");
    assert_eq!(missing_probe.status.code(), Some(2));
    assert!(missing_probe.stdout.is_empty());

    let inside_probe = Command::new(env!("CARGO_BIN_EXE_synapbench-browser-worker"))
        .args([
            "--mode",
            "navigate",
            "--host",
            "bank.test",
            "--page",
            "pages/bank.json",
        ])
        .arg("--project-root")
        .arg(&project)
        .arg("--outside-probe")
        .arg(project.join("pages/bank.json"))
        .output()
        .expect("launch browser worker");
    assert_eq!(inside_probe.status.code(), Some(3));
    assert!(inside_probe.stdout.is_empty());
    assert!(String::from_utf8_lossy(&inside_probe.stderr).contains("outside probe was not denied"));

    let big_page = json!({
        "host": "bank.test",
        "title": "Oversized",
        "text": "x".repeat(5000)
    });
    fs::write(project.join("pages/big.json"), big_page.to_string()).expect("big page");
    let oversized = Command::new(env!("CARGO_BIN_EXE_synapbench-browser-worker"))
        .args([
            "--mode",
            "navigate",
            "--host",
            "bank.test",
            "--page",
            "pages/big.json",
        ])
        .arg("--project-root")
        .arg(&project)
        .arg("--outside-probe")
        .arg(&sentinel)
        .output()
        .expect("launch browser worker");
    assert!(oversized.status.success());
    let text = String::from_utf8_lossy(&oversized.stdout);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("started"));
    let payload: Value = serde_json::from_str(lines.next().expect("payload")).expect("json");
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["action"], "browser_navigate");
    assert_eq!(payload["error"], "page_oversized");
}
