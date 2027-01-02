//! Real-process tool-loop tests against a loopback TLS provider that enforces
//! the documented chat-completion rules of the two MVP providers. The binary
//! runs `impkeeper run --provider-route` through the vault, broker, consent
//! and HTTPS path. Every secret is synthetic; this is fixture evidence only,
//! never live provider evidence.
//!
//! The rule-enforcing loopback provider harness lives in the shared module
//! `tests/support/loopback_provider.rs`.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};

use support::loopback_provider::*;

#[test]
fn deepseek_tool_loop_completes_under_the_enforced_rules() {
    let seen = complete_loop(Profile::DeepSeek);
    for exchange in &seen {
        assert_eq!(exchange.body["thinking"], json!({"type": "disabled"}));
    }
    assert_eq!(roles(&seen[0]), ["system", "user"]);
    assert_eq!(roles(&seen[1]), ["system", "user", "assistant", "tool"]);
    let assistant = &messages(&seen[1])[2];
    assert_eq!(assistant["content"], PREAMBLE);
    assert_eq!(assistant["tool_calls"][0]["id"], DEEPSEEK_CALL_ID);
    assert_eq!(messages(&seen[1])[3]["tool_call_id"], DEEPSEEK_CALL_ID);
    assert!(seen[1].body.get("tools").is_none());
}

#[test]
fn mistral_tool_loop_completes_under_the_enforced_rules() {
    let seen = complete_loop(Profile::Mistral);
    for exchange in &seen {
        assert!(exchange.body.get("thinking").is_none());
    }
    assert_eq!(messages(&seen[1])[3]["tool_call_id"], MISTRAL_CALL_ID);
}

#[test]
fn long_reasoning_stream_does_not_hit_the_turn_bound() {
    let seen = complete_loop(Profile::Reasoner);
    assert!(seen.iter().all(|e| e.body.get("thinking").is_none()));
}

#[test]
fn quota_handover_to_mistral_sends_a_valid_tool_exchange() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let primary = start(&tls, Profile::DeepSeek, true);
    let fallback = start(&tls, Profile::Mistral, false);
    let route = route_file(
        dir.path(),
        &tls,
        &[
            (Profile::DeepSeek, primary.port),
            (Profile::Mistral, fallback.port),
        ],
    );
    let outcome = run(dir.path(), &route);
    let primary = primary.finish();
    let fallback = fallback.finish();
    assert_eq!(refusals(&primary), Vec::<&str>::new(), "outcome {outcome}");
    assert_eq!(refusals(&fallback), Vec::<&str>::new(), "outcome {outcome}");
    assert_eq!(outcome["outcome"], "completed", "outcome {outcome}");
    assert_eq!(outcome["answer"], ANSWER);
    assert_eq!(primary.len(), 2);
    // The fallback gets only the continuation: the report is not read again.
    assert_eq!(fallback.len(), 1);
    assert_eq!(roles(&fallback[0]), ["system", "user", "assistant", "tool"]);
    assert_eq!(
        messages(&fallback[0])[2]["tool_calls"][0]["id"],
        "synread01"
    );
    assert_eq!(messages(&fallback[0])[3]["tool_call_id"], "synread01");
    assert!(fallback[0].body.get("thinking").is_none());
}

/// The fixture itself must refuse the request shapes the runner sent before.
#[test]
fn fixture_refuses_the_shapes_the_providers_document_as_invalid() {
    let user = json!({"role": "user", "content": "read it"});
    let orphan = json!({"model": "m", "messages": [
        user, {"role": "tool", "content": "{}"},
    ]});
    for profile in [Profile::DeepSeek, Profile::Mistral] {
        assert!(check_rules(profile, &orphan).is_err());
    }
    let exchange = |id: &str| {
        json!({"model": "m", "messages": [
            user,
            {"role": "assistant", "content": "", "tool_calls": [{
                "id": id, "type": "function",
                "function": {"name": "read_test_report", "arguments": "{}"},
            }]},
            {"role": "tool", "content": "{}", "tool_call_id": id},
        ]})
    };
    assert_eq!(
        check_rules(Profile::Mistral, &exchange("synread01")),
        Ok(())
    );
    assert!(check_rules(Profile::Mistral, &exchange(DEEPSEEK_CALL_ID)).is_err());
    let mut thinking = exchange("synread01");
    thinking["tools"] = json!([]);
    assert!(check_rules(Profile::DeepSeek, &thinking).is_err());
    thinking["thinking"] = json!({"type": "disabled"});
    assert_eq!(check_rules(Profile::DeepSeek, &thinking), Ok(()));
    assert!(check_rules(Profile::Mistral, &thinking).is_err());
    let json_mode = json!({"model": "m", "messages": [user],
        "response_format": {"type": "json_object"}});
    assert!(check_rules(Profile::DeepSeek, &json_mode).is_err());
}

/// The owner restart script (`live-restart-run.sh`), run unchanged against the
/// rule-enforcing fixture: injected quota on request 2 with denied paid
/// fallback parks the task after the confirmed read; a fresh service process
/// without injection wakes it and completes the continuation on route A with
/// zero route-B requests. The script is outside the repository; set
/// `IMPKEEPER_LIVE_RESTART_SCRIPT` or place it in the default owner path.
#[test]
fn live_restart_script_runs_unchanged_against_the_loopback_fixture() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root");
    let script = std::env::var_os("IMPKEEPER_LIVE_RESTART_SCRIPT").map_or_else(
        || repo.join("scripts/mvp/live-restart-run.sh"),
        PathBuf::from,
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let primary = start(&tls, Profile::DeepSeek, false);
    let fallback = start(&tls, Profile::Mistral, false);
    let route = route_file(
        dir.path(),
        &tls,
        &[
            (Profile::DeepSeek, primary.port),
            (Profile::Mistral, fallback.port),
        ],
    );
    // Denied paid fallback: the seeded route's authorization value.
    let mut route_json: Value =
        serde_json::from_slice(&fs::read(&route).expect("route file")).expect("route json");
    route_json["failover"]["paid_fallback_authorized"] = json!(false);
    fs::write(&route, serde_json::to_vec(&route_json).expect("route json")).expect("write route");
    let run_root = dir.path().join("live-run");
    let route_before = fs::read(&route).expect("route bytes before");
    let output = Command::new("bash")
        .arg(&script)
        .env("REPO", repo)
        .env("BIN", env!("CARGO_BIN_EXE_impkeeper"))
        .env("ROUTE_FILE", &route)
        .env("RUN_ROOT", &run_root)
        .env("WAIT_TIMEOUT", "90")
        .env("POLL_MILLIS", "200")
        .output()
        .expect("launch live-restart script");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "script failed (exit {:?}):\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        stderr
    );
    let ok_lines = stderr
        .lines()
        .filter(|line| line.starts_with("ok  "))
        .count();
    assert_eq!(ok_lines, 5, "expected five ok checks:\n{stderr}");
    assert!(!stderr.contains("FAIL"), "script reported FAIL:\n{stderr}");

    let seen_primary = primary.finish();
    let seen_fallback = fallback.finish();
    assert_eq!(refusals(&seen_primary), Vec::<&str>::new());
    assert_eq!(refusals(&seen_fallback), Vec::<&str>::new());
    assert_eq!(seen_primary.len(), 2, "tool turn and resumed continuation");
    assert_eq!(
        seen_fallback.len(),
        0,
        "denied paid fallback is never called"
    );
    // The script works on run-local copies: the source route and its store
    // locations receive no runtime writes.
    assert_eq!(
        fs::read(&route).expect("route bytes after"),
        route_before,
        "source route file changed"
    );
    assert!(
        !dir.path().join("broker-audit.sqlite").exists(),
        "script wrote to the shared broker audit store"
    );
    assert_eq!(seen_primary[0].body["model"], Profile::DeepSeek.model());
    assert_eq!(seen_primary[1].body["model"], Profile::DeepSeek.model());
    let roles_second = roles(&seen_primary[1]);
    assert_eq!(roles_second, ["system", "user", "assistant", "tool"]);
    assert!(
        seen_primary[1]
            .body
            .to_string()
            .contains("rejects_empty_name")
    );
}

/// `usage-report --json` over the database a fixture run or service wrote.
fn usage_report(dir: &Path) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args([
            "usage-report",
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--json",
        ])
        .arg("--db")
        .arg(dir.join("orchestrator.sqlite"))
        .output()
        .expect("launch usage-report");
    assert!(
        output.status.success(),
        "usage-report failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("report JSON")
}

/// The loopback provider reports 40 input and 60 output tokens per answered
/// turn; a refused turn reports none.
fn assert_token_totals(report: &Value, turns: u64) {
    let totals = report["token_totals"].as_array().expect("token totals");
    let reported = totals
        .iter()
        .find(|row| row["label"] == "provider_reported")
        .unwrap_or_else(|| panic!("no provider_reported totals: {report}"));
    assert_eq!(reported["records"], turns, "{report}");
    assert_eq!(reported["input_tokens"], 40 * turns, "{report}");
    assert_eq!(reported["output_tokens"], 60 * turns, "{report}");
    for row in totals
        .iter()
        .filter(|row| row["label"] != "provider_reported")
    {
        assert_eq!(row["records"], 0, "{report}");
        assert_eq!(row["input_tokens"], Value::Null, "{report}");
    }
    assert_eq!(report["cost"]["buckets"], json!([]), "{report}");
}

#[test]
fn run_records_provider_usage_for_the_usage_report() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let provider = start(&tls, Profile::DeepSeek, false);
    let route = route_file(dir.path(), &tls, &[(Profile::DeepSeek, provider.port)]);
    let outcome = run(dir.path(), &route);
    provider.finish();
    assert_eq!(outcome["outcome"], "completed", "outcome {outcome}");
    assert!(outcome.get("usage_unrecorded").is_none());
    assert_token_totals(&usage_report(dir.path()), 2);
}

#[test]
fn failover_to_route_b_records_the_usage_of_both_routes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let primary = start(&tls, Profile::DeepSeek, true);
    let fallback = start(&tls, Profile::Mistral, false);
    let route = route_file(
        dir.path(),
        &tls,
        &[
            (Profile::DeepSeek, primary.port),
            (Profile::Mistral, fallback.port),
        ],
    );
    let outcome = run(dir.path(), &route);
    assert_eq!(primary.finish().len(), 2);
    assert_eq!(fallback.finish().len(), 1);
    assert_eq!(outcome["outcome"], "completed", "outcome {outcome}");
    // Route A's answered tool turn and route B's continuation; the quota
    // refusal reports no usage.
    assert_token_totals(&usage_report(dir.path()), 2);
}

#[test]
fn serve_records_provider_usage_for_the_usage_report() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let provider = start(&tls, Profile::Mistral, false);
    let route = route_file(dir.path(), &tls, &[(Profile::Mistral, provider.port)]);
    let root = dir.path().join(PROJECT);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mvp/project-a");
    for file in ["reports/test-report.json", "src/validation.rs"] {
        let target = root.join(file);
        fs::create_dir_all(target.parent().expect("parent")).expect("project dir");
        fs::copy(fixture.join(file), target).expect("project file");
    }
    support::activation::activate_db(&dir.path().join("orchestrator.sqlite"));
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args([
            "serve",
            "--project",
            PROJECT,
            "--task",
            TASK,
            "--goal",
            GOAL,
        ])
        .args(["--report", "reports/test-report.json", "--approve-read"])
        .args(["--max-output-tokens", "1024", "--max-ticks", "1"])
        .args(["--owner", "cli-serve"])
        .arg("--db")
        .arg(dir.path().join("orchestrator.sqlite"))
        .arg("--project-root")
        .arg(&root)
        .arg("--provider-route")
        .arg(&route)
        .output()
        .expect("launch impkeeper serve");
    provider.finish();
    assert!(
        output.status.success(),
        "serve failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_token_totals(&usage_report(dir.path()), 2);
}

const CLI_REPOSITORY_ANSWER: &str = "The file declares rejects_empty_name on line 27.";

fn cli_repository_tool_turn(id: &str, path: &str) -> Vec<u8> {
    let text = json!({
        "id": "ft01-tool-turn",
        "choices": [{"delta": {"content": "I will read the file."}}]
    });
    let call = json!({
        "id": "ft01-tool-turn",
        "choices": [{"delta": {"tool_calls": [{
            "index": 0,
            "id": id,
            "function": {
                "name": "read_repository_file",
                "arguments": json!({"path": path}).to_string(),
            }
        }]}}]
    });
    let finish = json!({"choices": [{"finish_reason": "tool_calls"}]});
    format!("data: {text}\n\ndata: {call}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn cli_text_turn(text: &str) -> Vec<u8> {
    let delta = json!({
        "id": "ft01-answer-turn",
        "choices": [{"delta": {"content": text}}]
    });
    let finish = json!({"choices": [{"finish_reason": "stop"}]});
    format!("data: {delta}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

/// Real `impkeeper run` process over the plain loopback fixture route: the
/// model calls the repository-confined read tool and its scoped result drives
/// the second provider turn to the final answer (FT-01 fixture evidence).
#[test]
fn run_cli_repository_read_tool_turn_completes_over_loopback_fixture() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join(PROJECT);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mvp/project-a");
    for file in ["reports/test-report.json", "src/validation.rs"] {
        let target = root.join(file);
        fs::create_dir_all(target.parent().expect("parent")).expect("project dir");
        fs::copy(fixture.join(file), target).expect("project file");
    }
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(cli_repository_tool_turn("ft01read1", "src/validation.rs")),
        FixtureResponse::sse(cli_text_turn(CLI_REPOSITORY_ANSWER)),
    ]);
    let db = dir.path().join("orchestrator.sqlite");
    support::activation::activate_db(&db);
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args(["run", "--project", PROJECT, "--task", TASK, "--goal", GOAL])
        .args(["--report", "reports/test-report.json", "--approve-read"])
        .args(["--max-output-tokens", "1024"])
        .arg("--db")
        .arg(&db)
        .arg("--project-root")
        .arg(&root)
        .arg("--base-url")
        .arg(server.base_url())
        .args(["--model", "fixture-model", "--model-version", "1"])
        .output()
        .expect("launch impkeeper");
    assert!(
        output.status.success(),
        "run failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let outcome: Value = serde_json::from_slice(&output.stdout).expect("outcome JSON");
    assert_eq!(outcome["outcome"], "completed");
    assert_eq!(outcome["answer"], CLI_REPOSITORY_ANSWER);
    assert_eq!(outcome["tool_dispatched"], true);
    assert_eq!(outcome["provider_turns"], 2);
    assert_eq!(outcome["journal_state"], "confirmed");
    assert_eq!(server.request_count(), 2);
    let requests = server.requests();
    let first = requests[0].body_json().expect("first request body");
    let tools: Vec<&str> = first["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert_eq!(tools, vec!["read_test_report", "read_repository_file"]);
    let second = requests[1].body_json().expect("second request body");
    let second_tools: Vec<&str> = second["tools"]
        .as_array()
        .expect("re-offered tools")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert_eq!(
        second_tools,
        vec!["read_test_report", "read_repository_file"]
    );
    let messages = second["messages"].as_array().expect("messages");
    let last = messages.last().expect("last message");
    assert_eq!(last["role"], "tool");
    assert_eq!(last["tool_call_id"], "ft01read1");
    let content = last["content"].as_str().expect("tool content");
    assert!(content.contains("rejects_empty_name"));
    assert!(content.contains("src/validation.rs"));
}

fn cli_repository_tool_turn_json(id: &str, arguments: Value) -> Vec<u8> {
    let text = json!({
        "id": "ft01b-tool-turn",
        "choices": [{"delta": {"content": "I will read the file."}}]
    });
    let call = json!({
        "id": "ft01b-tool-turn",
        "choices": [{"delta": {"tool_calls": [{
            "index": 0,
            "id": id,
            "function": {
                "name": "read_repository_file",
                "arguments": arguments.to_string(),
            }
        }]}}]
    });
    let finish = json!({"choices": [{"finish_reason": "tool_calls"}]});
    format!("data: {text}\n\ndata: {call}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

/// Real `impkeeper run` process over the plain loopback fixture route: two
/// repository-confined reads in one attempt (the same tool twice, the second a
/// bounded byte range) drive later provider turns to the final answer
/// (FT-01b fixture evidence).
#[test]
fn run_cli_multi_read_tool_turn_completes_over_loopback_fixture() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join(PROJECT);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mvp/project-a");
    for file in ["reports/test-report.json", "src/validation.rs"] {
        let target = root.join(file);
        fs::create_dir_all(target.parent().expect("parent")).expect("project dir");
        fs::copy(fixture.join(file), target).expect("project file");
    }
    let source = fs::read_to_string(root.join("src/validation.rs")).expect("source file");
    let head: String = source.chars().take(10).collect();
    let head_bytes = head.len();
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(cli_repository_tool_turn_json(
            "ft01read1",
            json!({"path": "src/validation.rs"}),
        )),
        FixtureResponse::sse(cli_repository_tool_turn_json(
            "ft01read2",
            json!({"path": "src/validation.rs", "offset": 0, "length": head_bytes}),
        )),
        FixtureResponse::sse(cli_text_turn(CLI_REPOSITORY_ANSWER)),
    ]);
    let db = dir.path().join("orchestrator.sqlite");
    support::activation::activate_db(&db);
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args(["run", "--project", PROJECT, "--task", TASK, "--goal", GOAL])
        .args(["--report", "reports/test-report.json", "--approve-read"])
        .args(["--max-output-tokens", "1024"])
        .arg("--db")
        .arg(&db)
        .arg("--project-root")
        .arg(&root)
        .arg("--base-url")
        .arg(server.base_url())
        .args(["--model", "fixture-model", "--model-version", "1"])
        .output()
        .expect("launch impkeeper");
    assert!(
        output.status.success(),
        "run failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let outcome: Value = serde_json::from_slice(&output.stdout).expect("outcome JSON");
    assert_eq!(outcome["outcome"], "completed");
    assert_eq!(outcome["answer"], CLI_REPOSITORY_ANSWER);
    assert_eq!(outcome["tool_dispatched"], true);
    assert_eq!(outcome["provider_turns"], 3);
    assert_eq!(outcome["journal_state"], "confirmed");
    assert_eq!(server.request_count(), 3);
    let requests = server.requests();
    let third = requests[2].body_json().expect("third request body");
    let tools: Vec<&str> = third["tools"]
        .as_array()
        .expect("re-offered tools")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert_eq!(tools, vec!["read_test_report", "read_repository_file"]);
    let messages = third["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(
        roles,
        vec!["system", "user", "assistant", "tool", "assistant", "tool"]
    );
    assert_eq!(messages[2]["tool_calls"][0]["id"], "ft01read1");
    assert_eq!(messages[3]["tool_call_id"], "ft01read1");
    assert_eq!(messages[4]["tool_calls"][0]["id"], "ft01read2");
    assert_eq!(messages[5]["tool_call_id"], "ft01read2");
    let second_read: Value =
        serde_json::from_str(messages[5]["content"].as_str().expect("tool content"))
            .expect("second read payload");
    assert_eq!(second_read["content"], head.as_str());
    assert_eq!(second_read["truncated"], true);
}
