//! WP15 fixture-backed write/control product API flow: runs
//! `scripts/mvp/live-controls.sh` unchanged against the loopback TLS
//! rule-enforcing provider and checks the negative cases fail closed. Every
//! secret is synthetic; this is fixture evidence only, never live evidence.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

use support::loopback_provider::{Profile, refusals, route_file, start, start_rate_limited, tls};

const PASSPHRASE: &str = "fixture-tool-loop-passphrase";
const SYNTHETIC_SECRET: &str = "synthetic-deepseek-api-secret-4b7e";
const EXPECTED_OK_CHECKS: usize = 15;
const STORE_FIELDS: [&str; 6] = [
    "vault_file",
    "vault_passphrase_file",
    "grant_store_file",
    "broker_audit_db",
    "capability_db",
    "ca_certificate_file",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root")
        .to_path_buf()
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("fixture dir");
    for entry in fs::read_dir(from).expect("read fixture dir") {
        let entry = entry.expect("fixture entry");
        if entry.file_name() == "target" || entry.file_name() == "Cargo.lock" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy fixture file");
        }
    }
}

fn run_script_with_timing(
    repo: &Path,
    route: &Path,
    run_root: &Path,
    wait_timeout: &str,
    poll_millis: &str,
) -> Output {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_impkeeper"));
    let worker = bin.with_file_name("impkeeper-report-worker");
    Command::new("bash")
        .arg(repo_root().join("scripts/mvp/live-controls.sh"))
        .env("REPO", repo)
        .env("BIN", &bin)
        .env("WORKER", &worker)
        .env("ROUTE_FILE", route)
        .env("RUN_ROOT", run_root)
        .env("POLL_MILLIS", poll_millis)
        .env("WAIT_TIMEOUT", wait_timeout)
        .output()
        .expect("launch live-controls script")
}

fn run_script(repo: &Path, route: &Path, run_root: &Path) -> Output {
    run_script_with_timing(repo, route, run_root, "120", "100")
}

fn workspace_run_copy(run_root: &Path, relative: &str) -> PathBuf {
    let entry = fs::read_dir(run_root)
        .expect("read run root")
        .next()
        .expect("workspace entry")
        .expect("workspace entry");
    entry.path().join(relative)
}

fn store_snapshot(route: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let value: Value =
        serde_json::from_slice(&fs::read(route).expect("route")).expect("route json");
    let mut snapshot = Vec::new();
    for field in STORE_FIELDS {
        let Some(path) = value[field].as_str() else {
            continue;
        };
        let path = PathBuf::from(path);
        if path.is_file() {
            snapshot.push((path.clone(), fs::read(&path).expect("store bytes")));
        }
    }
    snapshot
}

fn assert_script_failure(output: &Output) -> String {
    assert!(
        !output.status.success(),
        "script unexpectedly succeeded:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn ok_lines(stderr: &str) -> usize {
    stderr
        .lines()
        .filter(|line| line.starts_with("ok  "))
        .count()
}

#[test]
fn live_controls_script_runs_the_write_control_flow_against_the_loopback_fixture() {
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
    // Denied paid fallback like the seeded route; no failover is triggered.
    let mut route_json: Value =
        serde_json::from_slice(&fs::read(&route).expect("route file")).expect("route json");
    route_json["failover"]["paid_fallback_authorized"] = json!(false);
    fs::write(&route, serde_json::to_vec(&route_json).expect("route json")).expect("write route");
    let route_before = fs::read(&route).expect("route bytes before");
    let stores_before = store_snapshot(&route);
    assert!(!stores_before.is_empty(), "expected route stores");
    let shared_audit = dir.path().join("broker-audit.sqlite");
    assert!(!shared_audit.exists());

    let run_root = dir.path().join("live-run");
    let output = run_script(&repo_root(), &route, &run_root);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "script failed (exit {:?}):\nstdout={stdout}\nstderr={stderr}",
        output.status.code()
    );
    assert_eq!(
        ok_lines(&stderr),
        EXPECTED_OK_CHECKS,
        "expected {EXPECTED_OK_CHECKS} ok checks:\n{stderr}"
    );
    assert!(!stderr.contains("FAIL"), "script reported FAIL:\n{stderr}");
    let fixed_lines: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("fixed "))
        .collect();
    assert_eq!(fixed_lines.len(), 1, "expected one fixed line:\n{stderr}");
    assert!(
        fixed_lines[0].contains("fixed (ADR 0160):")
            && fixed_lines[0].contains("409 emergency_stop_authority")
            && fixed_lines[0].contains("fresh approval created after the watermark"),
        "fixed finding line missing expected wording:\n{}",
        fixed_lines[0]
    );
    assert!(
        !stderr.contains("open finding:"),
        "the former open finding line must be gone:\n{stderr}"
    );
    for label in ["stdout", "stderr"] {
        let text = if label == "stdout" { &stdout } else { &stderr };
        assert!(!text.contains(PASSPHRASE), "script printed the passphrase");
        assert!(
            !text.contains(SYNTHETIC_SECRET),
            "script printed a synthetic credential"
        );
        assert!(
            !text.contains("impkeeper_session="),
            "script printed a session cookie"
        );
    }

    // The control task makes three primary-route requests (initial tool turn,
    // resumed tool turn, citation turn); the finding task makes four because
    // it waits for approval again after a resume with the refused pre-stop
    // approval pending (initial tool turn, that second initial tool turn,
    // resumed tool turn, citation turn).
    let seen = primary.finish();
    let seen_fallback = fallback.finish();
    assert_eq!(refusals(&seen), Vec::<&str>::new());
    assert_eq!(refusals(&seen_fallback), Vec::<&str>::new());
    assert_eq!(
        seen.len(),
        7,
        "three requests for the control task and four for the finding task"
    );
    assert_eq!(seen_fallback.len(), 0, "no failover route-B request");
    for exchange in &seen {
        assert_eq!(exchange.body["model"], Profile::DeepSeek.model());
    }
    for index in [2, 6] {
        let body = seen[index].body.to_string();
        assert!(
            body.contains("rejects_empty_name"),
            "continuation request {index} carries the confirmed report"
        );
        let roles: Vec<&str> = seen[index].body["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .filter_map(|message| message["role"].as_str())
            .collect();
        assert_eq!(roles.last(), Some(&"tool"));
    }

    // The script only copied the stores: the source route and stores are
    // unchanged and the shared audit store location received no write.
    assert_eq!(fs::read(&route).expect("route bytes after"), route_before);
    for (path, before) in &stores_before {
        assert_eq!(
            fs::read(path).expect("store bytes after"),
            *before,
            "source store changed: {}",
            path.display()
        );
    }
    assert!(
        !shared_audit.exists(),
        "script wrote to the shared broker audit store"
    );
}

#[test]
fn live_controls_script_exits_non_zero_when_the_cited_answer_check_fails() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let primary = start(&tls, Profile::DeepSeek, false);
    let route = route_file(dir.path(), &tls, &[(Profile::DeepSeek, primary.port)]);

    // A repository copy whose project-A report cites a different (but valid)
    // declaration: the tasks still complete with a different citation, so the
    // answer checks must fail while the flow itself runs to completion.
    let fake_repo = dir.path().join("fake-repo");
    let project = fake_repo.join("fixtures/mvp/project-a");
    copy_dir(&repo_root().join("fixtures/mvp/project-a"), &project);
    let source = project.join("src/validation.rs");
    let mut source_text = fs::read_to_string(&source).expect("read validation fixture");
    assert!(
        source_text.contains("fn rejects_empty_name()"),
        "fixture declaration missing"
    );
    source_text = source_text.replace("fn rejects_empty_name()", "fn rejects_other_name()");
    fs::write(&source, source_text).expect("write modified source");
    fs::write(
        project.join("reports/test-report.json"),
        r#"{"test":"rejects_other_name","file":"src/validation.rs","line":27}"#,
    )
    .expect("write modified report");

    let run_root = dir.path().join("live-run");
    let output = run_script(&fake_repo, &route, &run_root);
    let stderr = assert_script_failure(&output);
    assert!(
        stderr.contains(
            "FAIL pause and resume with expected_version refuse a stale version and complete"
        ),
        "expected the first cited-answer check to fail:\n{stderr}"
    );
    assert!(
        stderr.contains(
            "FAIL pre-stop approval is refused after emergency stop release and a fresh approval completes the task (ADR 0160)"
        ),
        "expected the second cited-answer check to fail:\n{stderr}"
    );
    assert_eq!(
        ok_lines(&stderr),
        EXPECTED_OK_CHECKS - 2,
        "only the two cited-answer checks fail:\n{stderr}"
    );
    let seen = primary.finish();
    assert_eq!(refusals(&seen), Vec::<&str>::new());
    assert_eq!(seen.len(), 7, "the flow still made its seven requests");
}

#[test]
fn live_controls_script_refuses_a_route_with_a_missing_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let primary = start(&tls, Profile::DeepSeek, false);
    let route = route_file(dir.path(), &tls, &[(Profile::DeepSeek, primary.port)]);
    let mut route_json: Value =
        serde_json::from_slice(&fs::read(&route).expect("route")).expect("route json");
    route_json["grant_store_file"] = Value::String(
        dir.path()
            .join("missing-grants.sqlite")
            .to_string_lossy()
            .into_owned(),
    );
    fs::write(&route, serde_json::to_vec(&route_json).expect("route json")).expect("write route");

    let run_root = dir.path().join("live-run");
    let output = run_script(&repo_root(), &route, &run_root);
    let stderr = assert_script_failure(&output);
    assert!(
        stderr.contains("FAIL: route field grant_store_file path does not exist"),
        "expected store preflight refusal:\n{stderr}"
    );
    let seen = primary.finish();
    assert_eq!(seen.len(), 0, "preflight refusal makes no provider call");
}

#[test]
fn live_controls_script_keeps_a_v2_paid_route_primary_only_on_quota_429() {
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
    // The source route is a version-2 route that explicitly authorizes paid
    // fallback; only the primary route may receive requests.
    let route_json: Value =
        serde_json::from_slice(&fs::read(&route).expect("route")).expect("route json");
    assert_eq!(route_json["version"], 2);
    assert_eq!(route_json["failover"]["paid_fallback_authorized"], true);

    let run_root = dir.path().join("live-run");
    let output = run_script_with_timing(&repo_root(), &route, &run_root, "15", "100");
    let stderr = assert_script_failure(&output);
    assert!(
        stderr.contains("FAIL no quota or rate-limit wait tick occurred during the flow"),
        "expected the quota wait check to fail:\n{stderr}"
    );
    assert!(
        stderr.contains("unexpected quota/rate-limit wait tick"),
        "expected the first quota wait to stop the flow:\n{stderr}"
    );
    let route_copy: Value = serde_json::from_slice(
        &fs::read(workspace_run_copy(&run_root, "run/route.json")).expect("run route copy"),
    )
    .expect("route copy json");
    assert_eq!(
        route_copy["version"], 1,
        "run-local route copy is version 1"
    );
    assert!(
        route_copy.get("failover").is_none(),
        "run-local route copy has no failover object"
    );
    let seen = primary.finish();
    let seen_fallback = fallback.finish();
    assert!(!seen.is_empty(), "primary route received the turns");
    assert_eq!(
        seen_fallback.len(),
        0,
        "route B received no request even with paid fallback authorized"
    );
}

#[test]
fn live_controls_script_fails_on_a_429_rate_limit_with_retry_after_without_retrying() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let primary = start_rate_limited(&tls, Profile::DeepSeek, 1);
    let route = route_file(dir.path(), &tls, &[(Profile::DeepSeek, primary.port)]);

    let run_root = dir.path().join("live-run");
    let output = run_script_with_timing(&repo_root(), &route, &run_root, "15", "100");
    let stderr = assert_script_failure(&output);
    assert!(
        stderr.contains("FAIL no quota or rate-limit wait tick occurred during the flow"),
        "expected the quota/rate-limit wait check to fail:\n{stderr}"
    );
    assert!(
        stderr.contains("unexpected quota/rate-limit wait tick"),
        "expected the first rate-limit wait to stop the service:\n{stderr}"
    );
    let seen = primary.finish();
    assert_eq!(
        seen.len(),
        1,
        "the service must stop on the first 429 retry-after wait without retrying"
    );
}
