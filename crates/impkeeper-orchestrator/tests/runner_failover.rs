//! Fixture-backed runner tests for the quota-failure failover path and the
//! service quota-wait wake (runner contract version 9). The quota error is
//! injected by a scripted loopback fixture provider response at the adapter
//! boundary; every assertion here is fixture evidence, never live provider
//! evidence.

mod support;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::{LimitScope, ProjectPolicy, QuotaLabel, QuotaWindow, TelemetryLabel};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::runner::{
    RUNNER_CONTRACT_VERSION, RUNNER_HANDOVER_CONTEXT_ACTION, RunnerFailover, RunnerFailoverRoute,
    RunnerProviderAuth, RunnerRequest, RunnerRoute, run_next_task, validate_request,
};
use impkeeper_orchestrator::service::{
    ServeRequest, ServeSeed, ServeSummary, ServeTick, serve_loop,
};
use impkeeper_orchestrator::{
    CheckpointDraft, CompressionRequestDraft, CompressionResult, CompressionSignalDraft,
    ContextEntryDraft, FailoverHandoverBuildFields, FailoverHandoverFields, FailoverResolution,
    FinishRequest, Orchestrator, ProviderFailureDraft, ProviderFailureInput, RotationReason,
    RotationResource, StepKind, TaskAuthorityRefs, TaskRevalidation, route_breaker_key,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::capability::{
    CapabilityRegistry, ConsentDecision, ModelCapabilities, ModelDescriptor, ProviderRuntimeGate,
};
use impkeeper_providers::contract::{Effort, ErrorKind, Modality, ProviderKind, RouteClass};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_runtime::{MAX_REPORT_BYTES, ToolContext, ToolJob};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, Grant, TargetRule};
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use impkeeper_storage::{
    DelegationFence, FinishOutcome, JournalState, LeaseProof, NewEffect, QuotaSnapshotDraft,
    ReplayOutcome, StorageError, WaitRequest,
};
use rusqlite::params;
use serde_json::json;

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const GOAL: &str =
    "Read the current project's report and return a JSON citation (test, file, line).";
const ANSWER: &str = "`rejects_empty_name` failed at `src/validation.rs:27`.";
const ACCOUNT_A: &str = "acct-runner";
const ACCOUNT_B: &str = "acct-runner-b";
const CREDENTIAL_A: &str = "runner-key";
const CREDENTIAL_B: &str = "runner-key-b";
const MODEL_A: &str = "fixture-model";
const MODEL_B: &str = "fixture-model-b";
const MODEL_VERSION: &str = "1";
/// Synthetic vault credential values; never live secrets.
const SECRET_A: &str = "wp05-runner-failover-route-a-marker-91c3";
const SECRET_B: &str = "wp05-runner-failover-route-b-marker-47e8";
const NOW: i64 = 1_000;
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const TOOL_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/tool-turn.sse");
const CITATION_TURN: &[u8] = include_bytes!("../../../fixtures/wp04/citation-turn.sse");

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn fixed_clock() -> (Arc<FixedClock>, Arc<dyn Clock>) {
    let fixed = Arc::new(FixedClock::new(NOW));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(&fixed)));
    (fixed, clock)
}

fn open_orchestrator(db_path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    let mut orch = Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn project_root(dir: &Path) -> PathBuf {
    let root = dir.join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join(REPORT_NAME), REPORT).expect("report file");
    root
}

fn counting_job(root: &Path, reads: Arc<AtomicU32>) -> ToolJob {
    let path = root.join(REPORT_NAME);
    ToolJob::InProcess(Box::new(move |ctx: ToolContext| -> Option<Vec<u8>> {
        ctx.started();
        reads.fetch_add(1, Ordering::SeqCst);
        let bytes = fs::read(&path).ok()?;
        Some(bytes.into_iter().take(MAX_REPORT_BYTES).collect())
    }))
}

fn runner_capabilities() -> ModelCapabilities {
    ModelCapabilities {
        streaming: true,
        tools: true,
        modalities: vec![Modality::Text],
        ..ModelCapabilities::default()
    }
}

fn broker_fixture(dir: &Path, clock: &Arc<FixedClock>) -> Arc<Broker> {
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(clock)));
    let audit = Arc::new(
        AuditLog::open(&dir.join("runner-failover-audit.sqlite"), clock_dyn.clone())
            .expect("audit open"),
    );
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(Arc::clone(clock)))));
    let mut random = DeterministicRandom::new(11);
    let kdf = KdfParams::fixture(&mut random).expect("kdf fixture");
    let mut vault = Vault::create(
        &dir.join("runner-failover-vault.syn"),
        b"fixture-passphrase",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .expect("vault create");
    vault
        .put_secret(
            PROJECT,
            CREDENTIAL_A,
            "api_key",
            "Fixture route A credential",
            SECRET_A.as_bytes(),
        )
        .expect("put route A secret");
    vault
        .put_secret(
            PROJECT,
            CREDENTIAL_B,
            "api_key",
            "Fixture route B credential",
            SECRET_B.as_bytes(),
        )
        .expect("put route B secret");
    Arc::new(Broker::new(
        vault,
        approvals,
        audit,
        clock_dyn,
        Redactor::empty(),
    ))
}

/// Terms that let the loopback route carry `confidential` project data.
fn fixture_disclosure() -> impkeeper_security::disclosure::DisclosureProfile {
    impkeeper_security::disclosure::DisclosureProfile {
        region: "local".into(),
        retention: "none".into(),
        training_use: "none".into(),
        source: "loopback fixture".into(),
        source_date: "2026-12-29".into(),
    }
}

fn registry_fixture(dir: &Path, clock: &Arc<FixedClock>) -> Arc<CapabilityRegistry> {
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(clock)));
    let registry = Arc::new(
        CapabilityRegistry::open(&dir.join("runner-failover-catalog.sqlite"), clock_dyn)
            .expect("registry open"),
    );
    for (account, model) in [(ACCOUNT_A, MODEL_A), (ACCOUNT_B, MODEL_B)] {
        registry
            .apply_refresh(
                ProviderKind::OpenAiCompatible,
                account,
                "fixture-catalog",
                Ok(vec![ModelDescriptor {
                    provider: ProviderKind::OpenAiCompatible,
                    account_id: account.into(),
                    model_id: model.into(),
                    model_version: MODEL_VERSION.into(),
                    capabilities: runner_capabilities(),
                }]),
            )
            .expect("apply refresh");
        registry
            .record_disclosure_profile(
                ProviderKind::OpenAiCompatible,
                account,
                model,
                MODEL_VERSION,
                &fixture_disclosure(),
            )
            .expect("record disclosure profile");
        registry
            .decide_consent(
                ProviderKind::OpenAiCompatible,
                account,
                model,
                MODEL_VERSION,
                ConsentDecision::Enabled,
            )
            .expect("decide consent");
    }
    registry
}

fn dyn_gate(registry: &Arc<CapabilityRegistry>) -> Arc<dyn ProviderRuntimeGate> {
    registry.clone()
}

fn grant(id: &str, credential_ref: &str, port: u16) -> Grant {
    Grant {
        id: id.to_string(),
        credential_ref: credential_ref.to_string(),
        project_id: PROJECT.to_string(),
        agent: "synapbench-runner".to_string(),
        tool: "provider".to_string(),
        operation: "generate".to_string(),
        target: TargetRule {
            allowed_hosts: vec!["127.0.0.1".to_string()],
            allowed_ports: vec![port],
            allowed_path_prefix: Some("/".to_string()),
            allowed_resolved_ips: vec!["127.0.0.1".to_string()],
        },
        task_id: Some(TASK.to_string()),
        workflow: None,
        expires_at: None,
        one_time: false,
        approval_id: None,
        created_at: NOW,
        revoked: false,
        consumed: false,
    }
}

fn grant_on_host(id: &str, credential_ref: &str, host: &str, port: u16) -> Grant {
    let mut grant = grant(id, credential_ref, port);
    grant.target.allowed_hosts = vec![host.to_string()];
    grant.target.allowed_resolved_ips = vec![host.to_string()];
    grant
}

fn broker_auth(broker: &Arc<Broker>, gate: Arc<dyn ProviderRuntimeGate>) -> RunnerProviderAuth {
    RunnerProviderAuth::Broker {
        broker: Arc::clone(broker),
        gate,
        account_id: ACCOUNT_A.to_string(),
        credential_ref: CREDENTIAL_A.to_string(),
    }
}

fn production_https_auth(
    broker: &Arc<Broker>,
    gate: Arc<dyn ProviderRuntimeGate>,
    cert: rustls::pki_types::CertificateDer<'static>,
) -> RunnerProviderAuth {
    let transport =
        impkeeper_providers::live_transport::LiveHttpsTransport::with_root_certificates(
            vec![cert],
            2_000,
            65_536,
        )
        .expect("TLS transport");
    RunnerProviderAuth::BrokerHttps {
        broker: Arc::clone(broker),
        gate,
        account_id: ACCOUNT_A.to_string(),
        credential_ref: CREDENTIAL_A.to_string(),
        transport,
    }
}

#[allow(deprecated)]
fn tls_material(
    name: &str,
) -> (
    rustls::pki_types::CertificateDer<'static>,
    rustls::ServerConfig,
) {
    let issued =
        rcgen::generate_simple_self_signed(vec![name.to_string()]).expect("TLS certificate");
    let cert = issued.cert.der().clone();
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(issued.signing_key.serialize_der());
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("TLS versions")
    .with_no_client_auth()
    .with_single_cert(vec![cert.clone()], key.into())
    .expect("TLS configuration");
    (cert, config)
}

fn tls_exchange(
    listener: &std::net::TcpListener,
    config: &Arc<rustls::ServerConfig>,
    status_line: &str,
    content_type: &str,
    reply: &[u8],
) -> std::io::Result<(String, serde_json::Value)> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::time::{Duration, Instant};
    let timeout = Duration::from_secs(3);
    let until = Instant::now() + timeout;
    listener.set_nonblocking(true)?;
    let socket = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                std::thread::park_timeout(Duration::from_millis(5));
            }
            Err(err) => return Err(err),
        }
    };
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(timeout))?;
    socket.set_write_timeout(Some(timeout))?;
    let connection = rustls::ServerConnection::new(config.clone()).expect("TLS server");
    let mut stream = BufReader::new(rustls::StreamOwned::new(connection, socket));
    let mut head = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        if let Some(size) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = size.trim().parse::<usize>().expect("request length");
            assert!(length <= 65_536);
        }
        head.push_str(&line);
        if line == "\r\n" {
            break;
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    let body = serde_json::from_slice(&body).expect("provider request JSON");
    let tls = stream.get_mut();
    write!(
        tls,
        "{status_line}\r\nContent-Type: {content_type}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    )?;
    let mid = reply.len() / 2;
    for chunk in [&reply[..mid], &reply[mid..]] {
        write!(tls, "{:x}\r\n", chunk.len())?;
        tls.write_all(chunk)?;
        tls.write_all(b"\r\n")?;
    }
    tls.write_all(b"0\r\n\r\n")?;
    tls.flush()?;
    Ok((head, body))
}

#[test]
fn production_https_quota_failure_switches_route_without_repeating_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-tls.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let (cert, config) = tls_material("localhost");
    let config = Arc::new(config);
    let listener_a = std::net::TcpListener::bind("127.0.0.1:0").expect("bind A");
    let port_a = listener_a.local_addr().expect("addr A").port();
    let listener_b = std::net::TcpListener::bind("127.0.0.1:0").expect("bind B");
    let port_b = listener_b.local_addr().expect("addr B").port();
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant_on_host("grant-a", CREDENTIAL_A, "localhost", port_a))
        .expect("store grant A");
    broker
        .store_grant(grant_on_host("grant-b", CREDENTIAL_B, "localhost", port_b))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = format!("https://localhost:{port_a}");
    let base_url_b = format!("https://localhost:{port_b}");
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        production_https_auth(&broker, dyn_gate(&registry), cert),
        Some(failover),
    );
    validate_request(&req).expect("valid production HTTPS failover config");
    let quota_body =
        br#"{"error":{"code":"insufficient_quota","message":"quota exhausted"}}"#.to_vec();
    let cfg_b = Arc::clone(&config);
    let server_a = std::thread::spawn(move || {
        let replies: [(&str, &str, &[u8]); 2] = [
            ("HTTP/1.1 200 OK", "text/event-stream", TOOL_TURN),
            (
                "HTTP/1.1 429 Too Many Requests",
                "application/json",
                quota_body.as_slice(),
            ),
        ];
        replies
            .iter()
            .map(|(status, content_type, body)| {
                tls_exchange(&listener_a, &config, status, content_type, body)
            })
            .collect::<Vec<_>>()
    });
    let server_b = std::thread::spawn(move || {
        tls_exchange(
            &listener_b,
            &cfg_b,
            "HTTP/1.1 200 OK",
            "text/event-stream",
            CITATION_TURN,
        )
    });
    let reads = Arc::new(AtomicU32::new(0));
    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");
    let received_a = server_a.join().expect("server A thread");
    let received_b = server_b
        .join()
        .expect("server B thread")
        .expect("TLS B request");

    assert_eq!(outcome.contract_version, RUNNER_CONTRACT_VERSION);
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 3);
    assert_eq!(outcome.checkpoints, 3);
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.lease_epoch, Some(2));
    assert_eq!(reads.load(Ordering::SeqCst), 1, "report read must run once");
    assert_eq!(received_a.len(), 2);
    for exchange in received_a {
        let (head, body) = exchange.expect("TLS A request");
        assert_eq!(body["model"], MODEL_A);
        assert!(
            head.lines().any(|line| line
                .split_once(": ")
                .is_some_and(|(key, value)| key.eq_ignore_ascii_case("authorization")
                    && value == format!("Bearer {SECRET_A}"))),
            "route A must carry its vault secret"
        );
    }
    let (head_b, body_b) = received_b;
    assert_eq!(body_b["model"], MODEL_B);
    assert!(head_b.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
    assert!(
        head_b.lines().any(|line| line
            .split_once(": ")
            .is_some_and(|(key, value)| key.eq_ignore_ascii_case("authorization")
                && value == format!("Bearer {SECRET_B}"))),
        "route B must carry its vault secret"
    );
    assert!(
        !head_b.contains(SECRET_A),
        "route A credential must not reach route B"
    );
    let rendered = body_b.to_string();
    assert!(rendered.contains("rejects_empty_name"));
    assert_absent(&db_path, SECRET_A);
    assert_absent(&db_path, SECRET_B);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
}

#[test]
fn production_https_denied_fallback_waits_without_spend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-tls-wait.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let (cert, config) = tls_material("localhost");
    let config = Arc::new(config);
    let listener_a = std::net::TcpListener::bind("127.0.0.1:0").expect("bind A");
    let port_a = listener_a.local_addr().expect("addr A").port();
    let listener_b = std::net::TcpListener::bind("127.0.0.1:0").expect("bind B");
    let port_b = listener_b.local_addr().expect("addr B").port();
    listener_b.set_nonblocking(true).expect("nonblocking B");
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant_on_host("grant-a", CREDENTIAL_A, "localhost", port_a))
        .expect("store grant A");
    broker
        .store_grant(grant_on_host("grant-b", CREDENTIAL_B, "localhost", port_b))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = format!("https://localhost:{port_a}");
    let base_url_b = format!("https://localhost:{port_b}");
    let candidates = [candidate(ACCOUNT_B, MODEL_B, true)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        production_https_auth(&broker, dyn_gate(&registry), cert),
        Some(failover),
    );
    let quota_body =
        br#"{"error":{"code":"insufficient_quota","message":"quota exhausted"}}"#.to_vec();
    let server_a = std::thread::spawn(move || {
        let replies: [(&str, &str, &[u8]); 2] = [
            ("HTTP/1.1 200 OK", "text/event-stream", TOOL_TURN),
            (
                "HTTP/1.1 429 Too Many Requests",
                "application/json",
                quota_body.as_slice(),
            ),
        ];
        replies
            .iter()
            .map(|(status, content_type, body)| {
                tls_exchange(&listener_a, &config, status, content_type, body)
            })
            .collect::<Vec<_>>()
    });
    let reads = Arc::new(AtomicU32::new(0));
    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");
    let received_a = server_a.join().expect("server A thread");
    assert_eq!(received_a.len(), 2);
    assert!(received_a.into_iter().all(|exchange| exchange.is_ok()));
    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting_for_quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_exhausted"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.provider_turns, 2);
    assert!(outcome.tool_dispatched);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        listener_b
            .accept()
            .expect_err("no connection to route B")
            .kind(),
        std::io::ErrorKind::WouldBlock
    );
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].selected_provider.is_none());
    assert!(decisions[0].exclusions.iter().any(|exclusion| {
        exclusion.reason == "paid_fallback_not_authorized" && exclusion.model == MODEL_B
    }));
    assert_absent(&db_path, SECRET_A);
    assert_absent(&db_path, SECRET_B);
}

#[test]
fn production_https_refuses_non_https_failover_route_before_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-tls-refusal.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let broker = broker_fixture(dir.path(), &fixed);
    let registry = registry_fixture(dir.path(), &fixed);
    let (cert, _) = tls_material("localhost");
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    for route_url in ["http://127.0.0.1:8080", "https://user@api.example.test"] {
        let routes = [route_entry(route_url)];
        let failover = failover_config(&candidates, &requirements, &routes, &policy);
        let req = request(
            &root,
            "https://api.example.test",
            production_https_auth(&broker, dyn_gate(&registry), cert.clone()),
            Some(failover),
        );
        assert_eq!(
            validate_request(&req)
                .expect_err("non-HTTPS failover route refused")
                .label(),
            "failover_config"
        );
        let err = run_next_task(
            &mut orch,
            &req,
            counting_job(&root, Arc::new(AtomicU32::new(0))),
            clock.clone(),
            &Redactor::empty(),
        )
        .expect_err("invalid failover config is refused before any write");
        assert_eq!(err.label(), "failover_config");
    }
    // Non-production modes keep refusing HTTPS failover routes.
    let https_routes = [route_entry("https://api.example.test")];
    let https_failover = failover_config(&candidates, &requirements, &https_routes, &policy);
    let plain = request(
        &root,
        "http://127.0.0.1:8080",
        RunnerProviderAuth::LoopbackFixture,
        Some(https_failover.clone()),
    );
    assert_eq!(
        validate_request(&plain)
            .expect_err("loopback mode refuses an HTTPS failover route")
            .label(),
        "failover_config"
    );
    let broker_req = request(
        &root,
        "http://127.0.0.1:8080",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(https_failover),
    );
    assert_eq!(
        validate_request(&broker_req)
            .expect_err("plain broker mode refuses an HTTPS failover route")
            .label(),
        "failover_config"
    );
    assert!(
        orch.database()
            .list_tasks(PROJECT)
            .expect("tasks")
            .is_empty(),
        "no task was written for a refused failover configuration"
    );
}

fn candidate(account: &str, model: &str, fallback_billed: bool) -> RouteCandidate {
    RouteCandidate {
        provider: ProviderKind::OpenAiCompatible,
        account_id: account.to_string(),
        model: model.to_string(),
        model_version: MODEL_VERSION.into(),
        effort: Some(Effort::Medium),
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: false,
        consented: true,
        manual_selected: false,
        supports_tools: true,
        supports_structured: true,
        context_tokens: 200_000,
        quality_tier: 3,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::unknown(),
        cost_micros: 100,
        fallback_billed,
        disclosure_refused: false,
    }
}

fn quota_error_response() -> FixtureResponse {
    FixtureResponse::json(
        429,
        &json!({"error": {"code": "insufficient_quota", "message": "quota exhausted"}}),
    )
}

fn route_entry<'a>(base_url: &'a str) -> RunnerFailoverRoute<'a> {
    RunnerFailoverRoute {
        provider: ProviderKind::OpenAiCompatible,
        account_id: ACCOUNT_B,
        model: MODEL_B,
        model_version: MODEL_VERSION,
        base_url,
        credential_ref: CREDENTIAL_B,
    }
}

fn failover_config<'a>(
    candidates: &'a [RouteCandidate],
    requirements: &'a RouteRequirements,
    routes: &'a [RunnerFailoverRoute<'a>],
    policy: &'a BackoffPolicy,
) -> RunnerFailover<'a> {
    RunnerFailover {
        source_provider: ProviderKind::OpenAiCompatible,
        source_session: "session-a",
        target_session: "session-b",
        actor: "owner",
        decision_note: "quota failover",
        candidates,
        requirements,
        require_paid_fallback_opt_in: false,
        routes,
        breaker_failure_threshold: 3,
        breaker_open_duration_s: 600,
        wait_policy: policy,
        wait_attempt: 0,
        wait_limit_seconds: 3_600,
        wait_resume_policy: ResumePolicy::Auto,
        rotation_tokens_before: 400,
        rotation_tokens_after: 200,
        target_context_tokens: 100_000,
    }
}

fn request<'a>(
    root: &'a Path,
    base_url: &'a str,
    provider_auth: RunnerProviderAuth,
    failover: Option<RunnerFailover<'a>>,
) -> RunnerRequest<'a> {
    RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: GOAL,
        project_root: root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url,
            model_id: MODEL_A,
            model_version: MODEL_VERSION,
            max_output_tokens: Some(256),
        },
        provider_auth,
        failover,
    }
}

fn events(orch: &Orchestrator) -> Vec<impkeeper_core::event::EventEnvelope> {
    match orch
        .database()
        .replay(PROJECT, TASK, None)
        .expect("replay events")
    {
        ReplayOutcome::Events(page) => page.events,
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn assert_absent(path: &Path, needle: &str) {
    let mut candidates = vec![path.to_path_buf()];
    candidates.push(PathBuf::from(format!("{}-wal", path.display())));
    candidates.push(PathBuf::from(format!("{}-shm", path.display())));
    for candidate in candidates {
        if let Ok(bytes) = fs::read(&candidate) {
            assert!(
                !bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes()),
                "found {needle} in {}",
                candidate.display()
            );
        }
    }
}

#[test]
fn quota_error_switches_to_route_b_without_repeating_the_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.contract_version, RUNNER_CONTRACT_VERSION);
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.status.as_deref(), Some("completed"));
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 3);
    assert_eq!(outcome.checkpoints, 3);
    assert!(outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.wait_reason, None);
    assert_eq!(outcome.lease_epoch, Some(2));
    assert_eq!(reads.load(Ordering::SeqCst), 1, "report read must run once");

    // Route A answered the tool turn and the failing continuation; route B
    // received exactly one continuation request with its own vault secret.
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(server_b.request_count(), 1);
    let request_b = &server_b.requests()[0];
    let authorization = request_b
        .header("authorization")
        .expect("route B authorization header");
    assert!(
        authorization.contains(SECRET_B),
        "route B carries its secret"
    );
    assert!(!authorization.contains(SECRET_A));
    let body_b = request_b.body_json().expect("route B request body");
    assert_eq!(body_b["model"], MODEL_B);
    let rendered = body_b.to_string();
    assert!(rendered.contains("rejects_empty_name"));
    assert!(rendered.contains("Read the current project's report"));

    // Durable state: one confirmed read journal row, no second-attempt row,
    // one failover handover, two attempts and the expected events.
    let confirmed_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let entry = orch
        .database()
        .get_journal(&confirmed_key)
        .expect("journal");
    assert_eq!(entry.state, JournalState::Confirmed);
    let second_key = format!("{PROJECT}:{TASK}:attempt2:read_test_report");
    assert!(matches!(
        orch.database().get_journal(&second_key),
        Err(StorageError::JournalNotFound { .. })
    ));
    let handovers = orch.list_handovers(PROJECT, TASK).expect("handovers");
    assert_eq!(handovers.len(), 1);
    let handover = &handovers[0];
    assert_eq!(
        handover.kind,
        impkeeper_orchestrator::HandoverKind::Failover
    );
    assert_eq!(handover.source_model, MODEL_A);
    assert_eq!(handover.target_provider, "openai_compatible");
    assert_eq!(handover.target_model, MODEL_B);
    assert_eq!(handover.checkpoint_version, 2);
    let attempts = orch
        .database()
        .list_attempts(PROJECT, TASK)
        .expect("attempts");
    assert_eq!(attempts.len(), 2);
    assert!(attempts[0].ended_at.is_some());
    assert_eq!(attempts[1].mode, impkeeper_storage::AttemptMode::Handover);
    assert_eq!(attempts[1].handover_seq, Some(1));
    let kinds: Vec<EventType> = events(&orch).iter().map(|event| event.event_type).collect();
    for expected in [
        EventType::FailoverDecisionRecorded,
        EventType::ContextRotated,
        EventType::TaskHandoverRecorded,
    ] {
        assert!(kinds.contains(&expected), "missing event {expected:?}");
    }
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].failure_class,
        impkeeper_core::quota::FailureClass::Quota
    );
    assert_eq!(decisions[0].selected_model.as_deref(), Some(MODEL_B));
    assert!(!decisions[0].paid_fallback_billed);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
    assert_eq!(outcome.task_version, Some(task.version));
    let rendered_outcome = serde_json::to_string(&outcome).expect("outcome json");
    let rendered_events = serde_json::to_string(&events(&orch)).expect("events json");
    for secret in [SECRET_A, SECRET_B] {
        assert!(!rendered_outcome.contains(secret));
        assert!(!rendered_events.contains(secret));
    }

    // No vault secret reaches the database bytes.
    assert_absent(&db_path, SECRET_A);
    assert_absent(&db_path, SECRET_B);
}

fn with_usage(turn: &[u8]) -> FixtureResponse {
    let chunk = json!({"choices": [], "usage": {"prompt_tokens": 11, "completion_tokens": 7}});
    let body = String::from_utf8_lossy(turn)
        .replace("data: [DONE]", &format!("data: {chunk}\n\ndata: [DONE]"));
    FixtureResponse::sse(body.into_bytes())
}

#[test]
fn unrecorded_usage_is_summed_across_a_route_switch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-usage.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    rusqlite::Connection::open(&db_path)
        .expect("fault connection")
        .execute_batch(
            "CREATE TRIGGER reject_usage BEFORE INSERT ON events
             WHEN NEW.type = 'cost_evidence_recorded'
             BEGIN SELECT RAISE(ABORT, 'fixture usage failure'); END;",
        )
        .expect("inject usage write failure");
    let server_a = FixtureServer::start(vec![with_usage(TOOL_TURN), quota_error_response()]);
    let server_b = FixtureServer::start(vec![with_usage(CITATION_TURN)]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::new(AtomicU32::new(0))),
        clock.clone(),
        &Redactor::empty(),
    )
    .expect("run task");
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(server_b.request_count(), 1);
    assert_eq!(outcome.usage_unrecorded, 2);
    assert_eq!(outcome.usage_unrecorded_label, Some("storage_error"));
}

/// Route A to route B failover records its decision and handover events on the
/// effective clock while the runner's later events use the raw clock. With the
/// clock watermark 5 seconds ahead the stored event stream goes backwards, yet
/// the usage report, trace and export must stay readable and the watermark
/// (the quota/emergency gate clock) must stay ahead.
#[test]
fn failover_under_an_ahead_clock_watermark_keeps_the_task_reportable() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-watermark.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let watermark = NOW + 5;
    rusqlite::Connection::open(&db_path)
        .expect("watermark connection")
        .execute(
            "INSERT OR REPLACE INTO clock_watermark (name, high_water, updated_at)
             VALUES ('wall_clock', ?1, ?1)",
            [watermark],
        )
        .expect("advance watermark");
    let server_a = FixtureServer::start(vec![with_usage(TOOL_TURN), quota_error_response()]);
    let server_b = FixtureServer::start(vec![with_usage(CITATION_TURN)]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::new(AtomicU32::new(0))),
        clock.clone(),
        &redactor,
    )
    .expect("run task");
    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.usage_unrecorded, 0);
    assert_eq!(server_b.request_count(), 1);

    // The stored stream really is non-monotonic: some earlier event carries
    // the watermark-ahead effective stamp and a later one the raw clock.
    let connection = rusqlite::Connection::open(&db_path).expect("inspect connection");
    let mut stmt = connection
        .prepare(
            "SELECT created_at FROM events WHERE project_id = ?1 AND task_id = ?2 ORDER BY seq ASC",
        )
        .expect("events query");
    let stamps: Vec<i64> = stmt
        .query_map(rusqlite::params![PROJECT, TASK], |row| row.get(0))
        .expect("events rows")
        .collect::<Result<_, _>>()
        .expect("event timestamps");
    assert!(
        stamps.windows(2).any(|pair| pair[1] < pair[0]),
        "expected a backward event timestamp: {stamps:?}"
    );
    drop(stmt);
    drop(connection);

    let report = orch
        .task_usage_report(PROJECT, TASK)
        .expect("usage report stays readable");
    assert_eq!(
        report
            .token_totals
            .iter()
            .find(|row| row.label == TelemetryLabel::ProviderReported)
            .map(|row| row.records),
        Some(2)
    );
    orch.task_trace(PROJECT, TASK, 256)
        .expect("trace stays readable");
    orch.export_task_telemetry(PROJECT, TASK, 256, &redactor)
        .expect("export stays readable");
    assert_eq!(
        orch.clock_watermark().expect("watermark"),
        watermark,
        "the gate clock watermark must not move backwards"
    );
}

#[test]
fn paid_fallback_denial_waits_without_spend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-wait.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, true)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting_for_quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_exhausted"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.provider_turns, 2);
    assert!(outcome.tool_dispatched);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(
        server_b.request_count(),
        0,
        "no spend on the denied fallback"
    );

    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.resume_policy, ResumePolicy::Auto);
    let due = task.next_eligible_at.expect("due time");
    assert!(due > NOW && due <= NOW + 3_600, "due {due}");
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].selected_provider.is_none());
    assert!(decisions[0].exclusions.iter().any(|exclusion| {
        exclusion.reason == "paid_fallback_not_authorized" && exclusion.model == MODEL_B
    }));
    assert_absent(&db_path, SECRET_A);
    assert_absent(&db_path, SECRET_B);
}

#[test]
fn policy_denied_route_waits_without_spend() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-policy.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements {
        policy: ProjectPolicy::ApprovedProviders,
        allowed_providers: Vec::new(),
        ..RouteRequirements::default()
    };
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting_for_quota"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(server_b.request_count(), 0);
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert!(
        decisions[0]
            .exclusions
            .iter()
            .any(|exclusion| { exclusion.reason == "provider_not_allowed" })
    );
}

fn seed_queued_handover_attempt(orch: &mut Orchestrator, clock: &dyn Clock, redactor: &Redactor) {
    orch.database_mut()
        .create_task(PROJECT, TASK, clock, redactor)
        .expect("create task");
    let claim = orch
        .claim_next(PROJECT, "seeder", 60, clock, redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claim.attempt.attempt_number, 1);
    let step1 = CheckpointDraft::minimal(
        1,
        GOAL,
        "read the bound test report and verify the citation",
    );
    orch.checkpoint(PROJECT, TASK, &step1, clock, redactor)
        .expect("step 1 checkpoint");
    let mut step2 = CheckpointDraft::minimal(2, GOAL, "answer from the verified report citation");
    step2.progress = vec!["report_read".into(), "citation_verified".into()];
    step2.verification = vec!["citation_verified".into()];
    step2.external_effects = vec!["read_test_report".into()];
    let checkpoint = orch
        .checkpoint(PROJECT, TASK, &step2, clock, redactor)
        .expect("step 2 checkpoint");
    let idem = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let payload = json!({"project": PROJECT, "report": REPORT_NAME});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &idem,
                effect_id: &idem,
                payload: &payload,
            },
            clock,
            redactor,
        )
        .expect("prepare effect");
    assert!(
        orch.database_mut()
            .try_mark_dispatched(&idem, clock, redactor)
            .expect("dispatch")
            .is_some()
    );
    orch.database_mut()
        .confirm_effect(
            &idem,
            &json!({"report": {"test": "rejects_empty_name", "file": "src/validation.rs", "line": 27}}),
            clock,
            redactor,
        )
        .expect("confirm effect");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.finish(
        &FinishRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: task.version,
            proof: LeaseProof {
                owner: "seeder",
                lease_epoch: claim.lease.lease_epoch,
            },
            outcome: FinishOutcome::Failed {
                reason: "quota_exhausted",
            },
        },
        clock,
        redactor,
    )
    .expect("finish failed");
    let failed = orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("failed task");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: GOAL,
    }];
    let semantic_entries: [ContextEntryDraft<'_>; 0] = [];
    let loss_notes: [&str; 0] = [];
    let build = FailoverHandoverBuildFields {
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 400,
            tokens_after: 200,
        },
        authority_entries: &authority_entries,
        semantic_entries: &semantic_entries,
        loss_notes: &loss_notes,
    };
    let handover_fields = FailoverHandoverFields {
        source_provider: "openai_compatible",
        source_model: MODEL_A,
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version: checkpoint.version,
        context_version: 0,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "quota failover",
        build: Some(build),
    };
    let breaker_key = route_breaker_key(ProviderKind::OpenAiCompatible, ACCOUNT_A, MODEL_A);
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let refs = TaskAuthorityRefs::default();
    let mut random = DeterministicRandom::new(1);
    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: failed.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
                breaker_key: &breaker_key,
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: Some(&handover_fields),
                decision_note: "quota failover",
                authority: None,
                authority_refs: &refs,
            },
            clock,
            &mut random,
            redactor,
        )
        .expect("failover handover");
    let FailoverResolution::Handover { outcome, .. } = resolution else {
        panic!("expected handover resolution");
    };
    assert_eq!(outcome.task.status, TaskStatus::Queued);
    assert_eq!(outcome.task.attempt, 2);
}

#[test]
fn queued_handover_attempt_resumes_on_route_b_in_a_fresh_invocation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-resume.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("resume on route B");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(outcome.checkpoints, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(reads.load(Ordering::SeqCst), 0, "no second report read");
    assert_eq!(server_b.request_count(), 1);
    let resumed_request = &server_b.requests()[0];
    assert!(
        resumed_request
            .header("authorization")
            .expect("route B authorization")
            .contains(SECRET_B)
    );
    assert_eq!(
        resumed_request.body_json().expect("route B body")["model"],
        MODEL_B
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
    let second_key = format!("{PROJECT}:{TASK}:attempt2:read_test_report");
    assert!(matches!(
        orch.database().get_journal(&second_key),
        Err(StorageError::JournalNotFound { .. })
    ));
}

#[test]
fn expired_paid_handover_refuses_to_block_without_provider_calls() {
    struct ExpireAfterClaim {
        reads: AtomicU32,
        expires_at: i64,
    }

    impl Clock for ExpireAfterClaim {
        fn now_unix_seconds(&self) -> i64 {
            // The seeded queued handover makes its first clock read at claim.
            if self.reads.fetch_add(1, Ordering::SeqCst) == 0 {
                NOW
            } else {
                self.expires_at
            }
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-expired-paid-handover.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let observer = open_orchestrator(&db_path, clock.as_ref());
    let queued = observer.database().get_task(PROJECT, TASK).expect("queued");
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, true)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let mut failover = failover_config(&candidates, &requirements, &routes, &policy);
    failover.require_paid_fallback_opt_in = true;
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let expires_at = NOW + i64::from(req.lease_seconds);
    let reads = Arc::new(AtomicU32::new(0));
    let result = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        Arc::new(ExpireAfterClaim {
            reads: AtomicU32::new(0),
            expires_at,
        }),
        &redactor,
    );

    assert_eq!(server_b.request_count(), 0);
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert!(
        matches!(
            result,
            Err(impkeeper_orchestrator::runner::RunnerError::Storage(
                StorageError::LeaseExpired { .. }
            ))
        ),
        "{result:?}"
    );
    let task = observer.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.version, queued.version + 1, "only the claim wrote");
    let lease = observer
        .database()
        .get_lease(PROJECT, TASK)
        .expect("get lease")
        .expect("expired lease retained for recovery");
    assert_eq!(lease.owner, req.owner);
    assert_eq!(lease.expires_at, expires_at);
}

#[test]
fn stale_paid_handover_block_rejects_replacement_task_version() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-paid-handover-takeover.sqlite");
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut stale = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut stale, clock.as_ref(), &redactor);
    let mut successor = open_orchestrator(&db_path, clock.as_ref());
    let mut old_claim = stale
        .claim_next(PROJECT, "runner-test", 60, clock.as_ref(), &redactor)
        .expect("claim handover")
        .expect("first claim");
    fixed.set(old_claim.lease.expires_at);
    successor
        .database_mut()
        .reclaim_stale_lease(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("reclaim at expiry");
    // Reuse the owner name to prove the epoch itself fences a replacement.
    let replacement = successor
        .claim_next(PROJECT, "runner-test", 60, clock.as_ref(), &redactor)
        .expect("claim handover again")
        .expect("replacement claim");
    assert!(replacement.lease.lease_epoch > old_claim.lease.lease_epoch);
    assert!(replacement.task.version > old_claim.task.version);
    // Simulate the old owner's reload yielding the latest version, without
    // giving it the replacement lease epoch.
    old_claim.task.version = stale
        .database()
        .get_task(PROJECT, TASK)
        .expect("task")
        .version;
    assert_eq!(old_claim.task.version, replacement.task.version);
    let result = stale.database_mut().block_delegation_parent(
        DelegationFence::from_claim(&old_claim).expect("old lease and latest version"),
        "paid_fallback_not_authorized",
        clock.as_ref(),
        &redactor,
    );
    assert!(
        matches!(result, Err(StorageError::StaleLease { .. })),
        "{result:?}"
    );

    let task = successor.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.status, replacement.task.status);
    assert_eq!(task.version, replacement.task.version);
    assert_eq!(task.wait_reason, replacement.task.wait_reason);
    assert_eq!(
        successor
            .database()
            .get_lease(PROJECT, TASK)
            .expect("lease"),
        Some(replacement.lease)
    );
}

#[test]
fn handover_attempt_without_failover_config_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-missing.sqlite");
    let root = project_root(dir.path());
    let (_fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let before = orch.database().get_task(PROJECT, TASK).expect("task");
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        RunnerProviderAuth::LoopbackFixture,
        None,
    );
    let reads = Arc::new(AtomicU32::new(0));
    let error = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect_err("missing failover config must fail closed");
    assert_eq!(error.label(), "resume_route_missing");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after.version, before.version);
    assert_eq!(after.status, TaskStatus::Queued);
}

#[test]
fn invalid_failover_inputs_fail_with_failover_config_before_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-validation.sqlite");
    let root = project_root(dir.path());
    let (_fixed, clock) = fixed_clock();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let policy = BackoffPolicy::default();
    let good_routes = [route_entry("http://127.0.0.1:8080")];
    let good = failover_config(&candidates, &requirements, &good_routes, &policy);
    let ok = request(
        &root,
        "http://127.0.0.1:8080",
        RunnerProviderAuth::LoopbackFixture,
        Some(good.clone()),
    );
    validate_request(&ok).expect("valid failover config");

    let fixture = broker_fixture(dir.path(), &_fixed);
    let registry = registry_fixture(dir.path(), &_fixed);
    let cert =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).expect("TLS certificate");
    let transport =
        impkeeper_providers::live_transport::LiveHttpsTransport::with_root_certificates(
            vec![cert.cert.der().clone()],
            2_000,
            65_536,
        )
        .expect("TLS transport");
    let tls = request(
        &root,
        "https://127.0.0.1:8080",
        RunnerProviderAuth::BrokerLoopbackTls {
            broker: fixture,
            gate: registry,
            account_id: ACCOUNT_A.to_string(),
            credential_ref: CREDENTIAL_A.to_string(),
            transport,
        },
        Some(good.clone()),
    );
    let reads = Arc::new(AtomicU32::new(0));
    let redactor = Redactor::empty();
    let service = ServeRequest {
        project_id: tls.project_id,
        project_root: tls.project_root,
        report: tls.report,
        owner: tls.owner,
        lease_seconds: tls.lease_seconds,
        tool_deadline_seconds: tls.tool_deadline_seconds,
        approve_read: tls.approve_read,
        route: tls.route.clone(),
        provider_auth: tls.provider_auth.clone(),
        failover: tls.failover.clone(),
        approvals: None,
        seed: Some(ServeSeed {
            task_id: TASK,
            goal: GOAL,
        }),
        poll_interval_millis: 0,
        max_ticks: Some(1),
        stop_file: None,
        waiting_revalidation: None,
    };
    let run = run_next_task(
        &mut orch,
        &tls,
        counting_job(&root, reads.clone()),
        clock.clone(),
        &redactor,
    );
    assert_eq!(
        run.expect_err("runner rejects TLS with failover").label(),
        "failover_config"
    );
    let tick = impkeeper_orchestrator::service::serve_tick(
        &mut orch,
        &service,
        counting_job(&root, reads.clone()),
        clock.clone(),
        &redactor,
        1,
    );
    assert_eq!(
        tick.expect_err("service rejects TLS with failover").label(),
        "failover_config"
    );
    assert!(
        orch.database()
            .list_tasks(PROJECT)
            .expect("empty queue")
            .is_empty()
    );
    assert_eq!(reads.load(Ordering::SeqCst), 0);

    let mut bad_routes = good_routes.clone();
    bad_routes[0].base_url = "https://example.test";
    let mut bad_session = good.clone();
    bad_session.source_session = "bad session";
    let mut bad_rotation = good.clone();
    bad_rotation.rotation_tokens_after = 500;
    let mut bad_context = good.clone();
    bad_context.target_context_tokens = 0;
    let mut bad_account = good.clone();
    let bad_account_routes = [RunnerFailoverRoute {
        account_id: "bad account",
        ..route_entry("http://127.0.0.1:8080")
    }];
    bad_account.routes = &bad_account_routes;
    let bad_candidates: [RouteCandidate; 0] = [];
    let mut bad_empty_candidates = good.clone();
    bad_empty_candidates.candidates = &bad_candidates;
    let mut bad_wait_attempt = good.clone();
    bad_wait_attempt.wait_attempt = 1_000_001;
    let mut bad_rotation_bounds = good.clone();
    bad_rotation_bounds.rotation_tokens_before = 1_000_000_000_001;
    bad_rotation_bounds.rotation_tokens_after = 1_000_000_000_001;
    let duplicate_routes = [
        route_entry("http://127.0.0.1:8080"),
        route_entry("http://127.0.0.1:8081"),
    ];
    let wrong_version_routes = [RunnerFailoverRoute {
        model_version: "2",
        ..route_entry("http://127.0.0.1:8080")
    }];
    let wrong_provider_routes = [RunnerFailoverRoute {
        provider: ProviderKind::OpenAi,
        ..route_entry("http://127.0.0.1:8080")
    }];
    let mut bad_duplicates = good.clone();
    bad_duplicates.routes = &duplicate_routes;
    let mut bad_uncovered = good.clone();
    bad_uncovered.routes = &wrong_version_routes;
    let mut bad_provider = good.clone();
    bad_provider.routes = &wrong_provider_routes;
    let mut bad_source_provider = good.clone();
    bad_source_provider.source_provider = ProviderKind::Anthropic;
    let mut bad_context_floor = good.clone();
    bad_context_floor.target_context_tokens = (9 + GOAL.len() as u64).saturating_sub(1);
    let bad_model_candidates = [candidate(ACCOUNT_B, "vendor/model-x", false)];
    let bad_model_routes = [RunnerFailoverRoute {
        model: "vendor/model-x",
        ..route_entry("http://127.0.0.1:8080")
    }];
    let mut bad_model_token = good.clone();
    bad_model_token.candidates = &bad_model_candidates;
    bad_model_token.routes = &bad_model_routes;
    let cases: Vec<(RunnerFailover<'_>, &str)> = vec![
        (
            failover_config(&candidates, &requirements, &bad_routes, &policy),
            "base_url",
        ),
        (bad_session, "source_session"),
        (bad_rotation, "rotation"),
        (bad_context, "context"),
        (bad_account, "account"),
        (bad_empty_candidates, "candidates"),
        (bad_wait_attempt, "wait_attempt"),
        (bad_rotation_bounds, "rotation_bounds"),
        (bad_duplicates, "duplicate_routes"),
        (bad_uncovered, "uncovered_candidate"),
        (bad_provider, "route_provider"),
        (bad_source_provider, "source_provider"),
        (bad_context_floor, "context_floor"),
        (bad_model_token, "model_token"),
    ];
    for (failover, marker) in cases {
        let req = request(
            &root,
            "http://127.0.0.1:8080",
            RunnerProviderAuth::LoopbackFixture,
            Some(failover),
        );
        let error = validate_request(&req).expect_err(marker);
        assert_eq!(error.label(), "failover_config", "case {marker}");
    }
    assert!(matches!(
        orch.database().get_task(PROJECT, TASK),
        Err(StorageError::TaskNotFound { .. })
    ));
}

#[test]
fn exhausted_wait_plan_parks_a_manual_wait_without_a_due_time() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-exhausted.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, true)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let mut failover = failover_config(&candidates, &requirements, &routes, &policy);
    failover.wait_attempt = policy.max_attempts;
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.reason.as_deref(), Some("quota_wait_exhausted"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(outcome.provider_turns, 2);
    assert!(outcome.tool_dispatched);
    assert_eq!(server_b.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.resume_policy, ResumePolicy::Manual);
    assert_eq!(task.next_eligible_at, None);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].selected_provider.is_none());
}

#[test]
fn handover_attempt_after_step3_checkpoint_finalizes_after_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-finalize.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let claim = orch
        .claim_next(PROJECT, "seeder2", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claimed handover attempt");
    assert_eq!(claim.attempt.attempt_number, 2);
    let mut step3 = CheckpointDraft::minimal(3, GOAL, "complete");
    step3.progress = vec!["report_read".into(), "citation_verified".into()];
    step3.verification = vec!["citation_verified".into()];
    step3.external_effects = vec!["read_test_report".into()];
    let completion = orch
        .checkpoint(PROJECT, TASK, &step3, clock.as_ref(), &redactor)
        .expect("step 3 checkpoint");
    assert!(completion.version > 2);
    // The worker died after the step-3 checkpoint and before finish; its lease
    // expires and the next invocation must finalize from the checkpoint.
    fixed.advance(120);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("finalize handover attempt");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(outcome.checkpoints, 0);
    assert_eq!(outcome.checkpoint_version, Some(completion.version));
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert_eq!(server_b.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
}

#[test]
fn quota_failure_on_handover_target_does_not_switch_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-target-quota.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let server_b = FixtureServer::start(vec![quota_error_response()]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run handover attempt");

    // Multiple handovers are allowed; when the only configured route is the
    // handover target that just failed, no candidate remains and the task
    // parks in the durable exhausted wait with no second handover.
    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_wait_exhausted"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server_b.request_count(), 1);
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].selected_provider.is_some());
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        1
    );
}

#[test]
fn continuation_quota_failure_without_failover_keeps_waiting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-none.sqlite");
    let root = project_root(dir.path());
    let (_fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let base_url = server_a.base_url();
    let req = request(&root, &base_url, RunnerProviderAuth::LoopbackFixture, None);
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_exhausted"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(
        orch.list_failover_decisions(PROJECT, TASK)
            .expect("decisions")
            .len(),
        0
    );
}

#[test]
fn handover_attempt_with_other_configured_route_fails_resume_route_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-route-missing.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let before = orch.database().get_task(PROJECT, TASK).expect("task");
    let server_c = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_c.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_c = server_c.base_url();
    let candidates = [candidate(ACCOUNT_B, "fixture-model-c", false)];
    let requirements = RouteRequirements::default();
    let routes = [RunnerFailoverRoute {
        model: "fixture-model-c",
        ..route_entry(&base_url_c)
    }];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    validate_request(&req).expect("config itself is valid");
    let reads = Arc::new(AtomicU32::new(0));
    let error = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect_err("handover target route is missing");
    assert_eq!(error.label(), "resume_route_missing");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after.version, before.version);
    assert_eq!(after.status, TaskStatus::Queued);
}

#[test]
fn redacted_failover_note_fails_closed_before_any_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-redaction.sqlite");
    let root = project_root(dir.path());
    let (_fixed, clock) = fixed_clock();
    let canary = "fixture-runner-failover-canary-5b71";
    let redactor = Redactor::new([canary]).expect("redactor");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let mut failover = failover_config(&candidates, &requirements, &routes, &policy);
    failover.decision_note = "quota failover fixture-runner-failover-canary-5b71";
    let req = request(
        &root,
        &base_url_a,
        RunnerProviderAuth::LoopbackFixture,
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));
    let error = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect_err("redacted failover note fails closed");
    assert_eq!(error.label(), "failover_config");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert_eq!(server_a.request_count(), 0);
    assert_eq!(server_b.request_count(), 0);
    assert!(matches!(
        orch.database().get_task(PROJECT, TASK),
        Err(StorageError::TaskNotFound { .. })
    ));
}

#[test]
fn undersized_handover_capacity_fails_the_attempt_with_the_fixed_label() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-capacity.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let mut failover = failover_config(&candidates, &requirements, &routes, &policy);
    // Passes the declared objective-entry lower bound but is below the actual
    // canonical-snapshot protected floor with the builder's entries.
    failover.target_context_tokens = 9 + GOAL.len() as u64;
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(
        outcome.reason.as_deref(),
        Some("handover_context_too_small")
    );
    assert_eq!(outcome.status.as_deref(), Some("failed"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.tool_dispatched);
    assert_eq!(server_b.request_count(), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        0
    );
    assert_eq!(
        orch.list_failover_decisions(PROJECT, TASK)
            .expect("decisions")
            .len(),
        0
    );
}

#[test]
fn session_rotation_handover_attempt_fails_resume_route_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-kind.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let connection = rusqlite::Connection::open(&db_path).expect("open sqlite");
    connection
        .execute(
            "UPDATE task_handovers SET kind = 'session_rotation' WHERE project_id = ?1 AND task_id = ?2",
            params![PROJECT, TASK],
        )
        .expect("retype handover");
    let before = orch.database().get_task(PROJECT, TASK).expect("task");
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let reads = Arc::new(AtomicU32::new(0));
    let error = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect_err("non-failover handover attempt fails closed");
    assert_eq!(error.label(), "resume_route_missing");
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(after.version, before.version);
    assert_eq!(after.status, TaskStatus::Queued);
}

#[test]
fn service_loop_forwards_failover_and_completes_through_route_b() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-service.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let request = ServeRequest {
        project_id: PROJECT,
        project_root: &root,
        report: REPORT_NAME,
        owner: "service-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: &base_url_a,
            model_id: MODEL_A,
            model_version: MODEL_VERSION,
            max_output_tokens: Some(256),
        },
        provider_auth: broker_auth(&broker, dyn_gate(&registry)),
        failover: Some(failover),
        approvals: None,
        seed: Some(ServeSeed {
            task_id: TASK,
            goal: GOAL,
        }),
        poll_interval_millis: 0,
        max_ticks: Some(1),
        stop_file: None,
        waiting_revalidation: Some(TaskRevalidation::all_clear()),
    };
    let reads = Arc::new(AtomicU32::new(0));
    let summary = serve_loop(
        &mut orch,
        &request,
        &mut || counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
        &mut |_tick| {},
    )
    .expect("service loop");
    assert_eq!(summary.contract_version, RUNNER_CONTRACT_VERSION);
    assert_eq!(summary.completed, 1);
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.stop_reason, "tick_limit");
    assert_eq!(server_b.request_count(), 1);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempt, 2);
}

struct ServiceRun {
    summary: ServeSummary,
    ticks: Vec<ServeTick>,
}

#[allow(clippy::too_many_arguments)]
fn run_service_tick(
    orch: &mut Orchestrator,
    root: &Path,
    base_url_a: &str,
    broker: &Arc<Broker>,
    registry: &Arc<CapabilityRegistry>,
    failover: Option<RunnerFailover<'_>>,
    seed: Option<ServeSeed<'_>>,
    clock: Arc<dyn Clock>,
    redactor: &Redactor,
    reads: &Arc<AtomicU32>,
) -> ServiceRun {
    let request = ServeRequest {
        project_id: PROJECT,
        project_root: root,
        report: REPORT_NAME,
        owner: "service-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: base_url_a,
            model_id: MODEL_A,
            model_version: MODEL_VERSION,
            max_output_tokens: Some(256),
        },
        provider_auth: broker_auth(broker, dyn_gate(registry)),
        failover,
        seed,
        approvals: None,
        poll_interval_millis: 0,
        max_ticks: Some(1),
        stop_file: None,
        waiting_revalidation: Some(TaskRevalidation::all_clear()),
    };
    let mut ticks = Vec::new();
    let summary = serve_loop(
        orch,
        &request,
        &mut || counting_job(root, Arc::clone(reads)),
        clock,
        redactor,
        &mut |tick| ticks.push(tick.clone()),
    )
    .expect("service loop");
    ServiceRun { summary, ticks }
}

fn route_for<'a>(
    account: &'a str,
    model: &'a str,
    base_url: &'a str,
    credential_ref: &'a str,
) -> RunnerFailoverRoute<'a> {
    RunnerFailoverRoute {
        provider: ProviderKind::OpenAiCompatible,
        account_id: account,
        model,
        model_version: MODEL_VERSION,
        base_url,
        credential_ref,
    }
}

fn record_account_quota_snapshot(
    orch: &mut Orchestrator,
    account: &str,
    limit: u64,
    used: u64,
    clock: &dyn Clock,
) {
    orch.database_mut()
        .record_quota_snapshot(
            QuotaSnapshotDraft {
                project_id: PROJECT,
                scope: LimitScope::Account,
                scope_ref: account,
                window: QuotaWindow::Daily,
                label: QuotaLabel::Reported,
                limit_value: Some(limit),
                used_value: Some(used),
                reset_at: None,
                window_label: None,
            },
            clock,
        )
        .expect("record quota snapshot");
}

struct ParkedQuotaWait {
    server_a: FixtureServer,
    server_b: FixtureServer,
    broker: Arc<Broker>,
    registry: Arc<CapabilityRegistry>,
    base_url_a: String,
    base_url_b: String,
    due: i64,
    reads: Arc<AtomicU32>,
    parked_version: u32,
}

#[allow(clippy::too_many_arguments)]
fn runner_request_for<'a>(
    root: &'a Path,
    base_url_a: &'a str,
    broker: &Arc<Broker>,
    registry: &Arc<CapabilityRegistry>,
    failover: Option<RunnerFailover<'a>>,
) -> RunnerRequest<'a> {
    RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: GOAL,
        project_root: root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: base_url_a,
            model_id: MODEL_A,
            model_version: MODEL_VERSION,
            max_output_tokens: Some(256),
        },
        provider_auth: broker_auth(broker, dyn_gate(registry)),
        failover,
    }
}

#[allow(clippy::too_many_arguments)]
fn park_quota_wait(
    dir: &Path,
    db_path: &Path,
    root: &Path,
    fixed: &Arc<FixedClock>,
    clock: &Arc<dyn Clock>,
    redactor: &Redactor,
    wait_resume_policy: ResumePolicy,
    via_service_seed: bool,
) -> ParkedQuotaWait {
    let mut orch = open_orchestrator(db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let broker = broker_fixture(dir, fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir, fixed);
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [
        candidate(ACCOUNT_A, MODEL_A, false),
        candidate(ACCOUNT_B, MODEL_B, true),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_for(ACCOUNT_A, MODEL_A, &base_url_a, CREDENTIAL_A),
        route_for(ACCOUNT_B, MODEL_B, &base_url_b, CREDENTIAL_B),
    ];
    let policy = BackoffPolicy::default();
    let mut failover = failover_config(&candidates, &requirements, &routes, &policy);
    failover.wait_resume_policy = wait_resume_policy;
    let reads = Arc::new(AtomicU32::new(0));
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 100, clock.as_ref());
    if via_service_seed {
        let run = run_service_tick(
            &mut orch,
            root,
            &base_url_a,
            &broker,
            &registry,
            Some(failover),
            Some(ServeSeed {
                task_id: TASK,
                goal: GOAL,
            }),
            clock.clone(),
            redactor,
            &reads,
        );
        assert_eq!(run.summary.waiting, 1, "parked wait");
        assert_eq!(run.summary.completed, 0);
        assert_eq!(run.summary.stop_reason, "tick_limit");
    } else {
        let request = runner_request_for(root, &base_url_a, &broker, &registry, Some(failover));
        let outcome = run_next_task(
            &mut orch,
            &request,
            counting_job(root, Arc::clone(&reads)),
            clock.clone(),
            redactor,
        )
        .expect("run task");
        assert_eq!(outcome.outcome, "waiting", "parked wait");
        assert_eq!(outcome.status.as_deref(), Some("waiting_for_quota"));
        assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    }
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(server_b.request_count(), 0);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.resume_policy, wait_resume_policy);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    let due = task.next_eligible_at.expect("due time");
    assert!(due > NOW, "due {due}");
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].selected_provider.is_none());
    assert!(
        decisions[0].exclusions.iter().any(|exclusion| {
            exclusion.reason == "quota_exhausted" && exclusion.model == MODEL_A
        })
    );
    assert!(decisions[0].exclusions.iter().any(|exclusion| {
        exclusion.reason == "paid_fallback_not_authorized" && exclusion.model == MODEL_B
    }));
    ParkedQuotaWait {
        server_a,
        server_b,
        broker,
        registry,
        base_url_a,
        base_url_b,
        due,
        reads,
        parked_version: task.version,
    }
}

fn quota_wake_failover<'a>(
    candidates: &'a [RouteCandidate],
    requirements: &'a RouteRequirements,
    routes: &'a [RunnerFailoverRoute<'a>],
    policy: &'a BackoffPolicy,
) -> RunnerFailover<'a> {
    let mut failover = failover_config(candidates, requirements, routes, policy);
    failover.wait_resume_policy = ResumePolicy::Auto;
    failover
}

#[test]
fn service_wakes_due_quota_wait_after_fresh_quota_snapshot_without_repeating_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-wake.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Auto,
        true,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let candidates = [
        candidate(ACCOUNT_A, MODEL_A, false),
        candidate(ACCOUNT_B, MODEL_B, true),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_for(ACCOUNT_A, MODEL_A, &parked.base_url_a, CREDENTIAL_A),
        route_for(ACCOUNT_B, MODEL_B, &parked.base_url_b, CREDENTIAL_B),
    ];
    let policy = BackoffPolicy::default();

    // Due time reached, but the durable quota snapshot still excludes route A.
    fixed.set(parked.due);
    let failover = quota_wake_failover(&candidates, &requirements, &routes, &policy);
    let refused = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        Some(failover),
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(refused.summary.stop_reason, "tick_limit");
    assert_eq!(refused.summary.skipped, 1);
    assert_eq!(refused.ticks.len(), 1);
    assert_eq!(refused.ticks[0].kind, "skipped");
    assert_eq!(refused.ticks[0].task_id.as_deref(), Some(TASK));
    assert_eq!(
        refused.ticks[0].reason.as_deref(),
        Some("quota_still_exhausted")
    );
    let still = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(still.status, TaskStatus::WaitingForQuota);
    assert_eq!(still.wait_reason.as_deref(), Some("quota"));
    assert_eq!(still.version, parked.parked_version);
    assert_eq!(still.next_eligible_at, Some(parked.due));
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    assert_eq!(parked.server_a.request_count(), 2);
    assert_eq!(parked.server_b.request_count(), 0);
    assert_eq!(parked.reads.load(Ordering::SeqCst), 1);

    // A fresh snapshot reports the reset; the same wait wakes and continues.
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 10, clock.as_ref());
    let failover = quota_wake_failover(&candidates, &requirements, &routes, &policy);
    let woke = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        Some(failover),
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(woke.summary.completed, 1);
    assert_eq!(woke.summary.stop_reason, "tick_limit");
    assert_eq!(woke.ticks.len(), 1);
    assert_eq!(woke.ticks[0].kind, "ran");
    assert_eq!(woke.ticks[0].task_id.as_deref(), Some(TASK));
    assert_eq!(woke.ticks[0].reason.as_deref(), Some("quota_wait_due"));
    let done = woke.ticks[0].runner.clone().expect("runner outcome");
    assert_eq!(done.outcome, "completed");
    assert_eq!(done.status.as_deref(), Some("completed"));
    assert_eq!(done.answer.as_deref(), Some(ANSWER));
    assert_eq!(done.provider_turns, 1);
    assert_eq!(done.checkpoints, 1);
    assert!(!done.tool_dispatched);
    assert_eq!(done.journal_state, Some("confirmed"));
    assert_eq!(parked.server_a.request_count(), 3);
    assert_eq!(parked.server_b.request_count(), 0);
    assert_eq!(parked.reads.load(Ordering::SeqCst), 1);
    let conn = rusqlite::Connection::open(&db_path).expect("open db");
    let journal_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM journal", [], |row| row.get(0))
        .expect("journal count");
    assert_eq!(journal_rows, 1);
    drop(conn);
    let final_task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(final_task.status, TaskStatus::Completed);
    assert_eq!(
        orch.list_failover_decisions(PROJECT, TASK)
            .expect("decisions")
            .len(),
        1
    );
    let continuation = parked
        .server_a
        .requests()
        .into_iter()
        .nth(2)
        .expect("continuation request");
    assert_eq!(continuation.body_json().expect("body")["model"], MODEL_A);
    assert!(
        continuation
            .header("authorization")
            .expect("route A authorization")
            .contains(SECRET_A)
    );
    assert_absent(&db_path, SECRET_A);
    assert_absent(&db_path, SECRET_B);
}

#[test]
fn service_quota_wake_refuses_without_failover_configuration() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-wake-missing.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Auto,
        true,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    fixed.set(parked.due);
    let refused = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        None,
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(refused.summary.stop_reason, "tick_limit");
    assert_eq!(refused.summary.skipped, 1);
    assert_eq!(refused.ticks.len(), 1);
    assert_eq!(refused.ticks[0].kind, "skipped");
    assert_eq!(refused.ticks[0].task_id.as_deref(), Some(TASK));
    assert_eq!(
        refused.ticks[0].reason.as_deref(),
        Some("quota_revalidation_missing")
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.version, parked.parked_version);
    assert_eq!(task.next_eligible_at, Some(parked.due));
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    assert_eq!(parked.server_a.request_count(), 2);
    assert_eq!(parked.server_b.request_count(), 0);
    assert_eq!(parked.reads.load(Ordering::SeqCst), 1);
}

#[test]
fn manual_and_future_due_quota_waits_are_not_discovery_candidates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-manual.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Manual,
        true,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    fixed.set(parked.due);
    let run = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        None,
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(run.summary.stop_reason, "tick_limit");
    assert_eq!(run.summary.idle, 1);
    assert_eq!(run.ticks.len(), 1);
    assert_eq!(run.ticks[0].kind, "idle");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    assert_eq!(task.version, parked.parked_version);
    assert_eq!(parked.server_a.request_count(), 2);
    assert_eq!(parked.server_b.request_count(), 0);
    assert_eq!(parked.reads.load(Ordering::SeqCst), 1);

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-future.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Auto,
        true,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let run = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        None,
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(run.summary.stop_reason, "tick_limit");
    assert_eq!(run.summary.idle, 1);
    assert_eq!(run.ticks.len(), 1);
    assert_eq!(run.ticks[0].kind, "idle");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    assert_eq!(task.version, parked.parked_version);
    assert_eq!(parked.server_a.request_count(), 2);
    assert_eq!(parked.reads.load(Ordering::SeqCst), 1);
}

#[test]
fn due_quota_wait_wakes_before_a_later_queued_task_and_blocks_seed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-order.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Auto,
        true,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, "task-later", clock.as_ref(), &redactor)
        .expect("later queued task");
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 10, clock.as_ref());
    fixed.set(parked.due);
    let candidates = [
        candidate(ACCOUNT_A, MODEL_A, false),
        candidate(ACCOUNT_B, MODEL_B, true),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_for(ACCOUNT_A, MODEL_A, &parked.base_url_a, CREDENTIAL_A),
        route_for(ACCOUNT_B, MODEL_B, &parked.base_url_b, CREDENTIAL_B),
    ];
    let policy = BackoffPolicy::default();
    let failover = quota_wake_failover(&candidates, &requirements, &routes, &policy);
    let woke = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        Some(failover),
        Some(ServeSeed {
            task_id: "seed-task",
            goal: GOAL,
        }),
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(woke.summary.completed, 1);
    assert_eq!(woke.summary.stop_reason, "tick_limit");
    assert_eq!(woke.ticks.len(), 1);
    assert_eq!(woke.ticks[0].kind, "ran");
    assert_eq!(woke.ticks[0].task_id.as_deref(), Some(TASK));
    assert_eq!(woke.ticks[0].reason.as_deref(), Some("quota_wait_due"));
    let later = orch
        .database()
        .get_task(PROJECT, "task-later")
        .expect("later task");
    assert_eq!(later.status, TaskStatus::Queued);
    assert!(
        orch.database().get_task(PROJECT, "seed-task").is_err(),
        "seed submitted despite a due quota wait"
    );
}

#[test]
fn released_emergency_stop_halted_quota_wait_is_refused_without_mutation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-halted.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Auto,
        true,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let report = orch
        .database_mut()
        .activate_emergency_stop("owner", clock.as_ref())
        .expect("activate emergency stop");
    orch.database_mut()
        .release_emergency_stop("owner", report.state.version, &[], clock.as_ref())
        .expect("release without selection");
    assert_eq!(
        orch.database()
            .emergency_stop_task_gate(PROJECT, TASK)
            .expect("task gate"),
        Some("emergency_stop_not_released")
    );
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 10, clock.as_ref());
    fixed.set(parked.due);
    let candidates = [
        candidate(ACCOUNT_A, MODEL_A, false),
        candidate(ACCOUNT_B, MODEL_B, true),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_for(ACCOUNT_A, MODEL_A, &parked.base_url_a, CREDENTIAL_A),
        route_for(ACCOUNT_B, MODEL_B, &parked.base_url_b, CREDENTIAL_B),
    ];
    let policy = BackoffPolicy::default();
    let failover = quota_wake_failover(&candidates, &requirements, &routes, &policy);
    let refused = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        Some(failover),
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(refused.summary.stop_reason, "tick_limit");
    assert_eq!(refused.summary.skipped, 1);
    assert_eq!(refused.ticks.len(), 1);
    assert_eq!(refused.ticks[0].kind, "skipped");
    assert_eq!(refused.ticks[0].task_id.as_deref(), Some(TASK));
    assert_eq!(
        refused.ticks[0].reason.as_deref(),
        Some("emergency_stop_not_released")
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.version, parked.parked_version);
    assert_eq!(task.next_eligible_at, Some(parked.due));
    assert_eq!(
        orch.database()
            .emergency_stop_task_gate(PROJECT, TASK)
            .expect("task gate"),
        Some("emergency_stop_not_released"),
        "halt selection cleared by the refused wake"
    );
    assert_eq!(parked.server_a.request_count(), 2);
    assert_eq!(parked.server_b.request_count(), 0);
    assert_eq!(parked.reads.load(Ordering::SeqCst), 1);
}

#[test]
fn earlier_due_waiting_task_is_woken_before_a_later_due_quota_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-waiting-order.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, "task-waiting", clock.as_ref(), &redactor)
            .expect("waiting task");
        let claimed = orch
            .claim_next(PROJECT, "setup", 60, clock.as_ref(), &redactor)
            .expect("claim")
            .expect("claimed");
        assert_eq!(claimed.task.task_id, "task-waiting");
        let current = orch
            .database()
            .get_task(PROJECT, "task-waiting")
            .expect("task");
        orch.wait(
            &WaitRequest {
                project_id: PROJECT,
                task_id: "task-waiting",
                expected_version: current.version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Auto,
                next_eligible_at: Some(NOW),
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("wait");
    }
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Auto,
        false,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 10, clock.as_ref());
    fixed.set(parked.due);
    let candidates = [
        candidate(ACCOUNT_A, MODEL_A, false),
        candidate(ACCOUNT_B, MODEL_B, true),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_for(ACCOUNT_A, MODEL_A, &parked.base_url_a, CREDENTIAL_A),
        route_for(ACCOUNT_B, MODEL_B, &parked.base_url_b, CREDENTIAL_B),
    ];
    let policy = BackoffPolicy::default();
    let failover = quota_wake_failover(&candidates, &requirements, &routes, &policy);
    let run = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        Some(failover),
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(run.summary.stop_reason, "tick_limit");
    assert_eq!(run.summary.busy, 1);
    assert_eq!(run.summary.skipped, 0);
    assert_eq!(run.ticks.len(), 1);
    assert_eq!(run.ticks[0].kind, "busy");
    assert_eq!(run.ticks[0].task_id.as_deref(), Some("task-waiting"));
    assert_eq!(run.ticks[0].reason.as_deref(), Some("goal_missing"));
    let quota_task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(quota_task.status, TaskStatus::WaitingForQuota);
    assert_eq!(quota_task.version, parked.parked_version);
    assert_eq!(parked.server_a.request_count(), 2);
    assert_eq!(parked.reads.load(Ordering::SeqCst), 1);
}

#[test]
fn earlier_busy_crashed_candidate_does_not_hide_a_later_due_quota_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-crashed-order.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, "task-crashed", clock.as_ref(), &redactor)
            .expect("crashed task");
        let claimed = orch
            .claim_next(PROJECT, "crashed-worker", 60, clock.as_ref(), &redactor)
            .expect("claim")
            .expect("claimed");
        assert_eq!(claimed.task.task_id, "task-crashed");
    }
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Auto,
        false,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 10, clock.as_ref());
    fixed.set(parked.due);
    let candidates = [
        candidate(ACCOUNT_A, MODEL_A, false),
        candidate(ACCOUNT_B, MODEL_B, true),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_for(ACCOUNT_A, MODEL_A, &parked.base_url_a, CREDENTIAL_A),
        route_for(ACCOUNT_B, MODEL_B, &parked.base_url_b, CREDENTIAL_B),
    ];
    let policy = BackoffPolicy::default();
    let failover = quota_wake_failover(&candidates, &requirements, &routes, &policy);
    let woke = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        Some(failover),
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(woke.summary.completed, 1);
    assert_eq!(woke.summary.busy, 0);
    assert_eq!(woke.ticks.len(), 1);
    assert_eq!(woke.ticks[0].kind, "ran");
    assert_eq!(woke.ticks[0].task_id.as_deref(), Some(TASK));
    assert_eq!(woke.ticks[0].reason.as_deref(), Some("quota_wait_due"));
    let crashed = orch
        .database()
        .get_task(PROJECT, "task-crashed")
        .expect("crashed task");
    assert_eq!(crashed.status, TaskStatus::Running);
    assert!(
        orch.database()
            .get_lease(PROJECT, "task-crashed")
            .expect("crashed lease")
            .is_some()
    );
}

#[test]
fn due_retrying_head_precedes_a_later_due_quota_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-retrying-order.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, "task-retrying", clock.as_ref(), &redactor)
            .expect("retrying task");
        let task = orch
            .database()
            .get_task(PROJECT, "task-retrying")
            .expect("task");
        orch.retry_later(
            PROJECT,
            "task-retrying",
            task.version,
            Some(NOW + 1),
            clock.as_ref(),
            &redactor,
        )
        .expect("retry later");
    }
    let parked = park_quota_wait(
        dir.path(),
        &db_path,
        &root,
        &fixed,
        &clock,
        &redactor,
        ResumePolicy::Auto,
        false,
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 10, clock.as_ref());
    fixed.set(parked.due.max(NOW + 1));
    let candidates = [
        candidate(ACCOUNT_A, MODEL_A, false),
        candidate(ACCOUNT_B, MODEL_B, true),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_for(ACCOUNT_A, MODEL_A, &parked.base_url_a, CREDENTIAL_A),
        route_for(ACCOUNT_B, MODEL_B, &parked.base_url_b, CREDENTIAL_B),
    ];
    let policy = BackoffPolicy::default();
    let failover = quota_wake_failover(&candidates, &requirements, &routes, &policy);
    let run = run_service_tick(
        &mut orch,
        &root,
        &parked.base_url_a,
        &parked.broker,
        &parked.registry,
        Some(failover),
        None,
        clock.clone(),
        &redactor,
        &parked.reads,
    );
    assert_eq!(run.summary.stop_reason, "head_skipped");
    assert_eq!(run.summary.skipped, 1);
    assert_eq!(run.ticks.len(), 1);
    assert_eq!(run.ticks[0].kind, "skipped");
    assert_eq!(run.ticks[0].task_id.as_deref(), Some("task-retrying"));
    assert_eq!(run.ticks[0].reason.as_deref(), Some("retrying_head"));
    let quota_task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(quota_task.status, TaskStatus::WaitingForQuota);
    assert_eq!(quota_task.version, parked.parked_version);
    assert_eq!(parked.server_a.request_count(), 2);
    assert_eq!(parked.reads.load(Ordering::SeqCst), 1);
}

struct SwitchClock(AtomicI64);

impl SwitchClock {
    fn set(&self, now: i64) {
        self.0.store(now, Ordering::SeqCst);
    }
}

impl Clock for SwitchClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct GateServer {
    addr: SocketAddr,
    shutdown: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
    received: Receiver<usize>,
    releases: Vec<SyncSender<()>>,
}

impl GateServer {
    fn start(script: Vec<(u16, Vec<u8>, bool)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind gate listener");
        let addr = listener.local_addr().expect("gate addr");
        let shutdown = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = shutdown.clone();
        let (received_tx, received) = channel();
        let mut releases = Vec::new();
        let mut receivers = Vec::new();
        let mut gated = Vec::new();
        for (status, body, gate) in script {
            let (tx, rx) = sync_channel::<()>(1);
            releases.push(tx);
            receivers.push(rx);
            gated.push((status, body, gate));
        }
        let handle = thread::spawn(move || {
            for (index, incoming) in listener.incoming().enumerate() {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = incoming else {
                    continue;
                };
                let stream_for_read = stream.try_clone().expect("clone gate stream");
                let mut reader = BufReader::new(stream_for_read);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let done = line == "\r\n" || line == "\n";
                    head.push_str(&line);
                    if done {
                        break;
                    }
                }
                let length = head
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut request_body = vec![0u8; length];
                let _ = reader.read_exact(&mut request_body);
                let _ = received_tx.send(index + 1);
                let Some((status, response, gate)) = gated.get(index) else {
                    break;
                };
                if *gate {
                    let _ = receivers[index].recv_timeout(Duration::from_secs(5));
                }
                let content_type = if *status == 200 {
                    "text/event-stream"
                } else {
                    "application/json"
                };
                let header = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    response.len()
                );
                let mut stream = stream;
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(response);
                let _ = stream.flush();
                if gated.len() == index + 1 {
                    break;
                }
            }
        });
        Self {
            addr,
            shutdown,
            handle: Some(handle),
            received,
            releases,
        }
    }

    fn port(&self) -> u16 {
        self.addr.port()
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    fn wait_request(&self, count: usize) {
        loop {
            let seen = self
                .received
                .recv_timeout(Duration::from_secs(5))
                .expect("timed out waiting for request");
            if seen >= count {
                return;
            }
        }
    }

    fn release(&self, index: usize) {
        self.releases[index]
            .send(())
            .expect("release gate response");
    }
}

impl Drop for GateServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn finish_failover_re_fences_lease_before_provider_failure_handler() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-fence.sqlite");
    let root = project_root(dir.path());
    let (fixed, _unused) = fixed_clock();
    let switch = Arc::new(SwitchClock(AtomicI64::new(NOW)));
    let clock: Arc<dyn Clock> = switch.clone();
    let gate = GateServer::start(vec![
        (200, TOOL_TURN.to_vec(), false),
        (
            429,
            json!({"error": {"code": "insufficient_quota", "message": "quota exhausted"}})
                .to_string()
                .into_bytes(),
            true,
        ),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, gate.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_a = gate.base_url();
    let base_url_b = server_b.base_url();
    let db_for_thread = db_path.clone();
    let root_for_thread = root.clone();
    let clock_for_thread = clock.clone();
    let handle = thread::spawn(move || {
        let mut orch = open_orchestrator(&db_for_thread, clock_for_thread.as_ref());
        let redactor = Redactor::empty();
        let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
        let requirements = RouteRequirements::default();
        let routes = [route_entry(&base_url_b)];
        let policy = BackoffPolicy::default();
        let failover = failover_config(&candidates, &requirements, &routes, &policy);
        let req = request(
            &root_for_thread,
            &base_url_a,
            broker_auth(&broker, dyn_gate(&registry)),
            Some(failover),
        );
        let reads = Arc::new(AtomicU32::new(0));
        run_next_task(
            &mut orch,
            &req,
            counting_job(&root_for_thread, reads),
            clock_for_thread,
            &redactor,
        )
        .expect("run task")
    });
    gate.wait_request(2);
    switch.set(NOW + 120);
    gate.release(1);
    let outcome = handle.join().expect("join runner");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("lease_expired"));
    assert_eq!(outcome.status.as_deref(), Some("running"));
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.checkpoints, 2);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(server_b.request_count(), 0, "no route B request");
    let orch = open_orchestrator(&db_path, clock.as_ref());
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    assert_eq!(task.wait_reason, None);
    assert_eq!(outcome.task_version, Some(task.version));
    assert_eq!(
        orch.list_failover_decisions(PROJECT, TASK)
            .expect("decisions")
            .len(),
        0
    );
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        0
    );
    let idem_key = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    assert_eq!(
        orch.database()
            .get_journal(&idem_key)
            .expect("journal")
            .state,
        JournalState::Confirmed
    );
}

/// Two loopback routes, their grants and a consent registry.
struct RetryRoutes {
    server_a: FixtureServer,
    server_b: FixtureServer,
    broker: Arc<Broker>,
    registry: Arc<CapabilityRegistry>,
}

fn retry_routes(
    dir: &Path,
    clock: &Arc<FixedClock>,
    script_a: Vec<FixtureResponse>,
    script_b: Vec<FixtureResponse>,
) -> RetryRoutes {
    let server_a = FixtureServer::start(script_a);
    let server_b = FixtureServer::start(script_b);
    let broker = broker_fixture(dir, clock);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir, clock);
    RetryRoutes {
        server_a,
        server_b,
        broker,
        registry,
    }
}

/// One service tick over a freshly opened database, so every number it uses
/// comes from durable state.
#[allow(clippy::too_many_arguments)]
fn restarted_tick(
    db_path: &Path,
    root: &Path,
    routes: &RetryRoutes,
    policy: &BackoffPolicy,
    paid_fallback_authorized: bool,
    seed: bool,
    clock: &Arc<dyn Clock>,
    reads: &Arc<AtomicU32>,
) -> ServiceRun {
    let base_url_a = routes.server_a.base_url();
    let base_url_b = routes.server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, true)];
    let requirements = RouteRequirements {
        paid_fallback_authorized,
        ..RouteRequirements::default()
    };
    let table = [route_entry(&base_url_b)];
    let failover = quota_wake_failover(&candidates, &requirements, &table, policy);
    let mut orch = open_orchestrator(db_path, clock.as_ref());
    run_service_tick(
        &mut orch,
        root,
        &base_url_a,
        &routes.broker,
        &routes.registry,
        Some(failover),
        seed.then_some(ServeSeed {
            task_id: TASK,
            goal: GOAL,
        }),
        clock.clone(),
        &Redactor::empty(),
        reads,
    )
}

fn stored_task(db_path: &Path, clock: &dyn Clock) -> impkeeper_storage::Task {
    open_orchestrator(db_path, clock)
        .database()
        .get_task(PROJECT, TASK)
        .expect("task")
}

#[test]
fn quota_waits_back_off_across_restarts_and_park_after_max_attempts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("quota-backoff.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let mut script = vec![FixtureResponse::sse(TOOL_TURN.to_vec())];
    script.extend((0..7).map(|_| quota_error_response()));
    let routes = retry_routes(
        dir.path(),
        &fixed,
        script,
        vec![FixtureResponse::sse(CITATION_TURN.to_vec())],
    );
    let policy = BackoffPolicy {
        base_ms: 10_000,
        max_ms: 25_000,
        max_attempts: 4,
        jitter_divisor: 4,
    };
    let reads = Arc::new(AtomicU32::new(0));
    let tick = |paid: bool, seed: bool| {
        restarted_tick(
            &db_path, &root, &routes, &policy, paid, seed, &clock, &reads,
        )
    };

    let first = tick(false, true);
    assert_eq!(first.summary.waiting, 1);
    // base, doubled, then capped by max_ms twice.
    let ranges = [10..=13, 20..=25, 25..=25, 25..=25];
    for (index, range) in ranges.into_iter().enumerate() {
        let task = stored_task(&db_path, clock.as_ref());
        assert_eq!(task.status, TaskStatus::WaitingForQuota, "wait {index}");
        let due = task.next_eligible_at.expect("due");
        assert!(
            range.contains(&(due - task.updated_at)),
            "wait {index}: {}",
            due - task.updated_at
        );
        let requests = routes.server_a.request_count();
        assert_eq!(requests, index + 2);

        fixed.set(due - 1);
        let early = tick(false, false);
        assert_eq!(early.ticks[0].kind, "idle", "wait {index}");
        assert_eq!(routes.server_a.request_count(), requests);

        fixed.set(due);
        let woke = tick(false, false);
        assert_eq!(woke.ticks[0].reason.as_deref(), Some("quota_wait_due"));
        assert_eq!(routes.server_a.request_count(), requests + 1);
    }

    let parked = stored_task(&db_path, clock.as_ref());
    assert_eq!(parked.status, TaskStatus::Waiting);
    assert_eq!(parked.wait_reason.as_deref(), Some("quota"));
    assert_eq!(parked.resume_policy, ResumePolicy::Manual);
    assert_eq!(parked.next_eligible_at, None);
    assert_eq!(
        open_orchestrator(&db_path, clock.as_ref())
            .list_failover_decisions(PROJECT, TASK)
            .expect("decisions")
            .len(),
        5
    );
    fixed.set(fixed.now_unix_seconds() + 86_400);
    let idle = tick(false, false);
    assert_eq!(idle.ticks[0].kind, "idle");
    assert_eq!(routes.server_a.request_count(), 6);

    // An owner resume allows exactly one more request.
    let resume = |version: u32| {
        open_orchestrator(&db_path, clock.as_ref())
            .database_mut()
            .resume_task(PROJECT, TASK, version, clock.as_ref(), &Redactor::empty())
            .expect("owner resume");
    };
    resume(parked.version);
    let again = tick(false, false);
    let outcome = again.ticks[0].runner.clone().expect("runner outcome");
    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_wait_exhausted"));
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert_eq!(routes.server_a.request_count(), 7);
    assert_eq!(routes.server_b.request_count(), 0);

    // An authorized fallback is still selected after the last attempt.
    resume(stored_task(&db_path, clock.as_ref()).version);
    let handed = tick(true, false);
    assert_eq!(handed.summary.completed, 1, "{:?}", handed.ticks);
    assert_eq!(routes.server_a.request_count(), 8);
    assert_eq!(routes.server_b.request_count(), 1);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[test]
fn reported_reset_is_followed_only_when_it_is_ahead_and_attempts_remain() {
    const START: i64 = 2_000_000_000;
    let reset_reply =
        |reset: i64| quota_error_response().with_header("x-ratelimit-reset-at", reset.to_string());
    // A reset that is already over falls back to the backoff; a future one is
    // followed, but not once the attempts are used up.
    for (reset, expected_delay) in [(START - 100, 10..=13), (START + 500, 500..=500)] {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("quota-reset.sqlite");
        let root = project_root(dir.path());
        let (fixed, clock) = fixed_clock();
        fixed.set(START);
        let routes = retry_routes(
            dir.path(),
            &fixed,
            vec![
                FixtureResponse::sse(TOOL_TURN.to_vec()),
                reset_reply(reset),
                reset_reply(START + 5_000),
            ],
            Vec::new(),
        );
        let policy = BackoffPolicy {
            max_attempts: 1,
            base_ms: 10_000,
            ..BackoffPolicy::default()
        };
        let reads = Arc::new(AtomicU32::new(0));
        let tick = |seed: bool| {
            restarted_tick(
                &db_path, &root, &routes, &policy, false, seed, &clock, &reads,
            )
        };
        tick(true);
        let task = stored_task(&db_path, clock.as_ref());
        let due = task.next_eligible_at.expect("due");
        assert!(
            expected_delay.contains(&(due - START)),
            "reset {reset}: {}",
            due - START
        );
        fixed.set(due);
        tick(false);
        let parked = stored_task(&db_path, clock.as_ref());
        assert_eq!(parked.status, TaskStatus::Waiting, "reset {reset}");
        assert_eq!(parked.next_eligible_at, None);
        assert_eq!(routes.server_a.request_count(), 3);
    }
}

/// After a backward clock jump the wait is planned from the durable clock
/// watermark, so a reset that is not ahead of it must not end the backoff.
#[test]
fn reported_reset_behind_the_clock_watermark_uses_the_backoff() {
    const START: i64 = 2_000_000_000;
    // Shorter than the 60 s lease, so the claim stays live.
    const WATERMARK: i64 = START + 30;
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("quota-watermark.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    fixed.set(START);
    let routes = retry_routes(
        dir.path(),
        &fixed,
        vec![
            FixtureResponse::sse(TOOL_TURN.to_vec()),
            quota_error_response().with_header("x-ratelimit-reset-at", (START + 20).to_string()),
        ],
        Vec::new(),
    );
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .record_breaker_failure(
            PROJECT,
            "unrelated-route",
            impkeeper_core::quota::FailureClass::Outage,
            3,
            60,
            &FixedClock::new(WATERMARK),
        )
        .expect("advance the watermark");
    assert_eq!(orch.clock_watermark().expect("watermark"), WATERMARK);
    drop(orch);

    let policy = BackoffPolicy {
        base_ms: 10_000,
        ..BackoffPolicy::default()
    };
    let reads = Arc::new(AtomicU32::new(0));
    restarted_tick(
        &db_path, &root, &routes, &policy, false, true, &clock, &reads,
    );

    assert_eq!(routes.server_a.request_count(), 2);
    let task = stored_task(&db_path, clock.as_ref());
    assert_eq!(task.status, TaskStatus::WaitingForQuota);
    let delay = task.next_eligible_at.expect("due") - WATERMARK;
    assert!((10..=13).contains(&delay), "planned delay: {delay}");
}

#[test]
fn refused_wake_runs_later_work_and_the_same_loop_completes_after_the_quota_returns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("quota-refused-loop.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let routes = retry_routes(
        dir.path(),
        &fixed,
        vec![
            FixtureResponse::sse(TOOL_TURN.to_vec()),
            quota_error_response(),
            FixtureResponse::sse(TOOL_TURN.to_vec()),
            FixtureResponse::sse(CITATION_TURN.to_vec()),
            FixtureResponse::sse(CITATION_TURN.to_vec()),
        ],
        Vec::new(),
    );
    let mut later_grant = grant("grant-a-later", CREDENTIAL_A, routes.server_a.port());
    later_grant.task_id = Some("task-2".into());
    routes.broker.store_grant(later_grant).expect("later grant");
    let policy = BackoffPolicy::default();
    let reads = Arc::new(AtomicU32::new(0));
    restarted_tick(
        &db_path, &root, &routes, &policy, false, true, &clock, &reads,
    );

    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 100, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, "task-2", clock.as_ref(), &redactor)
        .expect("later task");
    orch.checkpoint(
        PROJECT,
        "task-2",
        &CheckpointDraft::minimal(1, GOAL, "read the report"),
        clock.as_ref(),
        &redactor,
    )
    .expect("later goal");
    let waiting = stored_task(&db_path, clock.as_ref());
    let checkpoint = || {
        open_orchestrator(&db_path, clock.as_ref())
            .database()
            .latest_checkpoint_version(PROJECT, TASK)
            .expect("checkpoint")
            .expect("retained")
            .version
    };
    let retained = checkpoint();
    let history = || events(&open_orchestrator(&db_path, clock.as_ref())).len();
    let recorded = history();
    assert!(recorded > 0, "the parked task has events");
    let due = waiting.next_eligible_at.expect("due");
    fixed.set(due);

    let base_url_a = routes.server_a.base_url();
    let base_url_b = routes.server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, true)];
    let requirements = RouteRequirements::default();
    let table = [route_entry(&base_url_b)];
    let request = ServeRequest {
        project_id: PROJECT,
        project_root: &root,
        report: REPORT_NAME,
        owner: "service-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url: &base_url_a,
            model_id: MODEL_A,
            model_version: MODEL_VERSION,
            max_output_tokens: Some(256),
        },
        provider_auth: broker_auth(&routes.broker, dyn_gate(&routes.registry)),
        failover: Some(quota_wake_failover(
            &candidates,
            &requirements,
            &table,
            &policy,
        )),
        seed: None,
        approvals: None,
        poll_interval_millis: 0,
        max_ticks: Some(5),
        stop_file: None,
        waiting_revalidation: Some(TaskRevalidation::all_clear()),
    };
    let mut ticks = Vec::new();
    let summary = serve_loop(
        &mut orch,
        &request,
        &mut || counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
        &mut |tick| {
            ticks.push(tick.clone());
            match tick.tick {
                1 => {
                    assert_eq!(stored_task(&db_path, clock.as_ref()), waiting);
                    assert_eq!(checkpoint(), retained);
                    assert_eq!(history(), recorded);
                    assert_eq!(routes.server_a.request_count(), 2);
                    // The quota returns one second before the deferral ends.
                    // The deferral counts from the refusing tick, so moving the
                    // clock in this callback must not extend it.
                    fixed.set(due + 4);
                    record_account_quota_snapshot(
                        &mut open_orchestrator(&db_path, clock.as_ref()),
                        ACCOUNT_A,
                        100,
                        10,
                        clock.as_ref(),
                    );
                }
                3 => {
                    assert_eq!(tick.kind, "idle", "still deferred");
                    assert_eq!(stored_task(&db_path, clock.as_ref()), waiting);
                    assert_eq!(history(), recorded);
                    assert_eq!(routes.server_a.request_count(), 4);
                    fixed.set(due + 5);
                }
                _ => {}
            }
        },
    )
    .expect("service loop");

    assert_eq!(summary.stop_reason, "tick_limit");
    assert_eq!(summary.skipped, 1);
    assert_eq!(summary.completed, 2);
    assert_eq!(summary.idle, 2);
    assert_eq!(
        ticks[0].reason.as_deref(),
        Some("quota_still_exhausted"),
        "{ticks:?}"
    );
    assert_eq!(ticks[1].task_id.as_deref(), Some("task-2"));
    assert_eq!(ticks[3].task_id.as_deref(), Some(TASK));
    assert_eq!(ticks[3].reason.as_deref(), Some("quota_wait_due"));
    let resumed = ticks[3].runner.clone().expect("runner outcome");
    assert!(!resumed.tool_dispatched);
    assert_eq!(reads.load(Ordering::SeqCst), 2, "one read per task");
    assert_eq!(routes.server_a.request_count(), 5);
    assert_eq!(routes.server_b.request_count(), 0);
}

#[test]
fn fallback_to_an_unsourced_target_is_excluded_without_a_request() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-failover-disclosure.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    assert!(
        registry
            .record_disclosure_profile(
                ProviderKind::OpenAiCompatible,
                ACCOUNT_B,
                MODEL_B,
                MODEL_VERSION,
                &Default::default(),
            )
            .expect("withdraw B")
    );
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        &base_url_a,
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::new(AtomicU32::new(0))),
        clock.clone(),
        &redactor,
    )
    .expect("run task");

    assert_eq!(outcome.outcome, "waiting");
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(server_b.request_count(), 0);
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert!(decisions[0].selected_provider.is_none());
    assert!(decisions[0].exclusions.iter().any(|exclusion| {
        exclusion.reason == "disclosure_not_allowed" && exclusion.model == MODEL_B
    }));
}

#[test]
fn quota_wake_does_not_count_an_unsourced_fallback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("service-quota-wake-disclosure.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    // The third answer is there: a wrong wake would reach it.
    let server_a = FixtureServer::start(vec![
        FixtureResponse::sse(TOOL_TURN.to_vec()),
        quota_error_response(),
        FixtureResponse::sse(CITATION_TURN.to_vec()),
    ]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-a", CREDENTIAL_A, server_a.port()))
        .expect("store grant A");
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let record_b = |profile| {
        assert!(
            registry
                .record_disclosure_profile(
                    ProviderKind::OpenAiCompatible,
                    ACCOUNT_B,
                    MODEL_B,
                    MODEL_VERSION,
                    &profile,
                )
                .expect("record B")
        );
    };
    record_b(Default::default());
    let base_url_a = server_a.base_url();
    let base_url_b = server_b.base_url();
    let candidates = [
        candidate(ACCOUNT_A, MODEL_A, false),
        candidate(ACCOUNT_B, MODEL_B, false),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_for(ACCOUNT_A, MODEL_A, &base_url_a, CREDENTIAL_A),
        route_for(ACCOUNT_B, MODEL_B, &base_url_b, CREDENTIAL_B),
    ];
    let policy = BackoffPolicy::default();
    let reads = Arc::new(AtomicU32::new(0));
    record_account_quota_snapshot(&mut orch, ACCOUNT_A, 100, 100, clock.as_ref());
    let request = runner_request_for(
        &root,
        &base_url_a,
        &broker,
        &registry,
        Some(quota_wake_failover(
            &candidates,
            &requirements,
            &routes,
            &policy,
        )),
    );
    let outcome = run_next_task(
        &mut orch,
        &request,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("run task");
    assert_eq!(outcome.status.as_deref(), Some("waiting_for_quota"));
    let due = orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task")
        .next_eligible_at
        .expect("due time");
    fixed.set(due);

    let tick = |orch: &mut Orchestrator| {
        run_service_tick(
            orch,
            &root,
            &base_url_a,
            &broker,
            &registry,
            Some(quota_wake_failover(
                &candidates,
                &requirements,
                &routes,
                &policy,
            )),
            None,
            clock.clone(),
            &redactor,
            &reads,
        )
    };
    let refused = tick(&mut orch);
    assert_eq!(refused.ticks[0].kind, "skipped");
    let still = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(still.status, TaskStatus::WaitingForQuota);
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(server_b.request_count(), 0);

    // With terms for B the same tick wakes the task: only they were missing.
    record_b(fixture_disclosure());
    let woke = tick(&mut orch);
    assert_eq!(woke.ticks[0].kind, "ran");
    assert_eq!(server_a.request_count(), 3);
    assert_eq!(server_b.request_count(), 0);
}

/// Renders the retained canonical snapshot of the seeded handover attempt the
/// way the runner delivers it (entries as `kind: content` lines).
fn seeded_handover_context(orch: &Orchestrator) -> String {
    orch.context_continuation(PROJECT, TASK, "openai_compatible", MODEL_B, Some(100_000))
        .expect("continuation")
        .entries
        .iter()
        .map(|entry| format!("{}: {}", entry.kind, entry.content))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn handover_continuation_delivers_the_canonical_snapshot_and_records_compression() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-handover-context.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let expected = seeded_handover_context(&orch);
    assert!(expected.contains(&format!("objective: {GOAL}")));
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("resume on route B");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(server_b.request_count(), 1);
    let body = server_b.requests()[0].body_json().expect("body");
    let messages = body["messages"].as_array().expect("messages");
    let delivered = messages
        .iter()
        .filter_map(|message| message["content"].as_str())
        .find(|content| content.starts_with("Retained context from the handover snapshot:\n"))
        .expect("context message");
    assert_eq!(
        delivered,
        format!("Retained context from the handover snapshot:\n{expected}\n\n{GOAL}")
    );
    let outcomes = orch
        .list_step_outcomes(PROJECT, TASK)
        .expect("step outcomes");
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].kind, StepKind::Compression);
    assert_eq!(outcomes[0].fingerprint, "handover_context:1");
    let report = orch.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(report.compressions.value, Some(1));
    assert_eq!(report.compression_signals.value, Some(0));
}

#[test]
fn compression_signal_suppresses_handover_context_compression() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-handover-suppressed.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    orch.report_compression_incompatibility(
        CompressionSignalDraft {
            project_id: PROJECT,
            task_id: TASK,
            model: MODEL_B,
            action: RUNNER_HANDOVER_CONTEXT_ACTION,
            actor: "owner",
        },
        clock.as_ref(),
        &redactor,
    )
    .expect("signal");
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let expected = seeded_handover_context(&orch);
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("resume on route B");

    assert_eq!(outcome.outcome, "completed");
    assert_eq!(server_b.request_count(), 1);
    let body = server_b.requests()[0].body_json().expect("body");
    let messages = body["messages"].as_array().expect("messages");
    let delivered = messages
        .iter()
        .filter_map(|message| message["content"].as_str())
        .find(|content| content.starts_with("Retained context from the handover snapshot:\n"))
        .expect("context message");
    assert_eq!(
        delivered,
        format!("Retained context from the handover snapshot:\n{expected}\n\n{GOAL}")
    );
    assert!(delivered.contains(&format!("objective: {GOAL}")));
    assert!(
        orch.list_step_outcomes(PROJECT, TASK)
            .expect("step outcomes")
            .is_empty()
    );
    let report = orch.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(report.compressions.value, Some(0));
    assert_eq!(report.compression_signals.value, Some(1));
    assert_eq!(
        orch.database()
            .active_compression_signals(PROJECT)
            .expect("active signals")
            .len(),
        1
    );
    assert_eq!(
        orch.request_semantic_compression(
            CompressionRequestDraft {
                project_id: PROJECT,
                task_id: TASK,
                model: MODEL_B,
                action: RUNNER_HANDOVER_CONTEXT_ACTION,
                resource: RotationResource {
                    tokens_before: 900,
                    tokens_after: 300,
                },
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("semantic request"),
        CompressionResult::Suppressed
    );
    assert_eq!(
        orch.compression_request_state(PROJECT, TASK)
            .expect("state"),
        0
    );
}

#[test]
fn drifted_compression_signal_schema_fails_the_handover_continuation_without_a_provider_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-handover-schema.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(CITATION_TURN.to_vec())]);
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    rusqlite::Connection::open(&db_path)
        .expect("open sqlite")
        .execute_batch("ALTER TABLE context_compression_signals ADD COLUMN extra TEXT")
        .expect("drift signal schema");
    let reads = Arc::new(AtomicU32::new(0));

    let outcome = run_next_task(
        &mut orch,
        &req,
        counting_job(&root, Arc::clone(&reads)),
        clock.clone(),
        &redactor,
    )
    .expect("fails closed, no runner error");

    assert_eq!(outcome.outcome, "failed");
    assert_eq!(
        outcome.reason.as_deref(),
        Some("context_compression_signal_schema")
    );
    assert_eq!(outcome.provider_turns, 0);
    assert!(!outcome.tool_dispatched);
    assert_eq!(server_b.request_count(), 0);
    assert!(
        orch.list_step_outcomes(PROJECT, TASK)
            .expect("step outcomes")
            .is_empty()
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.attempt, 2);
}

#[test]
fn resumed_handover_continuation_records_compression_once_and_never_loops() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-handover-resume.sqlite");
    let root = project_root(dir.path());
    let (fixed, clock) = fixed_clock();
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_queued_handover_attempt(&mut orch, clock.as_ref(), &redactor);
    let server_b = FixtureServer::start(
        (0..5)
            .map(|_| quota_error_response())
            .collect::<Vec<FixtureResponse>>(),
    );
    let broker = broker_fixture(dir.path(), &fixed);
    broker
        .store_grant(grant("grant-b", CREDENTIAL_B, server_b.port()))
        .expect("store grant B");
    let registry = registry_fixture(dir.path(), &fixed);
    let base_url_b = server_b.base_url();
    let candidates = [candidate(ACCOUNT_B, MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_url_b)];
    let policy = BackoffPolicy::default();
    let failover = failover_config(&candidates, &requirements, &routes, &policy);
    let req = request(
        &root,
        "http://127.0.0.1:9/unused",
        broker_auth(&broker, dyn_gate(&registry)),
        Some(failover),
    );
    let expected = seeded_handover_context(&orch);
    let reads = Arc::new(AtomicU32::new(0));

    // One handover attempt waits and is resumed four times. Without the
    // per-handover idempotency the fourth record would block the task with
    // `loop_detected` and inflate `UsageReport.compressions`.
    for run in 1..=5usize {
        let outcome = run_next_task(
            &mut orch,
            &req,
            counting_job(&root, Arc::clone(&reads)),
            clock.clone(),
            &redactor,
        )
        .expect("handover continuation");
        assert_eq!(outcome.outcome, "waiting", "run {run}");
        assert_eq!(outcome.status.as_deref(), Some("waiting"), "run {run}");
        assert_eq!(
            outcome.reason.as_deref(),
            Some("quota_wait_exhausted"),
            "run {run}"
        );
        assert_eq!(outcome.wait_reason.as_deref(), Some("quota"), "run {run}");
        assert_eq!(server_b.request_count(), run);
        let task = orch.database().get_task(PROJECT, TASK).expect("task");
        assert_eq!(task.status, TaskStatus::Waiting, "run {run}");
        assert_eq!(task.wait_reason.as_deref(), Some("quota"), "run {run}");
        assert_eq!(task.resume_policy, ResumePolicy::Manual, "run {run}");
        assert_eq!(task.attempt, 2, "run {run}");
        let outcomes = orch.list_step_outcomes(PROJECT, TASK).expect("outcomes");
        assert_eq!(outcomes.len(), 1, "run {run}");
        assert_eq!(outcomes[0].kind, StepKind::Compression);
        assert_eq!(outcomes[0].fingerprint, "handover_context:1");
        assert_eq!(outcomes[0].attempt, 2);
        assert_eq!(outcomes[0].step, 2);
        assert!(
            orch.list_loop_stops(PROJECT, TASK)
                .expect("loop stops")
                .is_empty(),
            "run {run}"
        );
        if run < 5 {
            orch.database_mut()
                .resume_task(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
                .expect("operator resume");
        }
    }

    assert_eq!(server_b.request_count(), 5);
    for exchange in server_b.requests() {
        let body = exchange.body_json().expect("body");
        let messages = body["messages"].as_array().expect("messages");
        assert!(messages.iter().any(|message| {
            message["content"].as_str().is_some_and(|content| {
                content.starts_with("Retained context from the handover snapshot:\n")
                    && content.contains(&expected)
                    && content.contains(&format!("objective: {GOAL}"))
            })
        }));
    }
    let report = orch.task_usage_report(PROJECT, TASK).expect("report");
    assert_eq!(report.compressions.value, Some(1));
    assert_eq!(report.compression_signals.value, Some(0));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_ne!(task.wait_reason.as_deref(), Some("loop_detected"));
}
