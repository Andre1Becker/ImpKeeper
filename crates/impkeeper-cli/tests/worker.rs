//! Worker-node pairing by code against a real `impkeeper serve` over TLS
//! (ADR 0173, ADR 0175). Local fixtures only.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::Value;

fn run_with_stdin(args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run impkeeper");
    // The child may refuse before it reads anything.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    let output = child.wait_with_output().expect("wait");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn run_cli(args: &[&str]) -> (i32, String, String) {
    run_with_stdin(args, "")
}

fn ok_json(args: &[&str]) -> Value {
    let (code, stdout, stderr) = run_cli(args);
    assert_eq!(code, 0, "{args:?}: {stderr}");
    serde_json::from_str(&stdout).expect("JSON output")
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

struct Service {
    child: Child,
    address: SocketAddr,
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    cert: PathBuf,
    key: PathBuf,
    audit: PathBuf,
    sessions: PathBuf,
    fingerprint: String,
}

fn certificate(dir: &Path, name: &str) -> (PathBuf, PathBuf, String) {
    let cert = dir.join(format!("{name}.pem"));
    let key = dir.join(format!("{name}.key.pem"));
    let value = ok_json(&[
        "certificate",
        "generate",
        "--cert-file",
        &text(&cert),
        "--key-file",
        &text(&key),
        "--san",
        "127.0.0.1",
    ]);
    let fingerprint = value["sha256_fingerprint"].as_str().unwrap().to_string();
    (cert, key, fingerprint)
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let (cert, key, fingerprint) = certificate(dir.path(), "server");
    let audit = dir.path().join("audit.db");
    let sessions = dir.path().join("service.sqlite.sessions");
    Fixture {
        dir,
        cert,
        key,
        audit,
        sessions,
        fingerprint,
    }
}

fn serve(fixture: &Fixture) -> Service {
    let dir = fixture.dir.path();
    let root = dir.join("project-a");
    fs::create_dir_all(root.join("reports")).unwrap();
    let token_file = dir.join("enroll.token");
    let (code, _, stderr) = run_cli(&["enrollment", "issue", "--token-file", &text(&token_file)]);
    assert_eq!(code, 0, "{stderr}");
    let mut child = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args([
            "serve",
            "--db",
            &text(&dir.join("service.sqlite")),
            "--project",
            "project-a",
            "--project-root",
            &text(&root),
            "--report",
            "reports/test-report.json",
            "--base-url",
            "http://127.0.0.1:9",
            "--model",
            "fixture-model",
            "--model-version",
            "1",
            "--owner",
            "cli-worker",
            "--poll-millis",
            "200",
            "--api-addr",
            "127.0.0.1:0",
            "--api-allowed-origin",
            "https://127.0.0.1",
            "--api-audit-db",
            &text(&fixture.audit),
            "--api-enrollment-token-file",
            &text(&token_file),
            "--api-tls-cert",
            &text(&fixture.cert),
            "--api-tls-key",
            &text(&fixture.key),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn serve");
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let ready: Value = serde_json::from_str(
        &rx.recv_timeout(Duration::from_secs(30))
            .expect("ready line"),
    )
    .unwrap();
    Service {
        child,
        address: ready["address"].as_str().unwrap().parse().unwrap(),
    }
}

fn pair_code(fixture: &Fixture) -> String {
    let (code, stdout, stderr) = run_cli(&[
        "pair",
        "code",
        "--session-store",
        &text(&fixture.sessions),
        "--tls-cert",
        &text(&fixture.cert),
        "--audit-db",
        &text(&fixture.audit),
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains(&fixture.fingerprint), "{stdout}");
    assert!(stdout.contains("Valid for 10 minutes, until "), "{stdout}");
    let code = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Pairing code: "))
        .expect("code line");
    assert_eq!(code.len(), 9, "{stdout}");
    code.to_string()
}

fn worker_pair(address: SocketAddr, state: &Path, stdin: &str) -> (i32, String, String) {
    run_with_stdin(
        &[
            "worker",
            "pair",
            "--url",
            &format!("https://{address}"),
            "--name",
            "build box",
            "--type",
            "agent",
            "--state",
            &text(state),
        ],
        stdin,
    )
}

fn worker_status(state: &Path) -> (i32, String, String) {
    run_cli(&[
        "worker",
        "status",
        "--state",
        &text(state),
        "--status",
        "idle",
    ])
}

fn stored_worker_id(state: &Path) -> String {
    let stored: Value = serde_json::from_slice(&fs::read(state).unwrap()).unwrap();
    stored["worker_id"].as_str().unwrap().to_string()
}

fn audit_text(path: &Path) -> String {
    let conn = rusqlite::Connection::open(path).unwrap();
    let mut statement = conn
        .prepare(
            "SELECT action || ' ' || target || ' ' || outcome || ' ' || detail_json \
             FROM audit_log ORDER BY seq",
        )
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A TLS listener with the given certificates, one per connection. Returns the
/// address and, per connection, the application bytes the client sent.
#[allow(deprecated)] // ring is the pinned provider
fn impostor(certificates: Vec<(PathBuf, PathBuf)>) -> (SocketAddr, mpsc::Receiver<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for (cert, key) in certificates {
            let (tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let config = rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                CertificateDer::pem_file_iter(cert)
                    .unwrap()
                    .map(Result::unwrap)
                    .collect(),
                PrivateKeyDer::from_pem_file(key).unwrap(),
            )
            .unwrap();
            let connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
            let mut stream = rustls::StreamOwned::new(connection, tcp);
            let mut received = Vec::new();
            let mut buffer = [0u8; 1024];
            // Ends on the client's close or its refusal of the certificate.
            while let Ok(read) = stream.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                received.extend_from_slice(&buffer[..read]);
            }
            tx.send(received).unwrap();
        }
    });
    (address, rx)
}

#[test]
fn cli_worker_pairs_by_code_waits_for_confirmation_and_is_revocable() {
    let fixture = fixture();
    let service = serve(&fixture);
    let state = fixture.dir.path().join("worker.json");
    let code = pair_code(&fixture);

    // Declining the fingerprint sends nothing and keeps the code.
    let (exit, stdout, _) = worker_pair(service.address, &state, &format!("no\n{code}\n"));
    assert_ne!(exit, 0);
    assert!(stdout.contains(&fixture.fingerprint), "{stdout}");
    assert!(!state.exists());
    assert!(!audit_text(&fixture.audit).contains("/api/v1/worker/pair"));

    // An unusable state path or a refused code spends nothing and leaves no file.
    let locked = fixture.dir.path().join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    for unusable in [locked.join("w.json"), fixture.dir.path().join("no/w.json")] {
        let (exit, _, stderr) = worker_pair(service.address, &unusable, &format!("yes\n{code}\n"));
        assert_ne!(exit, 0);
        assert!(stderr.contains("state"), "{stderr}");
    }
    let (exit, _, stderr) = worker_pair(service.address, &state, "yes\nZZZZ-ZZZZ\n");
    assert_ne!(exit, 0);
    assert!(stderr.contains("refused"), "{stderr}");
    assert!(!state.exists());

    let typed = code.to_lowercase().replace('-', "");
    let (exit, stdout, stderr) = worker_pair(service.address, &state, &format!("yes\n{typed}\n"));
    assert_eq!(exit, 0, "{stderr}");
    assert!(stdout.contains(&fixture.fingerprint), "{stdout}");
    let stored: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    assert_eq!(stored["certificate_sha256"], fixture.fingerprint.as_str());
    assert_eq!(
        fs::metadata(&state).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let credential = stored["credential"].as_str().unwrap().to_string();
    let worker_id = stored["worker_id"].as_str().unwrap().to_string();
    assert!(!stdout.contains(&credential) && !stderr.contains(&credential));

    let (exit, _, stderr) = worker_status(&state);
    assert_ne!(exit, 0);
    assert!(stderr.contains("not confirmed"), "{stderr}");

    let pending = ok_json(&[
        "pair",
        "pending",
        "--session-store",
        &text(&fixture.sessions),
    ]);
    let waiting = &pending["pending"][0];
    assert_eq!(waiting["worker_id"], worker_id.as_str());
    assert_eq!(waiting["name"], "build box");
    assert_eq!(waiting["type"], "agent");
    assert_eq!(waiting["source_address"], "127.0.0.1");
    ok_json(&[
        "pair",
        "confirm",
        "--session-store",
        &text(&fixture.sessions),
        "--worker",
        &worker_id,
        "--audit-db",
        &text(&fixture.audit),
    ]);
    let (exit, _, stderr) = worker_status(&state);
    assert_eq!(exit, 0, "{stderr}");

    // A state file that others can read is refused.
    for mode in [0o640, 0o604] {
        fs::set_permissions(&state, fs::Permissions::from_mode(mode)).unwrap();
        let (exit, _, stderr) = worker_status(&state);
        assert_ne!(exit, 0, "{mode:o}");
        assert!(stderr.contains("state"), "{stderr}");
    }
    fs::set_permissions(&state, fs::Permissions::from_mode(0o600)).unwrap();

    let devices = ok_json(&[
        "enrollment",
        "devices",
        "--session-store",
        &text(&fixture.sessions),
    ]);
    assert_eq!(devices["devices"], serde_json::json!([]));
    assert_eq!(devices["workers"][0]["worker_id"], worker_id.as_str());
    assert_eq!(devices["workers"][0]["state"], "confirmed");
    assert_eq!(devices["workers"][0]["last_status"], "idle");

    // Another certificate receives no byte of the credential.
    let (other_cert, other_key, _) = certificate(fixture.dir.path(), "other");
    let (address, received) = impostor(vec![(other_cert.clone(), other_key.clone())]);
    let moved = fixture.dir.path().join("moved.json");
    let mut changed = stored.clone();
    changed["url"] = Value::String(format!("https://{address}"));
    fs::write(&moved, serde_json::to_vec(&changed).unwrap()).unwrap();
    fs::set_permissions(&moved, fs::Permissions::from_mode(0o600)).unwrap();
    let (exit, _, stderr) = worker_status(&moved);
    assert_ne!(exit, 0);
    assert!(stderr.contains("certificate"), "{stderr}");
    assert!(
        received
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .is_empty()
    );

    // Nor does a certificate that changes between comparison and pairing.
    let (address, received) = impostor(vec![
        (fixture.cert.clone(), fixture.key.clone()),
        (other_cert, other_key),
    ]);
    let second = fixture.dir.path().join("second.json");
    let (exit, _, stderr) = worker_pair(address, &second, "yes\nABCD-EFGH\n");
    assert_ne!(exit, 0, "{stderr}");
    assert!(stderr.contains("certificate"), "{stderr}");
    assert!(!second.exists());
    let deadline = Instant::now() + Duration::from_secs(10);
    for _ in 0..2 {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(received.recv_timeout(left).unwrap().is_empty());
    }

    let revoked = ok_json(&[
        "enrollment",
        "revoke",
        "--session-store",
        &text(&fixture.sessions),
        "--session",
        &worker_id,
        "--audit-db",
        &text(&fixture.audit),
    ]);
    assert_eq!(revoked["revoked"], true);
    assert_ne!(worker_status(&state).0, 0);

    // QR issuance is audited when the audit database is named.
    let tokens = fixture.dir.path().join("tokens.sqlite");
    let (exit, _, stderr) = run_cli(&[
        "pair",
        "qr",
        "--token-store",
        &text(&tokens),
        "--url",
        "https://127.0.0.1:8443",
        "--project",
        "project-a",
        "--audit-db",
        &text(&fixture.audit),
    ]);
    assert_eq!(exit, 0, "{stderr}");
    assert!(audit_text(&fixture.audit).contains("pair qr allowed"));

    // Containment reaches workers and the active code.
    let unused = pair_code(&fixture);
    let third = fixture.dir.path().join("third.json");
    let code = pair_code(&fixture);
    let (exit, _, stderr) = worker_pair(service.address, &third, &format!("yes\n{code}\n"));
    assert_eq!(exit, 0, "{stderr}");
    let third_id = stored_worker_id(&third);
    ok_json(&[
        "pair",
        "confirm",
        "--session-store",
        &text(&fixture.sessions),
        "--worker",
        &third_id,
        "--audit-db",
        &text(&fixture.audit),
    ]);
    let (exit, _, stderr) = worker_status(&third);
    assert_eq!(exit, 0, "{stderr}");
    let leftover = pair_code(&fixture);
    let contained = ok_json(&[
        "enrollment",
        "contain",
        "--session-store",
        &text(&fixture.sessions),
        "--no-enrollment-token-store",
        "--audit-db",
        &text(&fixture.audit),
        "--service-stopped",
    ]);
    assert_eq!(contained["workers_revoked"], 1);
    assert_ne!(worker_status(&third).0, 0);
    let fourth = fixture.dir.path().join("fourth.json");
    let (exit, _, _) = worker_pair(service.address, &fourth, &format!("yes\n{leftover}\n"));
    assert_ne!(exit, 0);

    let audit = audit_text(&fixture.audit);
    for expected in [
        "pair code allowed",
        "/api/v1/worker/pair allowed",
        "/api/v1/worker/pair denied",
        "pair confirm allowed",
        "enrollment revoke completed",
    ] {
        assert!(audit.contains(expected), "{expected}: {audit}");
    }
    let store = fs::read(&fixture.sessions).unwrap();
    for secret in [&credential, &code, &unused, &leftover] {
        assert!(!audit.contains(secret.as_str()), "{audit}");
        assert!(!store.windows(secret.len()).any(|w| w == secret.as_bytes()));
    }
}

#[test]
fn cli_worker_and_pair_commands_refuse_unsafe_input_without_side_effects() {
    let fixture = fixture();
    let missing = fixture.dir.path().join("typo.sqlite");
    let (exit, _, _) = run_cli(&[
        "pair",
        "code",
        "--session-store",
        &text(&missing),
        "--tls-cert",
        &text(&fixture.cert),
        "--audit-db",
        &text(&fixture.audit),
    ]);
    assert_ne!(exit, 0);
    assert!(!missing.exists() && !fixture.audit.exists());

    let state = fixture.dir.path().join("state.json");
    for url in [
        "http://127.0.0.1:1",
        "https://127.0.0.1:1/x",
        "https://u@127.0.0.1",
    ] {
        let (exit, _, stderr) = run_with_stdin(
            &[
                "worker",
                "pair",
                "--url",
                url,
                "--name",
                "a",
                "--type",
                "b",
                "--state",
                &text(&state),
            ],
            "yes\nABCD-EFGH\n",
        );
        assert_ne!(exit, 0, "{url}");
        assert!(stderr.contains("url"), "{stderr}");
    }
    // An existing state file is never overwritten, and nothing connects.
    fs::write(&state, "keep").unwrap();
    let (exit, _, stderr) = worker_pair("127.0.0.1:1".parse().unwrap(), &state, "yes\n");
    assert_ne!(exit, 0);
    assert!(stderr.contains("state"), "{stderr}");
    assert_eq!(fs::read_to_string(&state).unwrap(), "keep");
}
