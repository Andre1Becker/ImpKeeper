use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustls::pki_types::PrivatePkcs8KeyDer;
use serde_json::{Value, json};
use synapbench_core::clock::{Clock, FixedClock, SystemClock};
use synapbench_core::ids::DeterministicRandom;
use synapbench_providers::capability::{
    CapabilityRegistry, ConsentDecision, ModelCapabilities, ModelDescriptor,
};
use synapbench_providers::contract::{Modality, ProviderKind};
use synapbench_security::audit::AuditLog;
use synapbench_security::broker::{Grant, GrantStore, TargetRule};
use synapbench_security::vault::{KdfParams, UnlockMode, Vault};

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const ANSWER: &str = "`rejects_empty_name` failed at `src/validation.rs:27`.";
const ACCOUNT: &str = "acct-runner";
const CREDENTIAL_REF: &str = "runner-key";
const MODEL: &str = "fixture-model";
const MODEL_VERSION: &str = "1";
const SECRET: &str = "wp05-cli-broker-secret-77a1";
const PASSPHRASE: &str = "fixture-provider-passphrase";
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");

#[derive(Clone, Copy)]
enum Consent {
    Enabled,
    Disabled,
    Missing,
}

struct TestClock(Arc<FixedClock>);

impl Clock for TestClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

struct RunOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

impl RunOutput {
    fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim()).unwrap_or(Value::Null)
    }
}

fn cli(args: &[String]) -> RunOutput {
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(args)
        .output()
        .expect("launch synapbench");
    RunOutput {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

fn copy_fixture_project(name: &str, dest: &Path) {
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
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mvp")
        .join(name);
    copy_dir(&source, dest);
}

fn project_root(dir: &Path) -> PathBuf {
    let root = dir.join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    copy_fixture_project("project-a", &root);
    root
}

fn create_vault(dir: &Path) -> (PathBuf, PathBuf) {
    let vault_path = dir.join("provider.vault");
    let passphrase_path = dir.join("provider.passphrase");
    fs::write(&passphrase_path, format!("{PASSPHRASE}\n")).expect("passphrase file");
    let clock: Arc<dyn Clock> = Arc::new(TestClock(Arc::new(FixedClock::new(1_000))));
    let mut random = DeterministicRandom::new(11);
    let kdf = KdfParams::fixture(&mut random).expect("kdf fixture");
    let mut vault = Vault::create(
        &vault_path,
        PASSPHRASE.as_bytes(),
        &mut random,
        clock,
        kdf,
        UnlockMode::Manual,
    )
    .expect("vault create");
    vault
        .put_secret(
            PROJECT,
            CREDENTIAL_REF,
            "api_key",
            "CLI credential",
            SECRET.as_bytes(),
        )
        .expect("put secret");
    (vault_path, passphrase_path)
}

fn create_registry(dir: &Path, consent: Consent) -> PathBuf {
    let path = dir.join("capability.sqlite");
    let clock: Arc<dyn Clock> = Arc::new(TestClock(Arc::new(FixedClock::new(1_000))));
    let registry = CapabilityRegistry::open(&path, clock).expect("registry open");
    registry
        .apply_refresh(
            ProviderKind::OpenAiCompatible,
            ACCOUNT,
            "fixture-catalog",
            Ok(vec![ModelDescriptor {
                provider: ProviderKind::OpenAiCompatible,
                account_id: ACCOUNT.into(),
                model_id: MODEL.into(),
                model_version: MODEL_VERSION.into(),
                capabilities: ModelCapabilities {
                    streaming: true,
                    tools: true,
                    modalities: vec![Modality::Text],
                    ..ModelCapabilities::default()
                },
            }]),
        )
        .expect("apply refresh");
    let decision = match consent {
        Consent::Enabled => Some(ConsentDecision::Enabled),
        Consent::Disabled => Some(ConsentDecision::Declined),
        Consent::Missing => None,
    };
    if let Some(decision) = decision {
        registry
            .decide_consent(
                ProviderKind::OpenAiCompatible,
                ACCOUNT,
                MODEL,
                MODEL_VERSION,
                decision,
            )
            .expect("decide consent");
    }
    path
}

fn grant(port: u16, id: &str, one_time: bool) -> Grant {
    Grant {
        id: id.to_string(),
        credential_ref: CREDENTIAL_REF.to_string(),
        project_id: PROJECT.to_string(),
        agent: "synapbench-runner".to_string(),
        tool: "provider".to_string(),
        operation: "generate".to_string(),
        target: TargetRule {
            allowed_hosts: vec!["localhost".to_string()],
            allowed_ports: vec![port],
            allowed_path_prefix: Some("/".to_string()),
            allowed_resolved_ips: vec!["localhost".to_string()],
        },
        task_id: Some(TASK.to_string()),
        workflow: None,
        expires_at: None,
        one_time,
        approval_id: None,
        created_at: 1_000,
        revoked: false,
        consumed: false,
    }
}

struct RouteFixture {
    route_file: PathBuf,
    vault_file: PathBuf,
    passphrase_file: PathBuf,
    grant_store_file: PathBuf,
    broker_audit_db: PathBuf,
    capability_db: PathBuf,
    ca_file: PathBuf,
}

fn prepare_route_fixture(
    dir: &Path,
    port: u16,
    cert_pem: &str,
    consent: Consent,
    grant_one_time: Option<bool>,
) -> RouteFixture {
    let (vault_file, passphrase_file) = create_vault(dir);
    let capability_db = create_registry(dir, consent);
    let grant_store_file = dir.join("grants.sqlite");
    let broker_audit_db = dir.join("broker-audit.sqlite");
    let ca_file = dir.join("provider-ca.pem");
    fs::write(&ca_file, cert_pem).expect("ca file");
    let route_file = dir.join("provider-route.json");
    let route = json!({
        "version": 1,
        "provider": "openai_compatible",
        "base_url": format!("https://localhost:{port}/v1"),
        "model": MODEL,
        "model_version": MODEL_VERSION,
        "account_id": ACCOUNT,
        "credential_ref": CREDENTIAL_REF,
        "vault_file": vault_file,
        "vault_passphrase_file": passphrase_file,
        "grant_store_file": grant_store_file,
        "broker_audit_db": broker_audit_db,
        "capability_db": capability_db,
        "ca_certificate_file": ca_file,
    });
    fs::write(&route_file, serde_json::to_vec(&route).unwrap()).expect("route file");
    if let Some(one_time) = grant_one_time {
        let store = GrantStore::open(&grant_store_file).expect("grant store");
        store
            .insert(&grant(port, "grant-cli", one_time))
            .expect("grant");
    }
    RouteFixture {
        route_file,
        vault_file,
        passphrase_file,
        grant_store_file,
        broker_audit_db,
        capability_db,
        ca_file,
    }
}

struct TlsFixtureServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<Vec<Value>>>,
}

fn start_tls_server(responses: Vec<&'static [u8]>) -> (TlsFixtureServer, String) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind TLS fixture");
    let port = listener.local_addr().expect("fixture addr").port();
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let issued =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("TLS certificate");
    let cert_pem = issued.cert.pem();
    let cert_der = issued.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(issued.signing_key.serialize_der());
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key.into())
            .expect("TLS configuration"),
    );
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        let mut captured = Vec::new();
        let mut next = 0usize;
        let deadline = Instant::now() + Duration::from_secs(20);
        while !stop_thread.load(Ordering::SeqCst) && Instant::now() < deadline {
            match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(false).expect("blocking socket");
                    socket
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .expect("read timeout");
                    socket
                        .set_write_timeout(Some(Duration::from_secs(3)))
                        .expect("write timeout");
                    let connection =
                        rustls::ServerConnection::new(Arc::clone(&config)).expect("TLS server");
                    let mut stream = BufReader::new(rustls::StreamOwned::new(connection, socket));
                    let mut length = 0usize;
                    let mut ok = true;
                    loop {
                        let mut line = String::new();
                        match stream.read_line(&mut line) {
                            Ok(0) | Err(_) => {
                                ok = false;
                                break;
                            }
                            Ok(_) => {}
                        }
                        if let Some(size) =
                            line.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            length = size.trim().parse::<usize>().unwrap_or(0);
                        }
                        if line == "\r\n" {
                            break;
                        }
                    }
                    if !ok {
                        continue;
                    }
                    let mut body = vec![0u8; length];
                    if stream.read_exact(&mut body).is_err() {
                        continue;
                    }
                    captured.push(serde_json::from_slice(&body).unwrap_or(Value::Null));
                    let tls = stream.get_mut();
                    match responses.get(next) {
                        Some(reply) => {
                            next += 1;
                            let _ = tls.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                            );
                            let mid = reply.len() / 2;
                            for chunk in [&reply[..mid], &reply[mid..]] {
                                let _ = write!(tls, "{:x}\r\n", chunk.len());
                                let _ = tls.write_all(chunk);
                                let _ = tls.write_all(b"\r\n");
                            }
                            let _ = tls.write_all(b"0\r\n\r\n");
                            let _ = tls.flush();
                        }
                        None => {
                            let _ = tls.write_all(
                                b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                            let _ = tls.flush();
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::park_timeout(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
        captured
    });
    (
        TlsFixtureServer {
            port,
            stop,
            handle: Some(handle),
        },
        cert_pem,
    )
}

impl TlsFixtureServer {
    fn finish(mut self) -> Vec<Value> {
        self.stop.store(true, Ordering::SeqCst);
        self.handle
            .take()
            .expect("handle")
            .join()
            .expect("server thread")
    }
}

fn run_route_args(db: &Path, root: &Path, route: &Path) -> Vec<String> {
    vec![
        "run".into(),
        "--db".into(),
        db.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--task".into(),
        TASK.into(),
        "--goal".into(),
        GOAL.into(),
        "--project-root".into(),
        root.display().to_string(),
        "--report".into(),
        "reports/test-report.json".into(),
        "--provider-route".into(),
        route.display().to_string(),
        "--owner".into(),
        "cli-runner".into(),
        "--approve-read".into(),
    ]
}

fn assert_secret_absent(label: &str, bytes: &[u8]) {
    for secret in [SECRET, PASSPHRASE] {
        assert!(
            !bytes
                .windows(secret.len())
                .any(|window| window == secret.as_bytes()),
            "{label} leaked a configured secret"
        );
    }
}

fn assert_file_and_wal_clean(label: &str, path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let candidate = format!("{}{}", path.display(), suffix);
        if let Ok(bytes) = fs::read(&candidate) {
            assert_secret_absent(&format!("{label} {candidate}"), &bytes);
        }
    }
}

fn grant_file_value(port: u16) -> Value {
    serde_json::to_value(grant(port, "grant-cli", false)).expect("grant json")
}

#[test]
fn broker_grant_command_adds_lists_revokes_and_refuses_invalid_input() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = dir.path().join("grants.sqlite");
    let audit_db = dir.path().join("audit.sqlite");
    let grant_path = dir.path().join("grant.json");
    fs::write(
        &grant_path,
        serde_json::to_vec(&grant_file_value(8443)).unwrap(),
    )
    .expect("grant file");
    let base = |action: &[&str]| -> Vec<String> {
        let mut args = vec![
            "broker-grant".to_string(),
            "--store".into(),
            store.display().to_string(),
            "--audit-db".into(),
            audit_db.display().to_string(),
        ];
        args.extend(action.iter().map(|value| value.to_string()));
        args
    };

    let added = cli(&base(&["--add", &grant_path.display().to_string()]));
    assert!(
        added.success,
        "add failed: stdout={} stderr={}",
        added.stdout, added.stderr
    );
    let added_json = added.json();
    assert_eq!(added_json["grant"]["id"], "grant-cli");
    assert_eq!(added_json["grant"]["one_time"], false);

    let listed = cli(&base(&["--list"]));
    assert!(listed.success, "list failed: {}", listed.stderr);
    let listed_json = listed.json();
    let grants = listed_json["grants"].as_array().expect("grants array");
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0]["id"], "grant-cli");
    assert_eq!(grants[0]["revoked"], false);

    let duplicate = cli(&base(&["--add", &grant_path.display().to_string()]));
    assert!(!duplicate.success);
    assert!(duplicate.stderr.contains("already exists"));

    let unknown_field = dir.path().join("unknown.json");
    let mut value = grant_file_value(8443);
    value["extra"] = json!(true);
    fs::write(&unknown_field, serde_json::to_vec(&value).unwrap()).unwrap();
    let refused_unknown = cli(&base(&["--add", &unknown_field.display().to_string()]));
    assert!(!refused_unknown.success);

    let mut invalid_target = grant_file_value(8443);
    invalid_target["target"]["allowed_hosts"] = json!([]);
    let invalid_path = dir.path().join("invalid-target.json");
    fs::write(&invalid_path, serde_json::to_vec(&invalid_target).unwrap()).unwrap();
    let refused_target = cli(&base(&["--add", &invalid_path.display().to_string()]));
    assert!(!refused_target.success);

    let symlink_path = dir.path().join("grant-link.json");
    std::os::unix::fs::symlink(&grant_path, &symlink_path).expect("symlink");
    let refused_symlink = cli(&base(&["--add", &symlink_path.display().to_string()]));
    assert!(!refused_symlink.success);

    let oversized = dir.path().join("oversized.json");
    fs::write(&oversized, " ".repeat(17 * 1024)).unwrap();
    let refused_oversized = cli(&base(&["--add", &oversized.display().to_string()]));
    assert!(!refused_oversized.success);

    assert!(!cli(&base(&[])).success);
    assert!(!cli(&base(&["--revoke", "grant-cli", "--list"])).success);
    assert!(!cli(&base(&["--revoke", "missing-grant"])).success);

    let revoked = cli(&base(&["--revoke", "grant-cli"]));
    assert!(revoked.success, "revoke failed: {}", revoked.stderr);
    assert_eq!(revoked.json()["revoked"], "grant-cli");
    let listed = cli(&base(&["--list"]));
    assert_eq!(listed.json()["grants"][0]["revoked"], true);

    let audit = AuditLog::open(&audit_db, Arc::new(SystemClock)).expect("audit");
    let entries = audit.verify_chain().expect("audit chain");
    let actions: Vec<&str> = entries.iter().map(|entry| entry.action.as_str()).collect();
    assert_eq!(actions, vec!["grant_created", "grant_revoked"]);
    for entry in &entries {
        assert_eq!(entry.detail["grant_id"], "grant-cli");
        let text = serde_json::to_string(entry).unwrap();
        assert_secret_absent("grant audit", text.as_bytes());
    }
}

#[test]
fn run_provider_route_completes_with_broker_credentials_over_tls() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = project_root(dir.path());
    let (server, cert_pem) = start_tls_server(vec![TOOL_TURN, CITATION_TURN]);
    let fixture = prepare_route_fixture(
        dir.path(),
        server.port,
        &cert_pem,
        Consent::Enabled,
        Some(false),
    );
    let out = cli(&run_route_args(&db, &root, &fixture.route_file));
    let requests = server.finish();

    assert!(
        out.success,
        "run failed: stdout={} stderr={}",
        out.stdout, out.stderr
    );
    let value = out.json();
    assert_eq!(value["contract_version"], 22);
    assert_eq!(value["project_id"], PROJECT);
    assert_eq!(value["task_id"], TASK);
    assert_eq!(value["outcome"], "completed");
    assert_eq!(value["status"], "completed");
    assert_eq!(value["answer"], ANSWER);
    assert_eq!(value["task_version"], 6);
    assert_eq!(value["checkpoints"], 3);
    assert_eq!(value["checkpoint_version"], 3);
    assert_eq!(value["journal_state"], "confirmed");
    assert_eq!(value["provider_turns"], 2);
    assert_eq!(value["tool_dispatched"], true);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["stream"], true);
    assert_eq!(requests[1]["stream"], true);
    assert_secret_absent("stdout", out.stdout.as_bytes());
    assert_secret_absent("stderr", out.stderr.as_bytes());
    assert_file_and_wal_clean("orchestrator db", &db);
    assert_file_and_wal_clean("broker audit", &fixture.broker_audit_db);
    assert_file_and_wal_clean("grant store", &fixture.grant_store_file);
    assert_file_and_wal_clean("vault", &fixture.vault_file);
    assert_file_and_wal_clean("capability db", &fixture.capability_db);
    let grants = GrantStore::open(&fixture.grant_store_file)
        .unwrap()
        .list()
        .unwrap();
    assert!(!grants[0].consumed, "non-one-time grant stays unconsumed");
}

#[test]
fn run_provider_route_refuses_invalid_inputs_before_database_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = project_root(dir.path());
    let (server, cert_pem) = start_tls_server(vec![]);
    let port = server.port;
    let fixture = prepare_route_fixture(dir.path(), port, &cert_pem, Consent::Enabled, Some(true));
    let db = dir.path().join("must-not-exist.sqlite");
    let baseline = fs::read_to_string(&fixture.route_file).unwrap();

    let run_with = |route: &Path, extra: &[String]| -> RunOutput {
        let mut args = run_route_args(&db, &root, route);
        args.extend(extra.iter().cloned());
        cli(&args)
    };
    let assert_refused = |out: &RunOutput, expected: &str| {
        assert!(!out.success, "expected refusal, stdout={}", out.stdout);
        assert!(
            out.stderr.contains(expected),
            "stderr {:?} lacks {expected:?}",
            out.stderr
        );
        assert!(
            !db.exists(),
            "database must not be created for invalid input: {}",
            out.stderr
        );
    };

    // Missing route file and a directory are route-file errors.
    let missing = dir.path().join("missing-route.json");
    assert_refused(&run_with(&missing, &[]), "provider_route");
    assert_refused(&run_with(dir.path(), &[]), "provider_route");

    // Neither route file nor the loopback trio.
    let mut neither = run_route_args(&db, &root, &fixture.route_file);
    let route_flag = neither
        .iter()
        .position(|arg| arg == "--provider-route")
        .expect("route flag");
    neither.drain(route_flag..route_flag + 2);
    assert_refused(&cli(&neither), "provider_route");

    // Route file combined with the loopback trio.
    let mut combined = run_route_args(&db, &root, &fixture.route_file);
    combined.extend([
        "--base-url".to_string(),
        "http://127.0.0.1:1".to_string(),
        "--model".to_string(),
        MODEL.to_string(),
        "--model-version".to_string(),
        MODEL_VERSION.to_string(),
    ]);
    assert_refused(&cli(&combined), "provider_route");

    // Invalid route file shapes: unknown key, wrong version, wrong provider, bad fields.
    let mut cases: Vec<(String, &'static str)> = Vec::new();
    let mut unknown = serde_json::from_str::<Value>(&baseline).unwrap();
    unknown["extra"] = json!(1);
    cases.push((unknown.to_string(), "provider_route"));
    let mut version = serde_json::from_str::<Value>(&baseline).unwrap();
    version["version"] = json!(2);
    cases.push((version.to_string(), "provider_route"));
    let mut provider = serde_json::from_str::<Value>(&baseline).unwrap();
    provider["provider"] = json!("anthropic");
    cases.push((provider.to_string(), "provider_route"));
    let mut http_url = serde_json::from_str::<Value>(&baseline).unwrap();
    http_url["base_url"] = json!(format!("http://localhost:{port}/v1"));
    cases.push((http_url.to_string(), "invalid run input: base_url"));
    let mut bad_account = serde_json::from_str::<Value>(&baseline).unwrap();
    bad_account["account_id"] = json!("bad account");
    cases.push((bad_account.to_string(), "invalid run input: provider_auth"));
    let mut missing_cap = serde_json::from_str::<Value>(&baseline).unwrap();
    missing_cap["capability_db"] = json!(dir.path().join("absent-capability.sqlite"));
    cases.push((missing_cap.to_string(), "provider_route"));
    let mut colliding = serde_json::from_str::<Value>(&baseline).unwrap();
    colliding["grant_store_file"] = colliding["broker_audit_db"].clone();
    cases.push((colliding.to_string(), "provider_route"));
    for (index, (body, expected)) in cases.iter().enumerate() {
        let path = dir.path().join(format!("route-case-{index}.json"));
        fs::write(&path, body).unwrap();
        assert_refused(&run_with(&path, &[]), expected);
    }

    // Malformed JSON, bad credential_ref and a route-vs-database collision.
    let malformed = dir.path().join("malformed-route.json");
    fs::write(&malformed, "{ not json").unwrap();
    assert_refused(&run_with(&malformed, &[]), "provider_route");
    let mut bad_credential = serde_json::from_str::<Value>(&baseline).unwrap();
    bad_credential["credential_ref"] = json!("bad ref");
    let bad_credential_path = dir.path().join("bad-credential-route.json");
    fs::write(&bad_credential_path, bad_credential.to_string()).unwrap();
    assert_refused(
        &run_with(&bad_credential_path, &[]),
        "invalid run input: provider_auth",
    );
    let mut db_collision = serde_json::from_str::<Value>(&baseline).unwrap();
    db_collision["grant_store_file"] = json!(db);
    let db_collision_path = dir.path().join("db-collision-route.json");
    fs::write(&db_collision_path, db_collision.to_string()).unwrap();
    assert_refused(&run_with(&db_collision_path, &[]), "provider_route");

    // Symlinked route and CA files are refused.
    let route_link = dir.path().join("route-link.json");
    std::os::unix::fs::symlink(&fixture.route_file, &route_link).unwrap();
    assert_refused(&run_with(&route_link, &[]), "provider_route");
    let ca_link = dir.path().join("ca-link.pem");
    std::os::unix::fs::symlink(&fixture.ca_file, &ca_link).unwrap();
    let mut linked_ca = serde_json::from_str::<Value>(&baseline).unwrap();
    linked_ca["ca_certificate_file"] = json!(ca_link);
    let linked_ca_path = dir.path().join("route-linked-ca.json");
    fs::write(&linked_ca_path, linked_ca.to_string()).unwrap();
    assert_refused(&run_with(&linked_ca_path, &[]), "provider_route");

    // Oversized route file.
    let oversized = dir.path().join("oversized-route.json");
    fs::write(&oversized, " ".repeat(17 * 1024)).unwrap();
    assert_refused(&run_with(&oversized, &[]), "provider_route");

    // Missing/symlinked operator files and malformed passphrase or vault files.
    let vault_link = dir.path().join("vault-link.syn");
    std::os::unix::fs::symlink(&fixture.vault_file, &vault_link).unwrap();
    let capability_link = dir.path().join("cap-link.sqlite");
    std::os::unix::fs::symlink(&fixture.capability_db, &capability_link).unwrap();
    let file_cases: Vec<(&str, Value)> = vec![
        ("symlinked-vault", json!({"vault_file": vault_link})),
        (
            "missing-passphrase",
            json!({"vault_passphrase_file": dir.path().join("no-passphrase-file")}),
        ),
        (
            "symlinked-capability",
            json!({"capability_db": capability_link}),
        ),
    ];
    for (label, patch) in file_cases {
        let mut value = serde_json::from_str::<Value>(&baseline).unwrap();
        for (key, replacement) in patch.as_object().unwrap() {
            value[key.as_str()] = replacement.clone();
        }
        let path = dir.path().join(format!("{label}-route.json"));
        fs::write(&path, value.to_string()).unwrap();
        assert_refused(&run_with(&path, &[]), "provider_route");
    }
    let malformed_vault = dir.path().join("malformed-vault.syn");
    fs::write(&malformed_vault, "not a vault document").unwrap();
    let mut malformed_vault_route = serde_json::from_str::<Value>(&baseline).unwrap();
    malformed_vault_route["vault_file"] = json!(malformed_vault);
    let malformed_vault_path = dir.path().join("malformed-vault-route.json");
    fs::write(&malformed_vault_path, malformed_vault_route.to_string()).unwrap();
    let malformed_vault_out = run_with(&malformed_vault_path, &[]);
    assert!(!malformed_vault_out.success);
    assert!(
        malformed_vault_out.stderr.contains("vault open failed"),
        "stderr={}",
        malformed_vault_out.stderr
    );
    assert!(!db.exists());
    for (label, content) in [
        ("control-passphrase", format!("{PASSPHRASE}\u{0001}\n")),
        ("oversized-passphrase", "p".repeat(600)),
    ] {
        let pass_path = dir.path().join(format!("{label}.txt"));
        fs::write(&pass_path, content).unwrap();
        let mut value = serde_json::from_str::<Value>(&baseline).unwrap();
        value["vault_passphrase_file"] = json!(pass_path);
        let route_path = dir.path().join(format!("{label}-route.json"));
        fs::write(&route_path, value.to_string()).unwrap();
        assert_refused(&run_with(&route_path, &[]), "provider_route");
    }

    // Wrong passphrase fails closed without opening the orchestrator database.
    fs::write(&fixture.passphrase_file, "wrong-passphrase-value").unwrap();
    let wrong = run_with(&fixture.route_file, &[]);
    assert!(!wrong.success);
    assert!(
        wrong.stderr.contains("vault unlock failed"),
        "stderr={}",
        wrong.stderr
    );
    assert!(
        !db.exists(),
        "database must not be created on wrong passphrase"
    );
    let grants = GrantStore::open(&fixture.grant_store_file)
        .unwrap()
        .list()
        .unwrap();
    assert!(!grants.is_empty() && !grants.iter().any(|grant| grant.consumed));
    fs::write(&fixture.passphrase_file, format!("{PASSPHRASE}\n")).unwrap();

    let requests = server.finish();
    assert!(requests.is_empty(), "no provider request may be sent");
    drop(fixture.vault_file);
    drop(fixture.passphrase_file);
    drop(fixture.grant_store_file);
    drop(fixture.broker_audit_db);
    drop(fixture.capability_db);
}

#[test]
fn run_provider_route_enforces_registry_consent_without_http_or_grant_spend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = project_root(dir.path());
    let (server, cert_pem) = start_tls_server(vec![]);
    let fixture = prepare_route_fixture(
        dir.path(),
        server.port,
        &cert_pem,
        Consent::Missing,
        Some(true),
    );
    let out = cli(&run_route_args(&db, &root, &fixture.route_file));
    let requests = server.finish();

    assert!(
        out.success,
        "run exits zero for a failed outcome: stdout={} stderr={}",
        out.stdout, out.stderr
    );
    let value = out.json();
    assert_eq!(value["outcome"], "failed");
    assert_eq!(value["reason"], "consent_required");
    assert_eq!(value["provider_turns"], 1);
    assert_eq!(value["journal_state"], Value::Null);
    assert!(
        requests.is_empty(),
        "consent denial must send no HTTP request"
    );
    let grants = GrantStore::open(&fixture.grant_store_file)
        .unwrap()
        .list()
        .unwrap();
    assert_eq!(grants.len(), 1);
    assert!(
        !grants[0].consumed,
        "consent denial must not consume a one-time grant"
    );
    assert_secret_absent("stdout", out.stdout.as_bytes());
    assert_file_and_wal_clean("broker audit", &fixture.broker_audit_db);
}

#[test]
fn serve_provider_route_completes_seeded_task_in_one_tick() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = project_root(dir.path());
    let (server, cert_pem) = start_tls_server(vec![TOOL_TURN, CITATION_TURN]);
    let fixture = prepare_route_fixture(
        dir.path(),
        server.port,
        &cert_pem,
        Consent::Enabled,
        Some(false),
    );
    let args = vec![
        "serve".to_string(),
        "--db".into(),
        db.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--project-root".into(),
        root.display().to_string(),
        "--report".into(),
        "reports/test-report.json".into(),
        "--provider-route".into(),
        fixture.route_file.display().to_string(),
        "--task".into(),
        TASK.into(),
        "--goal".into(),
        GOAL.into(),
        "--max-ticks".into(),
        "1".into(),
        "--approve-read".into(),
        "--owner".into(),
        "cli-serve".into(),
    ];
    let out = cli(&args);
    let requests = server.finish();
    assert!(
        out.success,
        "serve failed: stdout={} stderr={}",
        out.stdout, out.stderr
    );
    let lines: Vec<&str> = out
        .stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(lines.len(), 2, "one tick and one summary line: {lines:?}");
    let tick: Value = serde_json::from_str(lines[0]).expect("tick json");
    let summary: Value = serde_json::from_str(lines[1]).expect("summary json");
    assert_eq!(tick["contract_version"], 22);
    assert_eq!(tick["kind"], "ran");
    assert_eq!(tick["runner"]["contract_version"], 22);
    assert_eq!(tick["runner"]["outcome"], "completed");
    assert_eq!(tick["runner"]["answer"], ANSWER);
    assert_eq!(summary["contract_version"], 22);
    assert_eq!(summary["stop_reason"], "tick_limit");
    assert_eq!(summary["ticks"], 1);
    assert_eq!(summary["completed"], 1);
    assert_eq!(requests.len(), 2);
    assert_secret_absent("serve stdout", out.stdout.as_bytes());
    assert_secret_absent("serve stderr", out.stderr.as_bytes());
    assert_file_and_wal_clean("orchestrator db", &db);
    assert_file_and_wal_clean("broker audit", &fixture.broker_audit_db);
}

fn assert_value_absent(label: &str, bytes: &[u8], value: &str) {
    assert!(
        !bytes
            .windows(value.len())
            .any(|window| window == value.as_bytes()),
        "{label} leaked a configured secret"
    );
}

#[test]
fn run_provider_route_refuses_declined_consent_without_http_or_grant_spend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = project_root(dir.path());
    let (server, cert_pem) = start_tls_server(vec![]);
    let fixture = prepare_route_fixture(
        dir.path(),
        server.port,
        &cert_pem,
        Consent::Disabled,
        Some(true),
    );
    let out = cli(&run_route_args(&db, &root, &fixture.route_file));
    let requests = server.finish();

    assert!(
        out.success,
        "run exits zero for a failed outcome: stdout={} stderr={}",
        out.stdout, out.stderr
    );
    let value = out.json();
    assert_eq!(value["outcome"], "failed");
    assert_eq!(value["reason"], "consent_required");
    assert_eq!(value["provider_turns"], 1);
    assert_eq!(value["journal_state"], Value::Null);
    assert!(
        requests.is_empty(),
        "declined consent must send no HTTP request"
    );
    let grants = GrantStore::open(&fixture.grant_store_file)
        .unwrap()
        .list()
        .unwrap();
    assert_eq!(grants.len(), 1);
    assert!(!grants[0].consumed);
    assert_secret_absent("stdout", out.stdout.as_bytes());
    assert_file_and_wal_clean("broker audit", &fixture.broker_audit_db);
}

#[test]
fn serve_provider_route_refuses_invalid_inputs_before_store_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = project_root(dir.path());
    let (server, cert_pem) = start_tls_server(vec![]);
    let fixture = prepare_route_fixture(dir.path(), server.port, &cert_pem, Consent::Enabled, None);
    let db = dir.path().join("must-not-exist.sqlite");
    let base = |route: Option<&Path>, owner: &str| -> Vec<String> {
        let mut args: Vec<String> = vec![
            "serve".into(),
            "--db".into(),
            db.display().to_string(),
            "--project".into(),
            PROJECT.into(),
            "--project-root".into(),
            root.display().to_string(),
            "--report".into(),
            "reports/test-report.json".into(),
            "--owner".into(),
            owner.into(),
            "--max-ticks".into(),
            "1".into(),
        ];
        if let Some(route) = route {
            args.push("--provider-route".into());
            args.push(route.display().to_string());
        }
        args
    };
    let assert_refused = |out: &RunOutput, expected: &str| {
        assert!(!out.success, "expected refusal, stdout={}", out.stdout);
        assert!(
            out.stderr.contains(expected),
            "stderr {:?} lacks {expected:?}",
            out.stderr
        );
        assert!(!db.exists(), "database must not be created");
    };

    // Neither route file nor the loopback trio.
    assert_refused(&cli(&base(None, "cli-serve")), "provider_route");
    // Route file combined with the loopback trio.
    let mut combined = base(Some(&fixture.route_file), "cli-serve");
    combined.extend([
        "--base-url".to_string(),
        "http://127.0.0.1:1".to_string(),
        "--model".to_string(),
        MODEL.to_string(),
        "--model-version".to_string(),
        MODEL_VERSION.to_string(),
    ]);
    assert_refused(&cli(&combined), "provider_route");
    // Invalid route field before any store opens.
    let baseline = fs::read_to_string(&fixture.route_file).unwrap();
    let mut bad_url = serde_json::from_str::<Value>(&baseline).unwrap();
    bad_url["base_url"] = json!(format!("http://localhost:{}/v1", server.port));
    let bad_url_path = dir.path().join("serve-bad-url.json");
    fs::write(&bad_url_path, bad_url.to_string()).unwrap();
    assert_refused(
        &cli(&base(Some(&bad_url_path), "cli-serve")),
        "invalid service input: base_url",
    );
    // Invalid service field fails before opening or creating any broker store.
    assert_refused(
        &cli(&base(Some(&fixture.route_file), "bad owner")),
        "invalid service input: owner",
    );
    assert!(
        !fixture.grant_store_file.exists() && !fixture.broker_audit_db.exists(),
        "invalid service input must not open broker stores"
    );

    // Product-API path collision with a route store is refused before any open.
    let token_file = dir.path().join("api-enrollment.txt");
    let reauth_file = dir.path().join("api-reauth.txt");
    fs::write(&token_file, "api-enrollment-token-123456").unwrap();
    fs::write(&reauth_file, "api-owner-reauth-secret-123456").unwrap();
    let mut collided = base(Some(&fixture.route_file), "cli-serve");
    collided.extend([
        "--api-addr".to_string(),
        "127.0.0.1:0".to_string(),
        "--api-allowed-origin".to_string(),
        "https://console.example.test".to_string(),
        "--api-audit-db".to_string(),
        fixture.broker_audit_db.display().to_string(),
        "--api-enrollment-token-file".to_string(),
        token_file.display().to_string(),
        "--api-owner-reauth-file".to_string(),
        reauth_file.display().to_string(),
        "--api-write".to_string(),
    ]);
    assert_refused(&cli(&collided), "invalid service input: provider_route");
    assert!(
        !fixture.broker_audit_db.exists(),
        "colliding API audit path must not open the broker audit database"
    );

    // A Unix socket path colliding with a route store is refused as provider_route.
    let socket_dir = dir.path().join("socket-dir");
    fs::create_dir_all(&socket_dir).unwrap();
    let mut collided_socket = base(Some(&fixture.route_file), "cli-serve");
    collided_socket.extend([
        "--api-unix-socket".to_string(),
        fixture.grant_store_file.display().to_string(),
        "--api-allowed-origin".to_string(),
        "https://console.example.test".to_string(),
        "--api-audit-db".to_string(),
        socket_dir.join("api-audit.db").display().to_string(),
        "--api-enrollment-token-file".to_string(),
        token_file.display().to_string(),
        "--api-owner-reauth-file".to_string(),
        reauth_file.display().to_string(),
    ]);
    assert_refused(
        &cli(&collided_socket),
        "invalid service input: provider_route",
    );

    let requests = server.finish();
    assert!(requests.is_empty());
}

#[test]
fn serve_provider_route_consent_missing_and_declined_fail_without_http() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = project_root(dir.path());
    let (server, cert_pem) = start_tls_server(vec![]);
    for (label, consent) in [
        ("missing", Consent::Missing),
        ("declined", Consent::Disabled),
    ] {
        let sub = dir.path().join(label);
        fs::create_dir_all(&sub).unwrap();
        let db = sub.join("cli.sqlite");
        let fixture = prepare_route_fixture(&sub, server.port, &cert_pem, consent, Some(true));
        let args = vec![
            "serve".to_string(),
            "--db".into(),
            db.display().to_string(),
            "--project".into(),
            PROJECT.into(),
            "--project-root".into(),
            root.display().to_string(),
            "--report".into(),
            "reports/test-report.json".into(),
            "--provider-route".into(),
            fixture.route_file.display().to_string(),
            "--task".into(),
            TASK.into(),
            "--goal".into(),
            GOAL.into(),
            "--max-ticks".into(),
            "1".into(),
            "--approve-read".into(),
            "--owner".into(),
            "cli-serve".into(),
        ];
        let out = cli(&args);
        assert!(
            out.success,
            "serve exits zero for a failed outcome: stdout={} stderr={}",
            out.stdout, out.stderr
        );
        let lines: Vec<&str> = out
            .stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        assert_eq!(lines.len(), 2, "one tick and one summary: {lines:?}");
        let tick: Value = serde_json::from_str(lines[0]).unwrap();
        let summary: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(tick["contract_version"], 22);
        assert_eq!(tick["kind"], "ran");
        assert_eq!(tick["runner"]["contract_version"], 22);
        assert_eq!(tick["runner"]["outcome"], "failed");
        assert_eq!(tick["runner"]["reason"], "consent_required");
        assert_eq!(tick["runner"]["provider_turns"], 1);
        assert_eq!(summary["contract_version"], 22);
        assert_eq!(summary["stop_reason"], "tick_limit");
        assert_eq!(summary["failed"], 1);
        let grants = GrantStore::open(&fixture.grant_store_file)
            .unwrap()
            .list()
            .unwrap();
        assert!(!grants.is_empty() && !grants.iter().any(|grant| grant.consumed));
    }
    let requests = server.finish();
    assert!(requests.is_empty());
}

#[test]
fn serve_provider_route_with_api_write_shares_approvals_and_completes_task() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("cli.sqlite");
    let root = project_root(dir.path());
    let (server, cert_pem) = start_tls_server(vec![TOOL_TURN, CITATION_TURN]);
    let fixture = prepare_route_fixture(
        dir.path(),
        server.port,
        &cert_pem,
        Consent::Enabled,
        Some(false),
    );
    let token_file = dir.path().join("api-enrollment.txt");
    let reauth_file = dir.path().join("api-reauth.txt");
    let api_audit_db = dir.path().join("api-audit.sqlite");
    fs::write(&token_file, "api-enrollment-token-123456").unwrap();
    fs::write(&reauth_file, "api-owner-reauth-secret-123456").unwrap();
    let args = vec![
        "serve".to_string(),
        "--db".into(),
        db.display().to_string(),
        "--project".into(),
        PROJECT.into(),
        "--project-root".into(),
        root.display().to_string(),
        "--report".into(),
        "reports/test-report.json".into(),
        "--provider-route".into(),
        fixture.route_file.display().to_string(),
        "--task".into(),
        TASK.into(),
        "--goal".into(),
        GOAL.into(),
        "--max-ticks".into(),
        "1".into(),
        "--approve-read".into(),
        "--owner".into(),
        "cli-serve".into(),
        "--api-addr".into(),
        "127.0.0.1:0".into(),
        "--api-allowed-origin".into(),
        "https://console.example.test".into(),
        "--api-audit-db".into(),
        api_audit_db.display().to_string(),
        "--api-enrollment-token-file".into(),
        token_file.display().to_string(),
        "--api-owner-reauth-file".into(),
        reauth_file.display().to_string(),
        "--api-write".into(),
    ];
    let out = cli(&args);
    let requests = server.finish();
    assert!(
        out.success,
        "serve failed: stdout={} stderr={}",
        out.stdout, out.stderr
    );
    let lines: Vec<&str> = out
        .stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(lines.len(), 3, "ready line, tick and summary: {lines:?}");
    let ready: Value = serde_json::from_str(lines[0]).unwrap();
    let tick: Value = serde_json::from_str(lines[1]).unwrap();
    let summary: Value = serde_json::from_str(lines[2]).unwrap();
    assert_eq!(ready["contract_version"], 22);
    assert_eq!(ready["kind"], "product_api_ready");
    assert!(ready["address"].as_str().unwrap().starts_with("127.0.0.1:"));
    assert_eq!(tick["contract_version"], 22);
    assert_eq!(tick["kind"], "ran");
    assert_eq!(tick["runner"]["outcome"], "completed");
    assert_eq!(tick["runner"]["answer"], ANSWER);
    assert_eq!(summary["contract_version"], 22);
    assert_eq!(summary["stop_reason"], "tick_limit");
    assert_eq!(summary["completed"], 1);
    assert_eq!(requests.len(), 2);
    assert_secret_absent("stdout", out.stdout.as_bytes());
    assert_secret_absent("stderr", out.stderr.as_bytes());
    for (label, path) in [
        ("orchestrator db", &db),
        ("broker audit", &fixture.broker_audit_db),
        ("api audit", &api_audit_db),
    ] {
        for suffix in ["", "-wal", "-shm"] {
            let candidate = format!("{}{}", path.display(), suffix);
            if let Ok(bytes) = fs::read(&candidate) {
                assert_secret_absent(&format!("{label} {candidate}"), &bytes);
                for secret in [
                    "api-enrollment-token-123456",
                    "api-owner-reauth-secret-123456",
                ] {
                    assert_value_absent(&format!("{label} {candidate}"), &bytes, secret);
                }
            }
        }
    }
}
