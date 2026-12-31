//! Setup writes over the product API of a real `impkeeper serve` on loopback
//! (setup contracts, ADR 0194). Synthetic secrets only; no provider request.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const ORIGIN: &str = "http://localhost:1";
const TOKEN: &str = "enroll-token-setup-api-5b2e9d1c";
const PASSPHRASE: &str = "canary-passphrase-4d8a1f6c2e";
const API_KEY: &str = "canary-provider-key-9c3b7e5a1d";
const STEPS: [&str; 5] = [
    "deployment_mode",
    "owner_authentication",
    "vault",
    "agent_profiles",
    "projects",
];

fn secret(path: &Path, text: &str) {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("create")
        .write_all(text.as_bytes())
        .expect("write");
}

fn fixture() -> TempDir {
    let dir = tempdir().expect("dir");
    populate(dir.path());
    dir
}

fn populate(dir: &Path) {
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).expect("mode");
    secret(&dir.join("vault.pass"), PASSPHRASE);
    secret(&dir.join("provider.key"), API_KEY);
    fs::create_dir_all(dir.join("served/app")).expect("served");
    fs::write(dir.join("served/app/report.json"), "{}").expect("report");
}

/// The manifest as `setup.toml`, run through the CLI in `dir`.
fn cli_setup(dir: &Path, manifest: &Value, extra: &[&str]) -> std::process::Output {
    fs::write(
        dir.join("setup.toml"),
        toml::to_string(&toml::Value::try_from(manifest).unwrap()).unwrap(),
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .current_dir(dir)
        .args(["setup", "--manifest", "setup.toml"])
        .args(["--db", "state.db", "--audit-db", "audit.db"])
        .args(extra)
        .output()
        .expect("cli")
}

fn manifest() -> Value {
    json!({
        "version": 1,
        "deployment_mode": "headless",
        "activate": true,
        "owner_authentication": {"enrollment_token_file": "owner.token"},
        "vault": {"file": "vault.bin", "passphrase_file": "vault.pass", "unlock_mode": "manual"},
        "agent_profiles": [{"name": "Helper"}],
        "projects": [{"name": "App", "root": "app", "policy_preset": "standard", "agent_profile": "helper"}],
        "provider": {
            "base_url": "https://api.example.invalid/v1",
            "model": "fixture-model",
            "model_version": "1",
            "account_id": "fixture-account",
            "project": "app",
            "credential_file": "provider.key",
            "consent": true,
        },
    })
}

struct Service {
    child: Child,
    addr: SocketAddr,
    cookie: String,
    csrf: String,
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn http(addr: SocketAddr, request: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    stream.write_all(request.as_bytes()).expect("write");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read");
    let (head, body) = raw.split_once("\r\n\r\n").expect("response");
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, head.to_string(), body.to_string())
}

/// Starts `serve` on the fixture's `state.db` and pairs a fresh owner session.
fn serve(dir: &Path, run: u32, write: bool) -> Service {
    fs::create_dir_all(dir.join("apitokens")).expect("token dir");
    let token_file = dir.join(format!("apitokens/api-{run}.token"));
    let token = format!("{TOKEN}-{run}");
    secret(&token_file, &token);
    let mut command = Command::new(env!("CARGO_BIN_EXE_impkeeper"));
    // Not the database directory: draft paths do not follow the working directory.
    command
        .current_dir(dir.join("served"))
        .args(["serve", "--project", "app", "--db"])
        .arg(dir.join("state.db"))
        .args(["--project-root"])
        .arg(dir.join("served/app"))
        .args(["--report", "report.json"])
        .args(["--base-url", "http://127.0.0.1:1"])
        .args(["--model", "fixture-model", "--model-version", "1"])
        .args(["--poll-millis", "200", "--api-addr", "127.0.0.1:0"])
        .args(["--api-allowed-origin", ORIGIN, "--api-audit-db"])
        .arg(dir.join("audit.db"))
        .arg("--api-enrollment-token-file")
        .arg(&token_file);
    if write {
        command.arg("--api-write");
    }
    let mut child = command.stdout(Stdio::piped()).spawn().expect("serve");
    let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
    let (ready, lines) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        while stdout.read_line(&mut line).is_ok_and(|n| n > 0) {
            if line.contains("product_api_ready") {
                ready.send(line.clone()).ok();
            }
            line.clear();
        }
    });
    let line = lines
        .recv_timeout(Duration::from_secs(30))
        .expect("ready line");
    let ready: Value = serde_json::from_str(&line).expect("ready json");
    let addr = ready["address"].as_str().unwrap().parse().expect("addr");
    let (status, head, body) = http(
        addr,
        &format!(
            "POST /api/v1/auth/enroll HTTP/1.1\r\nHost: localhost\r\nOrigin: {ORIGIN}\r\nX-Enrollment-Token: {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
    );
    assert_eq!(status, 200, "{body}");
    let cookie = head
        .split("impkeeper_session=")
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .expect("cookie")
        .to_string();
    let csrf = serde_json::from_str::<Value>(&body).expect("enroll json")["csrf_token"]
        .as_str()
        .expect("csrf")
        .to_string();
    Service {
        child,
        addr,
        cookie,
        csrf,
    }
}

impl Service {
    fn request(&self, method: &str, path: &str, auth: &str, body: &str) -> (u16, Value) {
        let (status, _, text) = http(
            self.addr,
            &format!(
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\nOrigin: {ORIGIN}\r\n{auth}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        // No answer ever carries a secret.
        for canary in [PASSPHRASE, API_KEY, TOKEN] {
            assert!(!text.contains(canary), "{path}: {text}");
        }
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    fn auth(&self) -> String {
        format!(
            "Cookie: impkeeper_session={}\r\nX-CSRF-Token: {}\r\n",
            self.cookie, self.csrf
        )
    }

    fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        self.request(
            "POST",
            &format!("/api/v1/setup/{path}"),
            &self.auth(),
            &body.to_string(),
        )
    }

    fn step(&self, step: &str, revision: u64, manifest: &Value) -> (u16, Value) {
        self.post(
            &format!("steps/{step}"),
            &json!({"expected_revision": revision, "manifest": manifest}),
        )
    }

    fn activate(&self, revision: u64, manifest: &Value) -> (u16, Value) {
        self.post(
            "activate",
            &json!({"expected_revision": revision, "manifest": manifest}),
        )
    }

    fn progress(&self) -> Value {
        let (status, body) = self.request("GET", "/api/v1/setup", &self.auth(), "");
        assert_eq!(status, 200, "{body}");
        body
    }
}

fn error(status: u16, label: &str) -> (u16, Value) {
    (status, json!({"error": label}))
}

fn keys(body: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = body
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

fn without_created_at(mut value: Value) -> Value {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.remove("created_at");
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    value
}

fn audit_rows(dir: &Path) -> Vec<String> {
    rusqlite::Connection::open(dir.join("audit.db"))
        .expect("audit")
        .prepare(
            "SELECT action || '|' || target || '|' || outcome || '|' || actor || '|' || detail_json
             FROM audit_log ORDER BY seq",
        )
        .expect("prepare")
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

#[test]
fn review_steps_and_activation_follow_the_shared_contract() {
    let dir = fixture();
    let dir = dir.path();
    let manifest = manifest();
    let service = serve(dir, 1, true);

    let (status, review) = service.post("review", &json!({"manifest": manifest}));
    assert_eq!(status, 200, "{review}");
    assert_eq!(keys(&review), ["contract_version", "review", "revision"]);
    assert_eq!(review["contract_version"], 29);
    assert_eq!(review["revision"], 0);
    // The same draft through the CLI's dry run.
    let cli = cli_setup(dir, &manifest, &["--dry-run"]);
    assert!(cli.status.success());
    let cli: Value = serde_json::from_slice(&cli.stdout).expect("json");
    assert_eq!(
        without_created_at(review["review"].clone()),
        without_created_at(cli)
    );
    assert_eq!(service.progress()["phase"], "not_started");
    for file in [
        "owner.token",
        "vault.bin",
        "app",
        "state.db.setup-lock",
        "state.db.provider-route.json",
    ] {
        assert!(!dir.join(file).exists(), "review wrote {file}");
    }

    assert_eq!(
        service.activate(0, &manifest),
        error(409, "missing_step: deployment_mode")
    );
    assert_eq!(
        service.step("vault", 0, &manifest),
        error(409, "step_out_of_order")
    );
    assert!(!dir.join("vault.bin").exists());

    let (status, first) = service.step("deployment_mode", 0, &manifest);
    assert_eq!(status, 200, "{first}");
    assert_eq!(
        keys(&first),
        [
            "audit_incomplete",
            "contract_version",
            "done_steps",
            "missing_steps",
            "phase",
            "revision"
        ]
    );
    assert_eq!(first["revision"], 1);
    assert_eq!(first["phase"], "partial");
    assert_eq!(first["done_steps"], json!(["deployment_mode"]));
    assert_eq!(first["audit_incomplete"], false);

    // A stale revision and a repeated step write nothing.
    assert_eq!(
        service.step("owner_authentication", 0, &manifest),
        error(409, "version_conflict")
    );
    assert_eq!(
        service.step("deployment_mode", 1, &manifest),
        error(409, "step_out_of_order")
    );
    assert!(!dir.join("owner.token").exists());
    // A recorded step is fixed.
    let mut changed = manifest.clone();
    changed["deployment_mode"] = json!("local");
    assert_eq!(
        service.step("owner_authentication", 1, &changed),
        error(409, "setup_conflict: deployment_mode")
    );
    // Another setup run holds the lock.
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(dir.join("state.db.setup-lock"))
        .expect("lock file");
    lock.try_lock().expect("lock");
    assert_eq!(
        service.step("owner_authentication", 1, &manifest),
        error(409, "setup_in_progress")
    );
    drop(lock);

    let (status, issued) = service.step("owner_authentication", 1, &manifest);
    assert_eq!(status, 200, "{issued}");
    let token = fs::read_to_string(dir.join("owner.token")).expect("token");
    let token = token.trim();
    assert!(token.len() >= 16);
    assert!(!issued.to_string().contains(token), "{issued}");

    // A restarted service resumes the partial record.
    drop(service);
    let service = serve(dir, 2, true);
    for (revision, step) in STEPS.iter().enumerate().skip(2) {
        let (status, body) = service.step(step, revision as u64, &manifest);
        assert_eq!(status, 200, "{step}: {body}");
        assert_eq!(body["revision"], revision + 1);
        assert!(!body.to_string().contains(token));
    }
    assert_eq!(service.progress()["phase"], "awaiting_activation");
    assert!(dir.join("vault.bin").is_file() && dir.join("app").is_dir());
    assert!(dir.join("state.db.provider-route.json").is_file());
    assert_eq!(
        service.activate(4, &manifest),
        error(409, "version_conflict")
    );
    let (status, activated) = service.activate(5, &manifest);
    assert_eq!(status, 200, "{activated}");
    assert_eq!(activated["phase"], "activated");
    assert_eq!(service.progress()["phase"], "activated");

    for answer in [
        service.post("review", &json!({"manifest": manifest})),
        service.step("projects", 5, &manifest),
        service.activate(5, &manifest),
    ] {
        assert_eq!(answer, error(409, "already_activated"));
    }

    let rows = audit_rows(dir);
    for path in STEPS
        .map(|step| format!("steps/{step}"))
        .into_iter()
        .chain(["review".to_string(), "activate".to_string()])
    {
        for outcome in ["started", "allowed"] {
            let prefix = format!("policy_change|/api/v1/setup/{path}|{outcome}|");
            assert!(rows.iter().any(|row| row.starts_with(&prefix)), "{prefix}");
        }
    }
    assert!(
        rows.iter()
            .any(|row| row.starts_with("blocked_action|") && row.contains("already_activated"))
    );
    for row in &rows {
        for canary in [PASSPHRASE, API_KEY, TOKEN, token] {
            assert!(!row.contains(canary), "{row}");
        }
    }
}

#[test]
fn refused_requests_echo_nothing_and_write_nothing() {
    let dir = fixture();
    let dir = dir.path();
    let manifest = manifest();
    let service = serve(dir, 1, true);
    let body = json!({"expected_revision": 0, "manifest": manifest}).to_string();
    let path = "/api/v1/setup/steps/deployment_mode";

    for route in ["review", "steps/deployment_mode", "activate"] {
        let query = format!("/api/v1/setup/{route}?x=1");
        assert_eq!(
            service.request("POST", &query, &service.auth(), &body),
            error(400, "invalid_query"),
            "{route}"
        );
    }
    assert_eq!(service.request("POST", path, "", &body).0, 401);
    let cookie = format!("Cookie: impkeeper_session={}\r\n", service.cookie);
    let (status, _) = service.request("POST", path, &cookie, &body);
    assert_eq!(status, 403, "no CSRF token");

    for refused in [
        json!({"manifest": manifest}),
        json!({"expected_revision": 0, "manifest": manifest, "extra": 1}),
        json!({"expected_revision": "0", "manifest": manifest}),
        json!({"expected_revision": 0, "manifest": PASSPHRASE}),
    ] {
        assert_eq!(
            service.post("steps/deployment_mode", &refused),
            error(400, "invalid_body")
        );
    }
    assert_eq!(service.step("first_task", 0, &manifest).0, 404);

    let mut unknown = manifest.clone();
    unknown["vault"]["passphrase"] = json!(PASSPHRASE);
    assert_eq!(
        service.step("deployment_mode", 0, &unknown),
        error(400, "invalid_manifest")
    );
    for canary in [PASSPHRASE, API_KEY] {
        let mut leaking = manifest.clone();
        leaking["agent_profiles"][0]["name"] = json!(canary);
        assert_eq!(
            service.step("deployment_mode", 0, &leaking),
            error(400, "secret_in_manifest")
        );
        assert_eq!(
            service.post("review", &json!({"manifest": leaking})),
            error(400, "secret_in_manifest")
        );
    }
    // The service's enrollment token never reaches the setup code.
    let mut leaking = manifest.clone();
    leaking["agent_profiles"][0]["name"] = json!(format!("{TOKEN}-1"));
    assert_eq!(
        service.step("deployment_mode", 0, &leaking),
        error(400, "invalid_body")
    );
    // A secret-shaped profile name is a validation refusal of the registry.
    let mut shaped = manifest.clone();
    shaped["agent_profiles"][0]["name"] = json!("sk-abcdefghijklmnopqrstuvwxyz012345");
    assert_eq!(
        service.post("review", &json!({"manifest": shaped})),
        error(400, "secret_in_record")
    );
    // The service's own secret files cannot be named as setup secrets, not
    // even through a link: each would be accepted as any other owner-only file.
    std::os::unix::fs::symlink(dir.join("apitokens"), dir.join("alias")).expect("alias");
    for (section, field) in [
        ("provider", "credential_file"),
        ("vault", "passphrase_file"),
        ("owner_authentication", "enrollment_token_file"),
    ] {
        for named in ["apitokens/api-1.token", "alias/api-1.token"] {
            let mut own = manifest.clone();
            own[section][field] = json!(named);
            let refused = error(400, &format!("invalid_path: {field}"));
            assert_eq!(service.post("review", &json!({"manifest": own})), refused);
            assert_eq!(service.step("deployment_mode", 0, &own), refused);
        }
    }
    // The service's own files are out of reach of a project root.
    let mut own = manifest.clone();
    // Only the running service knows this file: the CLI accepts the same root.
    own["projects"][0]["root"] = json!("apitokens");
    assert_eq!(
        service.step("deployment_mode", 0, &own),
        error(400, "invalid_root")
    );
    let cli = cli_setup(dir, &own, &["--dry-run"]);
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(service.progress()["phase"], "not_started");
    for file in ["owner.token", "vault.bin", "app"] {
        assert!(!dir.join(file).exists(), "{file}");
    }
    for row in audit_rows(dir) {
        for canary in [PASSPHRASE, API_KEY, TOKEN] {
            assert!(!row.contains(canary), "{row}");
        }
    }

    // A role other than owner.
    let changed = rusqlite::Connection::open(dir.join("state.db.sessions"))
        .expect("sessions")
        .execute("UPDATE device_sessions SET role = 'member'", [])
        .expect("role");
    assert!(changed > 0);
    for path in ["steps/deployment_mode", "activate"] {
        assert_eq!(
            service.request(
                "POST",
                &format!("/api/v1/setup/{path}"),
                &service.auth(),
                &body
            ),
            error(403, "owner_required"),
            "{path}"
        );
    }
    assert_eq!(
        service.post("review", &json!({"manifest": manifest})),
        error(403, "owner_required")
    );
}

#[test]
fn a_read_only_service_refuses_every_setup_write() {
    let dir = fixture();
    let dir = dir.path();
    let service = serve(dir, 1, false);
    let manifest = manifest();
    for path in ["review", "steps/deployment_mode", "activate"] {
        assert_eq!(
            service.post(path, &json!({"expected_revision": 0, "manifest": manifest})),
            error(403, "route_not_allowed")
        );
    }
    assert_eq!(service.progress()["phase"], "not_started");
}

#[test]
fn an_unwritable_audit_blocks_the_write_and_the_cli_resumes_an_api_record() {
    let dir = fixture();
    let dir = dir.path();
    let manifest = manifest();
    let service = serve(dir, 1, true);
    let audit = rusqlite::Connection::open(dir.join("audit.db")).expect("audit");
    let block = |outcome: &str| {
        audit
            .execute_batch(&format!(
                "DROP TRIGGER IF EXISTS block_setup;
                 CREATE TRIGGER block_setup BEFORE INSERT ON audit_log
                 WHEN NEW.target LIKE '/api/v1/setup/%' AND NEW.outcome = '{outcome}'
                 BEGIN SELECT RAISE(ABORT, 'blocked'); END;"
            ))
            .expect("trigger");
    };

    block("started");
    assert_eq!(
        service.step("deployment_mode", 0, &manifest),
        error(503, "source_unavailable")
    );
    assert_eq!(service.progress()["phase"], "not_started");

    block("allowed");
    let (status, body) = service.step("deployment_mode", 0, &manifest);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["audit_incomplete"], true);
    assert_eq!(body["revision"], 1);
    drop(service);

    let cli = cli_setup(dir, &manifest, &[]);
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let cli: Value = serde_json::from_slice(&cli.stdout).expect("json");
    assert_eq!(cli["state"], "activated");
}

#[test]
fn the_api_resumes_a_record_the_cli_left_partial() {
    let dir = fixture();
    let dir = dir.path();
    let manifest = manifest();
    let service = serve(dir, 1, true);
    let audit = rusqlite::Connection::open(dir.join("audit.db")).expect("audit");
    audit
        .execute_batch(
            "CREATE TRIGGER block_vault BEFORE INSERT ON audit_log
             WHEN NEW.target = 'setup vault'
             BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
        )
        .expect("trigger");
    assert!(!cli_setup(dir, &manifest, &[]).status.success());
    audit
        .execute_batch("DROP TRIGGER block_vault")
        .expect("drop");
    assert_eq!(
        service.progress()["done_steps"],
        json!(["deployment_mode", "owner_authentication"])
    );

    for (revision, step) in STEPS.iter().enumerate().skip(2) {
        let (status, body) = service.step(step, revision as u64, &manifest);
        assert_eq!(status, 200, "{step}: {body}");
    }
    assert_eq!(service.activate(5, &manifest).0, 200);
    assert_eq!(service.progress()["phase"], "activated");
}

#[test]
fn a_response_the_redactor_would_change_is_withheld() {
    let outer = tempdir().expect("dir");
    // The planned paths then hold the service's enrollment token; the draft,
    // with relative paths, does not.
    let dir = outer.path().join(format!("{TOKEN}-1"));
    fs::create_dir(&dir).expect("subdir");
    populate(&dir);
    let service = serve(&dir, 1, true);
    assert_eq!(
        service.post("review", &json!({"manifest": manifest()})),
        error(503, "source_unavailable")
    );
}

/// The CLI's JSON report as the doctor route projects it.
fn projected_doctor(dir: &Path, contract: &Value) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .current_dir(dir)
        .args(["doctor", "--json", "--db"])
        .arg(dir.join("state.db"))
        .output()
        .expect("doctor");
    let mut report: Value = serde_json::from_slice(&output.stdout).expect("report");
    report["doctor_contract_version"] = report["contract_version"].take();
    report["contract_version"] = contract.clone();
    for check in report["checks"].as_array_mut().unwrap() {
        let check = check.as_object_mut().unwrap();
        check.remove("detail");
        check.entry("remediation").or_insert(Value::Null);
    }
    report
}

/// The installation's durable files; SQLite's own side files move with the
/// running service.
fn installation_files(dir: &Path) -> Vec<(&'static str, Option<Vec<u8>>)> {
    [
        "owner.token",
        "vault.pass",
        "vault.bin",
        "provider.key",
        "served/app/report.json",
    ]
    .into_iter()
    .map(|name| (name, fs::read(dir.join(name)).ok()))
    .collect()
}

#[test]
fn the_doctor_route_reports_what_the_cli_doctor_reports() {
    let dir = fixture();
    let output = cli_setup(dir.path(), &manifest(), &[]);
    assert!(output.status.success(), "{output:?}");
    // A real failure: the recorded vault file is gone.
    fs::remove_file(dir.path().join("vault.bin")).unwrap();
    for (run, write) in [(1, true), (2, false)] {
        let service = serve(dir.path(), run, write);
        let contract = service.progress()["contract_version"].clone();
        let before = installation_files(dir.path());
        // A scheduler write can spoil one snapshot; the report is a re-read.
        let mut answers = None;
        for _ in 0..5 {
            let cli = projected_doctor(dir.path(), &contract);
            let (status, body) = service.request("GET", "/api/v1/doctor", &service.auth(), "");
            assert_eq!(status, 200, "{body}");
            let same = body == cli;
            answers = Some((body, cli));
            if same {
                break;
            }
        }
        let (body, cli) = answers.unwrap();
        assert_eq!(body, cli, "write={write}");
        assert_eq!(installation_files(dir.path()), before, "write={write}");
        assert_eq!(body["passed"], false);
        let vault = body["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|check| check["id"] == "doctor.vault")
            .expect("vault check");
        assert_eq!(vault["severity"], "fail");
    }
}
