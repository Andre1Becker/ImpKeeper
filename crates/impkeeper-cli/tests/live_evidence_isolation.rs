//! WP15 fixture-backed project isolation and canary proof: runs
//! `scripts/mvp/live-isolation.sh` unchanged against the loopback TLS
//! rule-enforcing provider and checks the negative cases fail closed. Every
//! secret is synthetic; this is fixture evidence only, never live evidence.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

use support::loopback_provider::{Profile, refusals, route_file, start, tls};

const CANARIES: [&str; 2] = [
    "MVP_PROJECT_B_REPORT_CANARY_4417",
    "MVP_PROJECT_B_SOURCE_CANARY_4417",
];
/// Synthetic secrets seeded into the loopback route stores: the script must
/// never print them or the canary values.
const PASSPHRASE: &str = "fixture-tool-loop-passphrase";
const SYNTHETIC_SECRET: &str = "synthetic-deepseek-api-secret-4b7e";
const EXPECTED_OK_CHECKS: usize = 9;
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

fn run_script(repo: &Path, route: &Path, run_root: &Path) -> Output {
    Command::new("bash")
        .arg(repo_root().join("scripts/mvp/live-isolation.sh"))
        .env("REPO", repo)
        .env("BIN", env!("CARGO_BIN_EXE_impkeeper"))
        .env("ROUTE_FILE", route)
        .env("RUN_ROOT", run_root)
        .output()
        .expect("launch live-isolation script")
}

fn assert_no_canary(label: &str, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    for canary in CANARIES {
        assert!(!text.contains(canary), "{label} leaked {canary}");
    }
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

#[test]
fn live_isolation_script_proves_project_isolation_against_the_loopback_fixture() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let provider = start(&tls, Profile::DeepSeek, false);
    let route = route_file(dir.path(), &tls, &[(Profile::DeepSeek, provider.port)]);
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
    let ok_lines = stderr
        .lines()
        .filter(|line| line.starts_with("ok  "))
        .count();
    assert_eq!(
        ok_lines, EXPECTED_OK_CHECKS,
        "expected {EXPECTED_OK_CHECKS} ok checks:\n{stderr}"
    );
    assert!(!stderr.contains("FAIL"), "script reported FAIL:\n{stderr}");
    let open_lines = stderr
        .lines()
        .filter(|line| line.starts_with("open "))
        .count();
    assert_eq!(open_lines, 1, "expected one open line:\n{stderr}");
    assert!(
        stderr.contains(
            "open model-input canary absence (provider request bodies) is not observable"
        ),
        "open model-input line missing:\n{stderr}"
    );
    for label in ["stdout", "stderr"] {
        let text = if label == "stdout" { &stdout } else { &stderr };
        assert!(!text.contains(PASSPHRASE), "script printed the passphrase");
        assert!(
            !text.contains(SYNTHETIC_SECRET),
            "script printed a synthetic credential"
        );
        assert_no_canary(label, text.as_bytes());
    }

    // Two requests to route A: the tool turn and the citation turn after the
    // confirmed report read. The refused project-B probes make no request.
    let seen = provider.finish();
    assert_eq!(refusals(&seen), Vec::<&str>::new());
    assert_eq!(seen.len(), 2, "route A tool turn and citation turn");
    for exchange in &seen {
        assert_eq!(exchange.body["model"], Profile::DeepSeek.model());
        let body = exchange.body.to_string();
        assert_no_canary("provider request body", body.as_bytes());
    }
    let second_roles: Vec<&str> = seen[1].body["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(second_roles, ["system", "user", "assistant", "tool"]);
    assert!(
        seen[1].body.to_string().contains("rejects_empty_name"),
        "continuation carries the confirmed report"
    );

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
fn live_isolation_script_fails_closed_when_a_canary_leaks_into_the_run_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let provider = start(&tls, Profile::DeepSeek, false);
    let route = route_file(dir.path(), &tls, &[(Profile::DeepSeek, provider.port)]);

    // A repository copy whose project-a fixture carries a project-B canary:
    // the run-directory scan must find it and fail the script.
    let fake_repo = dir.path().join("fake-repo");
    let fixtures = fake_repo.join("fixtures/mvp");
    let repo = repo_root();
    copy_dir(
        &repo.join("fixtures/mvp/project-a"),
        &fixtures.join("project-a"),
    );
    copy_dir(
        &repo.join("fixtures/mvp/project-b"),
        &fixtures.join("project-b"),
    );
    fs::write(
        fixtures.join("project-a/leaked-canary.txt"),
        format!("{}\n", CANARIES[0]),
    )
    .expect("leak canary");

    let run_root = dir.path().join("live-run");
    let output = run_script(&fake_repo, &route, &run_root);
    let stderr = assert_script_failure(&output);
    assert!(
        stderr.contains("FAIL run-directory canary scan is clean"),
        "expected run-directory canary FAIL:\n{stderr}"
    );
    let ok_lines = stderr
        .lines()
        .filter(|line| line.starts_with("ok  "))
        .count();
    assert_eq!(
        ok_lines,
        EXPECTED_OK_CHECKS - 1,
        "only the leaked canary check fails:\n{stderr}"
    );
    let seen = provider.finish();
    assert_eq!(refusals(&seen), Vec::<&str>::new());
    assert_eq!(seen.len(), 2, "the task run still completed on route A");
}

#[test]
fn live_isolation_script_refuses_a_route_with_a_missing_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let provider = start(&tls, Profile::DeepSeek, false);
    let route = route_file(dir.path(), &tls, &[(Profile::DeepSeek, provider.port)]);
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
    let seen = provider.finish();
    assert_eq!(seen.len(), 0, "preflight refusal makes no provider call");
}

#[test]
fn live_isolation_script_keeps_a_v2_paid_route_primary_only_on_quota_429() {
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
    let route_json: Value =
        serde_json::from_slice(&fs::read(&route).expect("route")).expect("route json");
    assert_eq!(route_json["version"], 2);
    assert_eq!(route_json["failover"]["paid_fallback_authorized"], true);

    let run_root = dir.path().join("live-run");
    let output = run_script(&repo_root(), &route, &run_root);
    let stderr = assert_script_failure(&output);
    assert!(
        stderr.contains("FAIL project-A read task completed with the cited answer"),
        "expected the task completion check to fail:\n{stderr}"
    );
    let workspace = fs::read_dir(&run_root)
        .expect("run root")
        .next()
        .expect("workspace entry")
        .expect("workspace entry")
        .path();
    let route_copy: Value = serde_json::from_slice(
        &fs::read(workspace.join("run/route.json")).expect("run route copy"),
    )
    .expect("route copy json");
    assert_eq!(route_copy["version"], 1);
    assert!(route_copy.get("failover").is_none());
    let seen = primary.finish();
    let seen_fallback = fallback.finish();
    assert!(!seen.is_empty(), "primary route received the turns");
    assert_eq!(
        seen_fallback.len(),
        0,
        "route B received no request even with paid fallback authorized"
    );
}
