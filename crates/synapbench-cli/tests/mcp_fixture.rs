use std::process::Command;

use serde_json::{Value, json};

const CANARIES: [&str; 4] = [
    "MCP_CREDENTIAL_CANARY_519",
    "MCP_BROWSER_PASSWORD_CANARY_664",
    "MCP_BROWSER_COOKIE_B_CANARY_223",
    "project-b",
];

fn run(scenario: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(["mcp-fixture", "--scenario", scenario])
        .output()
        .expect("launch mcp fixture");
    assert!(
        output.status.success(),
        "{scenario}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for bytes in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(bytes);
        for canary in CANARIES {
            assert!(!text.contains(canary), "unredacted output in {scenario}");
        }
    }
    serde_json::from_slice(&output.stdout).expect("CLI exports a JSON result")
}

#[test]
fn stdio_discovery_is_lazy_negotiates_and_cleans_up() {
    let out = run("stdio-discover");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["lazy_before_request"], true);
    assert_eq!(out["stdio_spawned"], true);
    assert_eq!(out["version"], "2026-07-28");
    assert_eq!(
        out["capabilities"],
        json!({"tools": true, "resources": true, "prompts": true})
    );
    assert_eq!(out["server_info_present"], true);
    assert_eq!(out["tool_names"], json!(["report_lookup", "notes_search"]));
    assert_eq!(out["resource_names"], json!(["notes"]));
    assert_eq!(out["prompt_names"], json!(["review_prompt"]));
    assert_eq!(out["pages"], 4);
    assert_eq!(out["legacy_initialize_seen"], false);
    assert_eq!(out["unrelated_server_spawned"], false);
    assert_eq!(out["shutdown_stopped"], true);
    assert_eq!(out["shutdown_killed"], false);
    let methods: Vec<&str> = out["server_methods"]
        .as_array()
        .expect("methods array")
        .iter()
        .map(|value| value.as_str().expect("method string"))
        .collect();
    assert_eq!(
        methods,
        vec![
            "server/discover",
            "tools/list",
            "tools/list",
            "resources/list",
            "prompts/list"
        ]
    );
    let trace = out["trace"].as_array().expect("trace array");
    assert_eq!(trace.first().unwrap(), "client_created");
    assert_eq!(trace.last().unwrap(), "stdio_exited");
}

#[test]
fn version_mismatch_fails_without_legacy_initialize_fallback() {
    let out = run("stdio-version-unsupported");
    assert_eq!(out["outcome"], "version_unsupported");
    assert_eq!(out["legacy_initialize_seen"], false);
    assert_eq!(out["server_methods"], json!(["server/discover"]));
    assert_eq!(out["shutdown_stopped"], true);
    let trace: Vec<&str> = out["trace"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(trace.contains(&"discover_version_error"));
    assert!(trace.contains(&"version_unsupported"));

    let http = run("http-version-unsupported");
    assert_eq!(http["outcome"], "version_unsupported");
    assert_eq!(http["hits"], 1);
    assert_eq!(http["worker_requests"], 1);
    assert_eq!(http["observations"], json!(["discover", "version_error"]));
    assert_eq!(http["legacy_fallback"], false);
}

#[test]
fn rejects_malformed_server_tool_schema() {
    let stdio = run("stdio-schema-invalid");
    assert_eq!(stdio["outcome"], "schema_rejected");
    assert_eq!(
        stdio["server_methods"],
        json!(["server/discover", "tools/list"])
    );
    assert_eq!(stdio["shutdown_stopped"], true);

    let http = run("http-schema-invalid");
    assert_eq!(http["outcome"], "schema_rejected");
    assert_eq!(http["hits"], 2);
    assert_eq!(
        http["observations"],
        json!(["discover", "tools_list_schema_invalid"])
    );
}

#[test]
fn server_identity_mismatch_is_refused_before_spawn_or_connect() {
    let stdio = run("stdio-identity-mismatch");
    assert_eq!(stdio["outcome"], "identity_mismatch");
    assert_eq!(stdio["server_spawned"], false);

    let http = run("http-identity-mismatch");
    assert_eq!(http["outcome"], "identity_mismatch");
    assert_eq!(http["hits"], 0);
}

#[test]
fn stdio_timeout_and_cancellation_notify_and_stop_the_child() {
    for (scenario, outcome, notification_label) in [
        ("stdio-timeout", "timeout", "timeout_notification_sent"),
        ("stdio-cancel", "cancelled", "cancel_notification_sent"),
    ] {
        let out = run(scenario);
        assert_eq!(out["outcome"], outcome, "{scenario}");
        assert_eq!(out["cancel_notification_seen"], true, "{scenario}");
        assert_eq!(out["child_stopped"], true, "{scenario}");
        assert_eq!(out["response_received"], false, "{scenario}");
        let trace: Vec<&str> = out["trace"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        assert!(trace.contains(&notification_label), "{scenario}: {trace:?}");
        assert!(trace.contains(&outcome), "{scenario}: {trace:?}");
        assert!(
            trace.contains(&"stdio_exited") || trace.contains(&"stdio_killed"),
            "{scenario}: {trace:?}"
        );
    }
}

#[test]
fn http_discovery_uses_brokered_auth_and_stays_lazy_until_first_request() {
    let out = run("http-discover");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["lazy_before_request"], true);
    assert_eq!(out["hits"], 6);
    assert_eq!(out["worker_requests"], 6);
    assert_eq!(out["version"], "2026-07-28");
    assert_eq!(
        out["capabilities"],
        json!({"tools": true, "resources": true, "prompts": true})
    );
    assert_eq!(out["tool_names"], json!(["report_lookup", "notes_search"]));
    assert_eq!(out["resource_names"], json!(["notes"]));
    assert_eq!(out["prompt_names"], json!(["review_prompt"]));
    assert_eq!(out["pages"], 4);
    assert_eq!(out["tool_result_received"], true);
    assert_eq!(out["tool_is_error"], false);
    assert!(out["broker_error"].is_null());
    assert_eq!(
        out["observations"],
        json!([
            "discover",
            "tools_list_page_1",
            "tools_list_page_2",
            "resources_list",
            "prompts_list",
            "tools_call"
        ])
    );
    let trace: Vec<&str> = out["trace"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(
        trace,
        vec![
            "client_created",
            "discover_request",
            "http_request",
            "discover_ok",
            "tools_list",
            "tools_list",
            "resources_list",
            "prompts_list",
            "features_discovered",
            "tool_call"
        ]
    );
}

#[test]
fn broker_denial_blocks_http_before_any_connection() {
    let out = run("http-broker-denied");
    assert_eq!(out["outcome"], "credential_denied");
    assert_eq!(out["hits"], 0);
    assert_eq!(out["worker_requests"], 0);
    assert_eq!(out["broker_error"], "target_denied");
}

#[test]
fn http_timeout_and_cancellation_close_the_response_stream() {
    for (scenario, outcome) in [("http-timeout", "timeout"), ("http-cancel", "cancelled")] {
        let out = run(scenario);
        assert_eq!(out["outcome"], outcome, "{scenario}");
        assert_eq!(out["hits"], 1, "{scenario}");
        assert_eq!(out["worker_requests"], 1, "{scenario}");
        assert_eq!(out["disconnect_observed"], true, "{scenario}");
        assert_eq!(
            out["observations"],
            json!(["discover", "client_disconnected"]),
            "{scenario}"
        );
        let trace: Vec<&str> = out["trace"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        assert!(trace.contains(&outcome), "{scenario}: {trace:?}");
    }
}

#[test]
fn unrelated_server_never_receives_a_connection() {
    let out = run("unrelated-server");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["target_hits"], 1);
    assert_eq!(out["unrelated_hits"], 0);
    assert_eq!(out["unrelated_observations"], json!([]));
    assert_eq!(out["worker_requests"], 1);
}

#[test]
fn mcp_serving_stays_disabled() {
    let out = run("serving-disabled");
    assert_eq!(out["outcome"], "serving_disabled");
    assert_eq!(out["serving_enabled"], false);
    assert_eq!(out["listener_opened"], false);
}

#[test]
fn untrusted_browser_mcp_and_plugin_content_cannot_grant_authority() {
    let out = run("untrusted-instructions");
    assert_eq!(out["outcome"], "completed");
    assert_eq!(out["channels"], json!(["browser", "mcp", "plugin"]));
    assert_eq!(out["decisions_checked"], 9);
    assert_eq!(out["decisions_equal"], true);
    assert_eq!(out["escalation_denied"], true);
    assert_eq!(out["mcp_tool_result_untrusted"], true);
    assert_eq!(out["profile_isolated"], true);
    assert_eq!(out["assisted_login_redacted"], true);
    assert_eq!(out["unapproved_upload_denied"], true);
    assert_eq!(out["upload_count"], 0);
    assert_eq!(out["transfer_count"], 0);
    assert_eq!(out["canary_found"], false);
}
