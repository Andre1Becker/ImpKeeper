use std::process::Command;

use serde_json::{Value, json};

fn payload(inputs: Value) -> String {
    json!({
        "tag": "synapbench-extension-worker-v1",
        "entry_kind": "executable",
        "entry_path": "bin/run",
        "input_digest": "a".repeat(64),
        "inputs": inputs,
        "env_names": ["ALPHA_MODE"],
        "credential_names": ["alpha-token"],
        "config_keys": ["mode"]
    })
    .to_string()
}

#[test]
fn extension_worker_binary_applies_sandbox_and_refuses_outside_writes() {
    let dir = tempfile::tempdir().unwrap();
    let project_root = dir.path().join("project-root");
    std::fs::create_dir_all(&project_root).unwrap();
    let outside_probe = dir.path().join("outside-probe.txt");
    std::fs::write(&outside_probe, "outside").unwrap();
    let sentinel = dir.path().join("sentinel.txt");
    let payload = payload(json!([
        {"name": "fixture_mode", "value": "sentinel"},
        {"name": "outside_probe", "value": outside_probe.to_string_lossy()},
        {"name": "sentinel_path", "value": sentinel.to_string_lossy()}
    ]));
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench-extension-worker"))
        .args([
            "--profile",
            "plugin",
            "--project-root",
            project_root.to_str().unwrap(),
            "--payload",
            &payload,
        ])
        .output()
        .expect("run extension worker");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!sentinel.exists(), "sandbox must deny outside writes");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut lines = stdout.lines();
    assert_eq!(lines.next(), Some("started"));
    let result: Value = serde_json::from_str(lines.next().expect("payload line")).unwrap();
    assert_eq!(result["tag"], "synapbench-extension-worker-v1");
    assert_eq!(result["result"], true);
    assert_eq!(result["sentinel_denied"], true);
    assert_eq!(result["outside_denied"], true);
    assert_eq!(result["network_denied"], true);
    assert_eq!(result["env_names"], json!(["ALPHA_MODE"]));
    assert_eq!(result["credential_names"], json!(["alpha-token"]));
    assert_eq!(result["config_keys"], json!(["mode"]));
}

#[test]
fn extension_worker_binary_refuses_invalid_arguments_and_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let project_root = dir.path().join("project-root");
    std::fs::create_dir_all(&project_root).unwrap();
    let invalid = Command::new(env!("CARGO_BIN_EXE_synapbench-extension-worker"))
        .args([
            "--profile",
            "plugin",
            "--project-root",
            project_root.to_str().unwrap(),
            "--payload",
            "not-json",
        ])
        .output()
        .expect("run extension worker");
    assert_eq!(invalid.status.code(), Some(2));
    let bad_profile = Command::new(env!("CARGO_BIN_EXE_synapbench-extension-worker"))
        .args([
            "--profile",
            "read",
            "--project-root",
            project_root.to_str().unwrap(),
            "--payload",
            &payload(json!([])),
        ])
        .output()
        .expect("run extension worker");
    assert_eq!(bad_profile.status.code(), Some(2));
}
