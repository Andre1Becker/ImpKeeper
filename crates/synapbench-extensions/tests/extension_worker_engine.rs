use serde_json::{Value, json};
use synapbench_extensions::{
    ActivationKind, MAX_MCP_ARGUMENTS_BYTES, MAX_WORKER_INPUT_TOTAL_BYTES,
    MAX_WORKER_INPUT_VALUE_BYTES, MAX_WORKER_INPUTS, MAX_WORKER_TIMEOUT_SECONDS, WorkerInput,
    input_names, manifest_activation_kind, mcp_entry_point, parse_loopback_endpoint,
    parse_manifest_value, validate_mcp_arguments, validate_mcp_call_completion,
    validate_mcp_health_completion, validate_mcp_permission, validate_mcp_timeout,
    validate_mcp_tool_name, validate_mcp_transport, validate_worker_completion,
    validate_worker_config_keys, validate_worker_credential_names, validate_worker_entry,
    validate_worker_env_names, validate_worker_inputs, validate_worker_timeout, worker_entry_point,
    worker_input_digest, worker_payload_json, worker_timeout_cap,
};

fn build_manifest(value: Value) -> synapbench_extensions::Manifest {
    parse_manifest_value(&value).expect("fixture manifest")
}

fn base_manifest(id: &str, extension_type: &str, entry_points: Value) -> Value {
    json!({
        "schema_version": 1,
        "id": id,
        "type": extension_type,
        "version": "0.1.0",
        "name": "Fixture extension",
        "description": "Synthetic fixture extension",
        "license": "Apache-2.0",
        "origin": "archive",
        "compatibility": {"min_extension_contract": 1, "platforms": ["any"]},
        "dependencies": [],
        "entry_points": entry_points,
        "tools": ["runner"],
        "permissions": [
            {"kind": "process", "target": "fixture"},
            {"kind": "mcp", "target": "fixture"},
            {"kind": "env", "target": "ALPHA_MODE"},
            {"kind": "credential", "target": "alpha-token"}
        ],
        "credentials": ["alpha-token"],
        "resource_limits": {"max_context_tokens": 2000, "max_runtime_seconds": 30, "max_memory_mb": 128},
        "config_keys": ["mode"],
        "persistence": "none",
        "activation": {"languages": ["rust"], "phases": [], "roles": []}
    })
}

fn worker_manifest() -> synapbench_extensions::Manifest {
    build_manifest(base_manifest(
        "alpha-runner",
        "tool",
        json!([
            {"kind": "executable", "path": "bin/run"},
            {"kind": "instructions", "path": "SKILL.md"}
        ]),
    ))
}

fn mcp_manifest() -> synapbench_extensions::Manifest {
    build_manifest(base_manifest(
        "alpha-mcp",
        "mcp_server",
        json!([{"kind": "server", "path": "server"}]),
    ))
}

fn input(name: &str, value: &str) -> WorkerInput {
    WorkerInput {
        name: name.to_string(),
        value: value.to_string(),
    }
}

#[test]
fn activation_kind_is_decided_by_type_and_single_entry_point() {
    assert_eq!(
        manifest_activation_kind(&worker_manifest()),
        Some(ActivationKind::Worker)
    );
    assert_eq!(
        manifest_activation_kind(&mcp_manifest()),
        Some(ActivationKind::Mcp)
    );
    assert_eq!(worker_entry_point(&mcp_manifest()), None);
    assert_eq!(mcp_entry_point(&worker_manifest()), None);

    let module_tool = build_manifest(base_manifest(
        "alpha-module",
        "tool",
        json!([{"kind": "module", "path": "module.bin"}]),
    ));
    assert_eq!(manifest_activation_kind(&module_tool), None);
    assert_eq!(worker_entry_point(&module_tool), None);

    let double_entry = build_manifest(base_manifest(
        "alpha-double",
        "plugin",
        json!([
            {"kind": "script", "path": "one.sh"},
            {"kind": "executable", "path": "two.bin"}
        ]),
    ));
    assert_eq!(worker_entry_point(&double_entry), None);
    assert_eq!(manifest_activation_kind(&double_entry), None);

    let script_plugin = build_manifest(base_manifest(
        "alpha-plugin",
        "plugin",
        json!([{"kind": "script", "path": "run.sh"}]),
    ));
    assert_eq!(
        manifest_activation_kind(&script_plugin),
        Some(ActivationKind::Worker)
    );

    let skill = build_manifest(base_manifest(
        "alpha-skill",
        "skill",
        json!([{"kind": "instructions", "path": "SKILL.md"}]),
    ));
    assert_eq!(
        manifest_activation_kind(&skill),
        Some(ActivationKind::Skill)
    );
    let mcp = build_manifest(base_manifest(
        "alpha-mcp",
        "mcp_server",
        json!([{"kind": "server", "path": "server"}]),
    ));
    assert!(validate_mcp_permission(&mcp).is_ok());
    let mut plain_value = base_manifest(
        "alpha-mcp-plain",
        "mcp_server",
        json!([{"kind": "server", "path": "server"}]),
    );
    plain_value["permissions"] = json!([{"kind": "process", "target": "fixture"}]);
    let plain = build_manifest(plain_value);
    assert_eq!(
        validate_mcp_permission(&plain).unwrap_err().label(),
        "extension_mcp_permission"
    );
}

#[test]
fn worker_entry_must_match_the_manifest_entry_point() {
    let manifest = worker_manifest();
    assert!(validate_worker_entry(&manifest, "bin/run").is_ok());
    assert_eq!(
        validate_worker_entry(&manifest, "bin/other")
            .unwrap_err()
            .label(),
        "extension_worker_entry"
    );
    assert_eq!(
        validate_worker_entry(&mcp_manifest(), "server")
            .unwrap_err()
            .label(),
        "extension_worker_entry"
    );
}

#[test]
fn worker_inputs_are_bounded_unique_and_digested_deterministically() {
    let valid = vec![input("b", "two"), input("a", "one")];
    assert!(validate_worker_inputs(&valid).is_ok());
    let digest = worker_input_digest(&valid);
    assert_eq!(digest.len(), 64);
    let reordered = vec![input("a", "one"), input("b", "two")];
    assert_eq!(worker_input_digest(&reordered), digest);
    let changed = vec![input("a", "one"), input("b", "three")];
    assert_ne!(worker_input_digest(&changed), digest);
    assert_eq!(input_names(&valid), vec!["a", "b"]);

    let duplicate = vec![input("a", "one"), input("a", "two")];
    assert_eq!(
        validate_worker_inputs(&duplicate).unwrap_err().label(),
        "extension_worker_input"
    );
    let bad_name = vec![input("bad name", "x")];
    assert_eq!(
        validate_worker_inputs(&bad_name).unwrap_err().label(),
        "extension_worker_input"
    );
    let too_many: Vec<WorkerInput> = (0..=MAX_WORKER_INPUTS)
        .map(|index| input(&format!("k{index}"), "x"))
        .collect();
    assert_eq!(
        validate_worker_inputs(&too_many).unwrap_err().label(),
        "extension_worker_input_limit"
    );
    let big_value = "x".repeat(MAX_WORKER_INPUT_VALUE_BYTES + 1);
    assert_eq!(
        validate_worker_inputs(&[input("k", &big_value)])
            .unwrap_err()
            .label(),
        "extension_worker_input"
    );
    let mut total = Vec::new();
    for index in 0..5 {
        total.push(input(
            &format!("k{index}"),
            &"x".repeat(MAX_WORKER_INPUT_TOTAL_BYTES / 4),
        ));
    }
    assert_eq!(
        validate_worker_inputs(&total).unwrap_err().label(),
        "extension_worker_input_limit"
    );
    let null_value = vec![input("k", "a\0b")];
    assert_eq!(
        validate_worker_inputs(&null_value).unwrap_err().label(),
        "extension_worker_input"
    );
}

#[test]
fn declared_env_credentials_and_config_are_enforced() {
    let manifest = worker_manifest();
    assert!(validate_worker_env_names(&["ALPHA_MODE".to_string()], &manifest).is_ok());
    assert_eq!(
        validate_worker_env_names(&["OTHER_MODE".to_string()], &manifest)
            .unwrap_err()
            .label(),
        "extension_worker_env"
    );
    assert_eq!(
        validate_worker_env_names(
            &["ALPHA_MODE".to_string(), "ALPHA_MODE".to_string()],
            &manifest
        )
        .unwrap_err()
        .label(),
        "extension_worker_env"
    );
    assert!(validate_worker_credential_names(&["alpha-token".to_string()], &manifest).is_ok());
    assert_eq!(
        validate_worker_credential_names(&["beta-token".to_string()], &manifest)
            .unwrap_err()
            .label(),
        "extension_worker_credential"
    );
    assert!(validate_worker_config_keys(&["mode".to_string()], &manifest).is_ok());
    assert_eq!(
        validate_worker_config_keys(&["debug".to_string()], &manifest)
            .unwrap_err()
            .label(),
        "extension_worker_config"
    );
}

#[test]
fn worker_timeout_is_capped_by_manifest_and_host_limits() {
    let manifest = worker_manifest();
    assert_eq!(worker_timeout_cap(&manifest), 30);
    assert!(validate_worker_timeout(30, &manifest).is_ok());
    assert_eq!(
        validate_worker_timeout(31, &manifest).unwrap_err().label(),
        "extension_worker_timeout"
    );
    assert_eq!(
        validate_worker_timeout(0, &manifest).unwrap_err().label(),
        "extension_worker_timeout"
    );
    let mut value = base_manifest(
        "alpha-runner",
        "tool",
        json!([{"kind": "executable", "path": "bin/run"}]),
    );
    value["resource_limits"]["max_runtime_seconds"] = json!(0);
    let unlimited = build_manifest(value);
    assert_eq!(worker_timeout_cap(&unlimited), MAX_WORKER_TIMEOUT_SECONDS);
    assert!(validate_worker_timeout(MAX_WORKER_TIMEOUT_SECONDS, &unlimited).is_ok());
    assert!(validate_worker_timeout(MAX_WORKER_TIMEOUT_SECONDS + 1, &unlimited).is_err());
    let mut long_value = base_manifest(
        "alpha-runner",
        "tool",
        json!([{"kind": "executable", "path": "bin/run"}]),
    );
    long_value["resource_limits"]["max_runtime_seconds"] = json!(3600);
    let capped = build_manifest(long_value);
    assert_eq!(worker_timeout_cap(&capped), MAX_WORKER_TIMEOUT_SECONDS);
}

#[test]
fn worker_payload_is_canonical_and_sorted() {
    let inputs = vec![input("b", "two"), input("a", "one")];
    let digest = worker_input_digest(&inputs);
    let payload = worker_payload_json(
        "executable",
        "bin/run",
        &digest,
        &inputs,
        &["Z_ENV".to_string(), "A_ENV".to_string()],
        &["cred-b".to_string(), "cred-a".to_string()],
        &["mode".to_string()],
    );
    let value: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["tag"], "synapbench-extension-worker-v1");
    assert_eq!(value["entry_kind"], "executable");
    assert_eq!(value["entry_path"], "bin/run");
    assert_eq!(value["input_digest"], digest);
    assert_eq!(value["inputs"][0]["name"], "a");
    assert_eq!(value["inputs"][1]["name"], "b");
    assert_eq!(value["env_names"], json!(["A_ENV", "Z_ENV"]));
    assert_eq!(value["credential_names"], json!(["cred-a", "cred-b"]));
    assert_eq!(value["config_keys"], json!(["mode"]));
    assert!(payload.len() < 4096);
}

#[test]
fn loopback_endpoint_and_transport_validation_follow_the_contract() {
    let endpoint = parse_loopback_endpoint("http://127.0.0.1:8080/mcp").unwrap();
    assert_eq!(endpoint.canonical(), "http://127.0.0.1:8080/mcp");
    assert!(parse_loopback_endpoint("http://localhost:9000/v1/mcp").is_some());
    for invalid in [
        "http://example.com:8080/mcp",
        "https://127.0.0.1:8080/mcp",
        "http://127.0.0.1:0/mcp",
        "http://127.0.0.1:8080/",
        "http://127.0.0.1:8080/mcp?x=1",
        "http://127.0.0.1:8080",
        "http://127.0.0.1:8080/mcp #fragment",
    ] {
        assert!(parse_loopback_endpoint(invalid).is_none(), "{invalid}");
    }
    assert!(validate_mcp_transport("stdio", "synapbench-mcp-fixture-server").is_ok());
    assert!(validate_mcp_transport("stdio", "bad server").is_err());
    assert!(validate_mcp_transport("streamable_http", "http://127.0.0.1:8080/mcp").is_ok());
    assert!(validate_mcp_transport("streamable_http", "http://127.0.0.1:8080/mcp/").is_err());
    assert!(validate_mcp_transport("websocket", "fixture").is_err());
}

#[test]
fn mcp_arguments_tool_names_and_timeout_are_bounded() {
    assert!(validate_mcp_arguments("{\"project\":\"alpha\"}").is_ok());
    assert!(validate_mcp_arguments("null").is_ok());
    assert!(validate_mcp_arguments("[]").is_err());
    assert!(validate_mcp_arguments("not-json").is_err());
    let oversized = format!("{{\"k\":\"{}\"}}", "x".repeat(MAX_MCP_ARGUMENTS_BYTES));
    assert!(validate_mcp_arguments(&oversized).is_err());
    assert!(validate_mcp_tool_name("report_lookup").is_ok());
    assert!(validate_mcp_tool_name("bad tool").is_err());
    let manifest = mcp_manifest();
    assert!(validate_mcp_timeout(30, &manifest).is_ok());
    assert!(validate_mcp_timeout(31, &manifest).is_err());
    assert!(validate_mcp_timeout(0, &manifest).is_err());
}

#[test]
fn completion_labels_fail_closed_on_inconsistent_flags() {
    assert!(validate_worker_completion("ok", "ok", true, true).is_ok());
    assert!(validate_worker_completion("ok", "ok", false, true).is_err());
    assert!(validate_worker_completion("ok", "worker_failed", true, true).is_err());
    assert!(validate_worker_completion("failed", "worker_failed", true, true).is_ok());
    assert!(validate_worker_completion("failed", "worker_failed", true, false).is_err());
    assert!(validate_worker_completion("failed", "worker_unavailable", false, false).is_ok());
    assert!(validate_worker_completion("failed", "worker_unavailable", true, true).is_err());
    assert!(validate_worker_completion("timeout", "worker_timeout", true, true).is_ok());
    assert!(validate_worker_completion("timeout", "worker_timeout", false, false).is_ok());
    assert!(validate_worker_completion("timeout", "worker_timeout", true, false).is_err());
    assert!(validate_worker_completion("cancelled", "worker_cancelled", true, true).is_ok());
    assert!(validate_worker_completion("cancelled", "worker_cancelled", false, false).is_ok());
    assert!(validate_worker_completion("waiting", "credential_locked", false, false).is_ok());
    assert!(validate_worker_completion("waiting", "credential_locked", true, true).is_err());
    assert!(validate_worker_completion("denied", "credential_unavailable", false, false).is_ok());
    assert!(validate_worker_completion("denied", "unknown_label", false, false).is_err());

    assert!(validate_mcp_health_completion("ok", "ok", true, 2).is_ok());
    assert!(validate_mcp_health_completion("ok", "ok", false, 2).is_err());
    assert!(validate_mcp_health_completion("timeout", "mcp_timeout", false, 0).is_ok());
    assert!(validate_mcp_health_completion("timeout", "mcp_cancelled", false, 0).is_err());
    assert!(validate_mcp_health_completion("failed", "mcp_version_unsupported", false, 0).is_ok());
    assert!(validate_mcp_health_completion("ok", "ok", true, 33).is_err());
    assert!(validate_mcp_call_completion("ok", "ok", false, 12).is_ok());
    assert!(validate_mcp_call_completion("ok", "ok", true, 12).is_err());
    assert!(validate_mcp_call_completion("tool_error", "tool_error", true, 12).is_ok());
    assert!(validate_mcp_call_completion("tool_error", "tool_error", false, 12).is_err());
    assert!(validate_mcp_call_completion("failed", "mcp_failed", false, 0).is_ok());
    assert!(validate_mcp_call_completion("denied", "mcp_denied", false, 0).is_ok());
}
