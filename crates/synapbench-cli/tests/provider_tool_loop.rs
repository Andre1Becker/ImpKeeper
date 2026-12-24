//! Real-process tool-loop tests against a loopback TLS provider that enforces
//! the documented chat-completion rules of the two MVP providers. The binary
//! runs `synapbench run --provider-route` through the vault, broker, consent
//! and HTTPS path. Every secret is synthetic; this is fixture evidence only,
//! never live provider evidence.
//!
//! Enforced rules (sources recorded in ADR 0143):
//! - an assistant `tool_calls` message is followed at once by one `tool`
//!   message per call with the matching `tool_call_id`, and no other `tool`
//!   message exists;
//! - unknown request and message fields are refused;
//! - JSON output mode needs the word "json" in a system or user message;
//! - DeepSeek: thinking is on unless `thinking.type` is `disabled`; a request
//!   that carries `tools` must replay `reasoning_content` on every assistant
//!   message while thinking is on;
//! - Mistral: tool-call ids are exactly nine ASCII alphanumerics, the last
//!   message is `user` or `tool`, and `thinking`/`reasoning_content` are
//!   unknown fields.
//!
//! The modelled assistant only knows what the request tells it: it fills the
//! `project` argument from the instructions or the tool definition, and it
//! returns a bare citation object only when the request asks for those keys
//! in JSON output mode. It also streams one fragment per character.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use synapbench_core::clock::{Clock, FixedClock};
use synapbench_core::ids::DeterministicRandom;
use synapbench_providers::capability::{
    CapabilityRegistry, ConsentDecision, ModelCapabilities, ModelDescriptor,
};
use synapbench_providers::contract::{Modality, ProviderKind};
use synapbench_security::broker::{Grant, GrantStore, TargetRule};
use synapbench_security::vault::{KdfParams, UnlockMode, Vault};

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
/// The goal of the owner's first live run; it names no argument and no format.
const GOAL: &str =
    "Read the saved test report and state which test failed and at which file and line.";
const ANSWER: &str = "`rejects_empty_name` failed at `src/validation.rs:27`.";
const PASSPHRASE: &str = "fixture-tool-loop-passphrase";
const PREAMBLE: &str = "I will read the saved test report before answering.";
const DEEPSEEK_CALL_ID: &str = "call_00_kw66qNnNto11bSfJVIdlV5Oo";
const MISTRAL_CALL_ID: &str = "D681PevKs";
const QUOTA_BODY: &str = r#"{"error":{"code":"insufficient_quota","message":"quota exhausted"}}"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    DeepSeek,
    Mistral,
    /// Generic compatible provider that always streams a long reasoning trace.
    Reasoner,
}

impl Profile {
    fn model(self) -> &'static str {
        match self {
            Self::DeepSeek => "deepseek-flash",
            Self::Mistral => "mistral-small-2603",
            Self::Reasoner => "fixture-reasoner",
        }
    }

    fn account(self) -> &'static str {
        match self {
            Self::DeepSeek => "deepseek-api",
            Self::Mistral => "mistral-api",
            Self::Reasoner => "reasoner-api",
        }
    }

    fn credential(self) -> &'static str {
        match self {
            Self::DeepSeek => "deepseek-key",
            Self::Mistral => "mistral-key",
            Self::Reasoner => "reasoner-key",
        }
    }

    fn call_id(self) -> &'static str {
        match self {
            Self::DeepSeek => DEEPSEEK_CALL_ID,
            Self::Mistral => MISTRAL_CALL_ID,
            Self::Reasoner => "call_reasoner_1",
        }
    }
}

fn thinking_enabled(profile: Profile, body: &Value) -> bool {
    profile == Profile::DeepSeek && body["thinking"]["type"] != "disabled"
}

fn only_keys(value: &Value, allowed: &[&str]) -> Result<(), String> {
    let object = value.as_object().ok_or("not an object")?;
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!("unknown field {key}")),
        None => Ok(()),
    }
}

/// The documented request rules. `Err` is the reason of an HTTP refusal.
fn check_rules(profile: Profile, body: &Value) -> Result<(), String> {
    let mut fields = vec![
        "model",
        "stream",
        "stream_options",
        "messages",
        "max_tokens",
        "tools",
        "response_format",
    ];
    if profile == Profile::DeepSeek {
        fields.push("thinking");
    }
    only_keys(body, &fields)?;
    let messages = body["messages"].as_array().ok_or("messages missing")?;
    let mut open_calls: Vec<String> = Vec::new();
    let mut asks_for_json = false;
    for message in messages {
        let role = message["role"].as_str().ok_or("role missing")?;
        let content = message["content"].as_str().ok_or("content missing")?;
        if role != "tool" && !open_calls.is_empty() {
            return Err("tool_calls without a following tool message".into());
        }
        match role {
            "system" | "user" => {
                only_keys(message, &["role", "content"])?;
                asks_for_json |= content.to_ascii_lowercase().contains("json");
            }
            "assistant" => {
                let mut allowed = vec!["role", "content", "tool_calls"];
                if profile != Profile::Mistral {
                    allowed.push("reasoning_content");
                }
                only_keys(message, &allowed)?;
                if thinking_enabled(profile, body)
                    && body.get("tools").is_some()
                    && !message["reasoning_content"].is_string()
                {
                    return Err("reasoning_content must be passed back".into());
                }
                for call in message["tool_calls"].as_array().into_iter().flatten() {
                    only_keys(call, &["id", "type", "function"])?;
                    let id = call["id"].as_str().ok_or("tool call id missing")?;
                    if call["type"] != "function" || call["function"]["name"].as_str().is_none() {
                        return Err("malformed tool call".into());
                    }
                    let arguments = call["function"]["arguments"]
                        .as_str()
                        .ok_or("arguments must be a JSON string")?;
                    serde_json::from_str::<Value>(arguments)
                        .map_err(|_| "arguments are not JSON")?;
                    if profile == Profile::Mistral
                        && !(id.len() == 9 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
                    {
                        return Err(format!("invalid tool call id {id}"));
                    }
                    open_calls.push(id.to_string());
                }
            }
            "tool" => {
                only_keys(message, &["role", "content", "tool_call_id"])?;
                let id = message["tool_call_id"]
                    .as_str()
                    .ok_or("tool_call_id missing")?;
                let position = open_calls
                    .iter()
                    .position(|open| open == id)
                    .ok_or("tool message without a matching tool_calls entry")?;
                open_calls.remove(position);
            }
            other => return Err(format!("unknown role {other}")),
        }
    }
    if !open_calls.is_empty() {
        return Err("tool_calls without a following tool message".into());
    }
    if profile == Profile::Mistral
        && !matches!(
            messages.last().and_then(|m| m["role"].as_str()),
            Some("user" | "tool")
        )
    {
        return Err("last message must be user or tool".into());
    }
    if body["response_format"]["type"] == "json_object" && !asks_for_json {
        return Err("JSON mode requires the word json in the prompt".into());
    }
    Ok(())
}

fn chunk(delta: Value) -> String {
    let payload = json!({
        "id": "071f229d-daa0-4557-a580-106a22e8df73",
        "object": "chat.completion.chunk",
        "created": 1_793_084_907_u64,
        "model": "fixture",
        "system_fingerprint": "e72d3c7f663d3e1383b00b3884cb4501",
        "choices": [{"index": 0, "delta": delta, "logprobs": null, "finish_reason": null}],
        "usage": null,
    });
    format!("data: {payload}\n\n")
}

fn last_chunk(finish_reason: &str) -> String {
    let payload = json!({
        "id": "071f229d-daa0-4557-a580-106a22e8df73",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": ""}, "finish_reason": finish_reason}],
        "usage": {"prompt_tokens": 40, "completion_tokens": 60, "total_tokens": 100},
    });
    format!("data: {payload}\n\ndata: [DONE]\n\n")
}

fn fragments(text: &str) -> impl Iterator<Item = String> + '_ {
    text.chars().map(String::from)
}

/// The modelled assistant: builds the SSE answer to an accepted request.
fn answer(profile: Profile, body: &Value) -> Result<String, String> {
    let messages = body["messages"].as_array().ok_or("messages missing")?;
    let system: String = messages
        .iter()
        .filter(|m| m["role"] == "system")
        .filter_map(|m| m["content"].as_str())
        .collect();
    let mut sse = chunk(json!({"role": "assistant", "content": ""}));
    let reasoning = match profile {
        Profile::DeepSeek if thinking_enabled(profile, body) => 150,
        Profile::Reasoner => 600,
        _ => 0,
    };
    for _ in 0..reasoning {
        sse.push_str(&chunk(json!({"reasoning_content": "hm "})));
    }
    let last = messages.last().ok_or("messages empty")?;
    if last["role"] == "tool" {
        let content = last["content"].as_str().ok_or("tool content")?;
        let report: Value = serde_json::from_str(content).map_err(|_| "tool content")?;
        let asked = ["\"test\"", "\"file\"", "\"line\""]
            .iter()
            .all(|key| system.contains(key));
        let text = if !asked {
            format!(
                "The test {} failed in {} at line {}.",
                report["test"], report["file"], report["line"]
            )
        } else if body["response_format"]["type"] == "json_object" {
            report.to_string()
        } else {
            format!("```json\n{report}\n```")
        };
        for part in fragments(&text) {
            sse.push_str(&chunk(json!({"content": part})));
        }
        sse.push_str(&last_chunk("stop"));
        return Ok(sse);
    }
    let tool = &body["tools"][0]["function"];
    if tool["name"] != "read_test_report" {
        return Err("fixture needs the report tool".into());
    }
    let told = format!("{system}{tool}");
    let arguments = if told.contains(PROJECT) {
        json!({"project": PROJECT}).to_string()
    } else {
        "{}".into()
    };
    for part in fragments(PREAMBLE) {
        sse.push_str(&chunk(json!({"content": part})));
    }
    sse.push_str(&chunk(json!({"tool_calls": [{
        "index": 0, "id": profile.call_id(), "type": "function",
        "function": {"name": "read_test_report", "arguments": ""},
    }]})));
    for part in fragments(&arguments) {
        sse.push_str(&chunk(json!({"tool_calls": [{
            "index": 0, "function": {"arguments": part},
        }]})));
    }
    sse.push_str(&last_chunk("tool_calls"));
    Ok(sse)
}

#[derive(Clone)]
struct Exchange {
    body: Value,
    refusal: Option<String>,
}

struct Provider {
    port: u16,
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<Exchange>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Provider {
    fn finish(mut self) -> Vec<Exchange> {
        self.stop.store(true, Ordering::SeqCst);
        self.handle
            .take()
            .expect("handle")
            .join()
            .expect("server thread");
        self.seen.lock().expect("seen").clone()
    }
}

struct Tls {
    cert_pem: String,
    config: Arc<rustls::ServerConfig>,
}

fn tls() -> Tls {
    let issued =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("TLS certificate");
    let cert_pem = issued.cert.pem();
    let cert_der: CertificateDer<'static> = issued.cert.der().clone();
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
    Tls { cert_pem, config }
}

fn read_body(stream: &mut impl BufRead) -> Option<Value> {
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if matches!(stream.read_line(&mut line), Ok(0) | Err(_)) {
            return None;
        }
        if let Some(size) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = size.trim().parse().ok()?;
        }
        if line == "\r\n" {
            break;
        }
    }
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// `quota_after_tool` answers the continuation with `429 insufficient_quota`.
fn start(tls: &Tls, profile: Profile, quota_after_tool: bool) -> Provider {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind fixture");
    let port = listener.local_addr().expect("fixture addr").port();
    listener.set_nonblocking(true).expect("nonblocking");
    let config = Arc::clone(&tls.config);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_thread = Arc::clone(&seen);
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !stop_thread.load(Ordering::SeqCst) && Instant::now() < deadline {
            let socket = match listener.accept() {
                Ok((socket, _)) => socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::park_timeout(Duration::from_millis(5));
                    continue;
                }
                Err(_) => break,
            };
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
            let Some(body) = read_body(&mut stream) else {
                continue;
            };
            let continuation = body["messages"]
                .as_array()
                .is_some_and(|m| m.iter().any(|m| m["role"] == "tool"));
            let reply = check_rules(profile, &body).and_then(|()| answer(profile, &body));
            let (status, content_type, payload, refusal) = match reply {
                Ok(_) if quota_after_tool && continuation => (
                    "429 Too Many Requests",
                    "application/json",
                    QUOTA_BODY.to_string(),
                    None,
                ),
                Ok(sse) => ("200 OK", "text/event-stream", sse, None),
                Err(reason) => (
                    "400 Bad Request",
                    "application/json",
                    json!({"error": {"code": "invalid_request_error", "message": reason}})
                        .to_string(),
                    Some(reason),
                ),
            };
            seen_thread
                .lock()
                .expect("seen")
                .push(Exchange { body, refusal });
            let tls = stream.get_mut();
            let _ = write!(
                tls,
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = tls.write_all(payload.as_bytes());
            let _ = tls.flush();
        }
    });
    Provider {
        port,
        stop,
        seen,
        handle: Some(handle),
    }
}

fn clock() -> Arc<dyn Clock> {
    Arc::new(FixedClock::new(1_000))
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

/// Vault, consent registry, broker grants and route file over the fixture
/// providers; a second provider becomes the billed failover route.
fn route_file(dir: &Path, tls: &Tls, routes: &[(Profile, u16)]) -> PathBuf {
    let vault_file = dir.join("provider.vault");
    let passphrase_file = dir.join("provider.passphrase");
    fs::write(&passphrase_file, format!("{PASSPHRASE}\n")).expect("passphrase file");
    let mut random = DeterministicRandom::new(11);
    let kdf = KdfParams::fixture(&mut random).expect("kdf fixture");
    let mut vault = Vault::create(
        &vault_file,
        PASSPHRASE.as_bytes(),
        &mut random,
        clock(),
        kdf,
        UnlockMode::Manual,
    )
    .expect("vault create");
    let capability_db = dir.join("capability.sqlite");
    let registry = CapabilityRegistry::open(&capability_db, clock()).expect("registry");
    let grant_store_file = dir.join("grants.sqlite");
    let grants = GrantStore::open(&grant_store_file).expect("grant store");
    for (profile, port) in routes {
        vault
            .put_secret(
                PROJECT,
                profile.credential(),
                "api_key",
                "tool loop credential",
                format!("synthetic-{}-secret-4b7e", profile.account()).as_bytes(),
            )
            .expect("put secret");
        registry
            .apply_refresh(
                ProviderKind::OpenAiCompatible,
                profile.account(),
                "fixture-catalog",
                Ok(vec![ModelDescriptor {
                    provider: ProviderKind::OpenAiCompatible,
                    account_id: profile.account().into(),
                    model_id: profile.model().into(),
                    model_version: "1".into(),
                    capabilities: ModelCapabilities {
                        streaming: true,
                        tools: true,
                        modalities: vec![Modality::Text],
                        ..ModelCapabilities::default()
                    },
                }]),
            )
            .expect("apply refresh");
        registry
            .decide_consent(
                ProviderKind::OpenAiCompatible,
                profile.account(),
                profile.model(),
                "1",
                ConsentDecision::Enabled,
            )
            .expect("consent");
        grants
            .insert(&Grant {
                id: format!("grant-{}", profile.account()),
                credential_ref: profile.credential().into(),
                project_id: PROJECT.into(),
                agent: "synapbench-runner".into(),
                tool: "provider".into(),
                operation: "generate".into(),
                target: TargetRule {
                    allowed_hosts: vec!["localhost".into()],
                    allowed_ports: vec![*port],
                    allowed_path_prefix: Some("/".into()),
                    allowed_resolved_ips: vec!["localhost".into()],
                },
                task_id: None,
                workflow: None,
                expires_at: None,
                one_time: false,
                approval_id: None,
                created_at: 1_000,
                revoked: false,
                consumed: false,
            })
            .expect("grant");
    }
    let ca_file = dir.join("provider-ca.pem");
    fs::write(&ca_file, &tls.cert_pem).expect("ca file");
    let (primary, port) = routes[0];
    let mut route = json!({
        "version": 1,
        "provider": "openai_compatible",
        "base_url": format!("https://localhost:{port}"),
        "model": primary.model(),
        "model_version": "1",
        "account_id": primary.account(),
        "credential_ref": primary.credential(),
        "vault_file": vault_file,
        "vault_passphrase_file": passphrase_file,
        "grant_store_file": grant_store_file,
        "broker_audit_db": dir.join("broker-audit.sqlite"),
        "capability_db": capability_db,
        "ca_certificate_file": ca_file,
    });
    if let Some((fallback, port)) = routes.get(1) {
        route["version"] = json!(2);
        route["failover"] = json!({
            "paid_fallback_authorized": true,
            "routes": [{
                "base_url": format!("https://localhost:{port}"),
                "model": fallback.model(),
                "model_version": "1",
                "account_id": fallback.account(),
                "credential_ref": fallback.credential(),
                "fallback_billed": true,
            }],
        });
    }
    let path = dir.join("route.json");
    fs::write(&path, serde_json::to_vec(&route).expect("route json")).expect("route file");
    path
}

fn run(dir: &Path, route: &Path) -> Value {
    let root = dir.join(PROJECT);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mvp/project-a"),
        &root,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_synapbench"))
        .args(["run", "--project", PROJECT, "--task", TASK, "--goal", GOAL])
        .args(["--report", "reports/test-report.json", "--approve-read"])
        .args(["--max-output-tokens", "1024"])
        .arg("--db")
        .arg(dir.join("orchestrator.sqlite"))
        .arg("--project-root")
        .arg(&root)
        .arg("--provider-route")
        .arg(route)
        .output()
        .expect("launch synapbench");
    assert!(
        output.status.success(),
        "run failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("outcome JSON")
}

fn refusals(seen: &[Exchange]) -> Vec<&str> {
    seen.iter().filter_map(|e| e.refusal.as_deref()).collect()
}

/// One complete tool loop against one provider profile.
fn complete_loop(profile: Profile) -> Vec<Exchange> {
    let dir = tempfile::tempdir().expect("tempdir");
    let tls = tls();
    let provider = start(&tls, profile, false);
    let route = route_file(dir.path(), &tls, &[(profile, provider.port)]);
    let outcome = run(dir.path(), &route);
    let seen = provider.finish();
    assert_eq!(refusals(&seen), Vec::<&str>::new(), "outcome {outcome}");
    assert_eq!(outcome["outcome"], "completed", "outcome {outcome}");
    assert_eq!(outcome["answer"], ANSWER);
    assert_eq!(outcome["provider_turns"], 2);
    assert_eq!(outcome["tool_dispatched"], true);
    assert_eq!(seen.len(), 2);
    seen
}

fn messages(exchange: &Exchange) -> &[Value] {
    exchange.body["messages"].as_array().expect("messages")
}

fn roles(exchange: &Exchange) -> Vec<&str> {
    messages(exchange)
        .iter()
        .filter_map(|m| m["role"].as_str())
        .collect()
}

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
/// `SYNAPBENCH_LIVE_RESTART_SCRIPT` or place it in the default owner path.
#[test]
fn live_restart_script_runs_unchanged_against_the_loopback_fixture() {
    let script = std::env::var_os("SYNAPBENCH_LIVE_RESTART_SCRIPT")
        .map(PathBuf::from)
        .or_else(|| {
            let home = std::env::var_os("HOME")?;
            let candidate = PathBuf::from(home).join(".local/share/synapbench/live-restart-run.sh");
            candidate.is_file().then_some(candidate)
        });
    let Some(script) = script else {
        eprintln!(
            "skipped: live-restart-run.sh not found (set SYNAPBENCH_LIVE_RESTART_SCRIPT \
             or place it under ~/.local/share/synapbench/)"
        );
        return;
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root");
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
        .env("BIN", env!("CARGO_BIN_EXE_synapbench"))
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
