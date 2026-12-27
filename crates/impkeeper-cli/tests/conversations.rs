//! WP18 slice 2: conversations over the product API of a real `serve` process
//! against a loopback fixture provider.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use impkeeper_core::clock::SystemClock;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_storage::Database;
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft};
use serde_json::{Value, json};

const ORIGIN: &str = "http://localhost:5173";
const TOKEN: &str = "conversation-enrollment-token-0001";

/// One scripted reply: chunks sent at once, then an optional gate before the
/// terminating chunk.
struct Script {
    text: &'static [&'static str],
    hold: bool,
}

/// Fixture provider streaming one chunked SSE reply per request.
struct Provider {
    addr: SocketAddr,
    requests: Receiver<String>,
    release: Sender<()>,
}

impl Provider {
    fn start(scripts: Vec<Script>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind provider");
        let addr = listener.local_addr().expect("provider addr");
        let (seen, requests) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        thread::spawn(move || {
            for script in scripts {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).expect("head");
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().expect("length");
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).expect("body");
                seen.send(String::from_utf8(body).expect("utf8")).ok();
                let chunk = |stream: &mut TcpStream, data: String| {
                    write!(stream, "{:x}\r\n{data}\r\n", data.len()).ok();
                };
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n")
                    .ok();
                for text in script.text {
                    let delta = json!({"choices": [{"delta": {"content": text}}]});
                    chunk(&mut stream, format!("data: {delta}\n\n"));
                }
                if script.hold {
                    gate.recv_timeout(Duration::from_secs(30)).ok();
                }
                chunk(&mut stream, "data: [DONE]\n\n".into());
                stream.write_all(b"0\r\n\r\n").ok();
            }
        });
        Self {
            addr,
            requests,
            release,
        }
    }

    fn request(&self) -> Value {
        let body = self
            .requests
            .recv_timeout(Duration::from_secs(20))
            .expect("provider request");
        serde_json::from_str(&body).expect("request json")
    }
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

/// Starts `serve` with the write API and pairs a fresh browser.
fn serve(dir: &Path, provider: &Provider, run: u32) -> Service {
    let token_file = dir.join(format!("token-{run}"));
    let token = format!("{TOKEN}-{run}");
    fs::write(&token_file, &token).expect("token");
    let mut child = Command::new(env!("CARGO_BIN_EXE_impkeeper"))
        .args([
            "serve",
            "--project",
            "demo",
            "--report",
            "report.json",
            "--model",
            "fixture-model",
            "--model-version",
            "1",
            "--chat-model",
            "fixture-large@2",
            "--poll-millis",
            "50",
            "--api-addr",
            "127.0.0.1:0",
            "--api-allowed-origin",
            ORIGIN,
            "--api-write",
        ])
        .arg("--db")
        .arg(dir.join("state.sqlite"))
        .arg("--project-root")
        .arg(dir.join("demo"))
        .arg("--base-url")
        .arg(format!("http://{}", provider.addr))
        .arg("--api-audit-db")
        .arg(dir.join("audit.sqlite"))
        .arg("--api-enrollment-token-file")
        .arg(&token_file)
        .stdout(Stdio::piped())
        .spawn()
        .expect("serve");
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
        .recv_timeout(Duration::from_secs(20))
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

fn http(addr: SocketAddr, request: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream.write_all(request.as_bytes()).expect("write");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read");
    let (head, body) = raw.split_once("\r\n\r\n").expect("response");
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, head.to_string(), body.to_string())
}

impl Service {
    fn head(&self, method: &str, path: &str) -> String {
        format!(
            "{method} /api/v1/projects/demo/conversations{path} HTTP/1.1\r\nHost: localhost\r\nOrigin: {ORIGIN}\r\nCookie: impkeeper_session={}\r\nX-CSRF-Token: {}\r\nConnection: close\r\n",
            self.cookie, self.csrf
        )
    }

    fn call(&self, method: &str, path: &str, body: &str) -> (u16, Value) {
        let request = format!(
            "{}Content-Length: {}\r\n\r\n{body}",
            self.head(method, path),
            body.len()
        );
        let (status, _, body) = http(self.addr, &request);
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    fn send(&self, id: &str, body: Value) -> (u16, Value) {
        self.call("POST", &format!("/{id}/messages"), &body.to_string())
    }

    /// Stream frames from `cursor` on until `done`.
    fn events(&self, id: &str, cursor: &str, done: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut stream = TcpStream::connect(self.addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let head = self.head("GET", &format!("/{id}/events?cursor={cursor}"));
        write!(stream, "{head}\r\n").expect("write");
        let mut lines = BufReader::new(stream).lines();
        let mut frames = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            let line = lines.next().expect("stream open").expect("line");
            if line.starts_with("HTTP/") {
                assert!(line.contains("200"), "{line}");
            }
            let Some(data) = line.strip_prefix("data: ") else {
                continue;
            };
            let frame: Value = serde_json::from_str(data).expect("frame");
            let last = done(&frame["event"]);
            frames.push(frame);
            if last {
                return frames;
            }
        }
        panic!("stream condition not reached: {frames:?}");
    }
}

fn ended(event: &Value) -> bool {
    event["kind"] == "turn"
        && event["data"]["role"] == "assistant"
        && event["data"]["status"] != "streaming"
}

fn register(dir: &Path, preset: &str) {
    let db_path = dir.join("state.sqlite");
    let mut random = DeterministicRandom::new(1);
    let mut db = Database::open_migrated(&db_path, &SystemClock, &mut random).expect("db");
    db.create_agent_profile(
        &AgentProfileDraft {
            name: "Helper".into(),
            instructions: Some("Answer as the helper persona.".into()),
            ..AgentProfileDraft::default()
        },
        1,
    )
    .expect("profile");
    db.create_project(
        &ProjectDraft {
            name: "Demo".into(),
            slug: Some("demo".into()),
            root: dir.join("demo").display().to_string(),
            policy_preset: preset.into(),
            agent_profile: "helper".into(),
            adopt: false,
        },
        1,
        &[],
    )
    .expect("project");
}

#[test]
fn replies_stream_survive_a_restart_and_cancel_keeps_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    register(dir.path(), "standard");
    let provider = Provider::start(vec![
        Script {
            text: &["first ", "answer"],
            hold: true,
        },
        Script {
            text: &["second answer"],
            hold: false,
        },
        Script {
            text: &["partial reply "],
            hold: true,
        },
    ]);
    let service = serve(dir.path(), &provider, 1);

    let (status, created) = service.call("POST", "", r#"{"title":"Plan"}"#);
    assert_eq!(status, 201, "{created}");
    assert_eq!(created["contract_version"], 20);
    let id = created["conversation"]["conversation_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    let start = detail["cursor"].as_str().unwrap().to_string();

    let (status, refused) = service.send(&id, json!({"text": "hi", "model": "unknown-model"}));
    assert_eq!(
        (status, &refused["error"]),
        (400, &json!("model_not_available"))
    );

    let (status, sent) = service.send(&id, json!({"text": "first question"}));
    assert_eq!(status, 202, "{sent}");
    let request = provider.request();
    assert_eq!(request["model"], "fixture-model");
    assert!(
        request.get("tools").is_none_or(|t| t == &json!([])),
        "{request}"
    );
    // Text arrives while the provider is still holding the reply open.
    let live = service.events(&id, &start, |e| e["data"]["text"] == "answer");
    assert!(!live.iter().any(|f| ended(&f["event"])));
    let (status, busy) = service.send(&id, json!({"text": "too soon"}));
    assert_eq!((status, &busy["error"]), (409, &json!("reply_in_progress")));
    provider.release.send(()).expect("release");
    // Resume from the last seen cursor, as a reloading browser does.
    let seen = live.last().unwrap()["cursor"].as_str().unwrap();
    let rest = service.events(&id, seen, ended);
    assert_eq!(
        rest.last().unwrap()["event"]["data"]["content"],
        "first answer"
    );
    assert!(rest[0]["event"]["seq"].as_i64() > live.last().unwrap()["event"]["seq"].as_i64());

    // Restart: history is stored, and the follow-up sends the earlier turns.
    drop(service);
    let service = serve(dir.path(), &provider, 2);
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    assert_eq!(detail["turns"][1]["content"], "first answer");
    let cursor = detail["cursor"].as_str().unwrap().to_string();
    let (status, _) = service.send(&id, json!({"text": "follow up", "model": "fixture-large"}));
    assert_eq!(status, 202);
    let request = provider.request();
    assert_eq!(request["model"], "fixture-large");
    let messages: Vec<(&str, &str)> = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap()))
        .collect();
    assert_eq!(
        messages,
        [
            ("system", "Answer as the helper persona."),
            ("user", "first question"),
            ("assistant", "first answer"),
            ("user", "follow up"),
        ]
    );
    service.events(&id, &cursor, ended);

    // Cancel keeps the partial reply and everything before it.
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    assert_eq!(detail["conversation"]["model"], "fixture-large");
    let cursor = detail["cursor"].as_str().unwrap().to_string();
    assert_eq!(service.send(&id, json!({"text": "long one"})).0, 202);
    service.events(&id, &cursor, |e| e["data"]["text"] == "partial reply ");
    let (status, cancelled) = service.call("POST", &format!("/{id}/cancel"), "{}");
    assert_eq!(status, 200, "{cancelled}");
    assert_eq!(cancelled["turn"]["status"], "cancelled");
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    let turns = detail["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 6);
    assert_eq!(turns[3]["content"], "second answer");
    assert_eq!(turns[5]["content"], "partial reply ");
    assert_eq!(turns[5]["status"], "cancelled");
    let (status, idle) = service.call("POST", &format!("/{id}/cancel"), "{}");
    assert_eq!((status, &idle["error"]), (409, &json!("no_reply_running")));

    // A cursor of another conversation is refused.
    let (_, other) = service.call("POST", "", "{}");
    let other = other["conversation"]["conversation_id"].as_str().unwrap();
    let (status, refused) = service.call("GET", &format!("/{other}/events?cursor={cursor}"), "");
    assert_eq!((status, &refused["error"]), (400, &json!("invalid_cursor")));
}

#[test]
fn project_policy_and_emergency_stop_refuse_before_any_provider_call() {
    let dir = tempfile::tempdir().expect("tempdir");
    register(dir.path(), "local_only");
    let provider = Provider::start(Vec::new());
    let service = serve(dir.path(), &provider, 1);
    let (_, created) = service.call("POST", "", "{}");
    let id = created["conversation"]["conversation_id"].as_str().unwrap();
    // The longest allowed message is read although it exceeds 65,536 bytes.
    let (status, refused) = service.send(id, json!({"text": "\u{20ac}".repeat(32_000)}));
    assert_eq!(
        (status, &refused["error"]),
        (403, &json!("provider_policy_denied"))
    );
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    assert_eq!(detail["turns"], json!([]));
    drop(service);

    let dir = tempfile::tempdir().expect("tempdir");
    register(dir.path(), "standard");
    let mut random = DeterministicRandom::new(2);
    Database::open_migrated(dir.path().join("state.sqlite"), &SystemClock, &mut random)
        .expect("db")
        .activate_emergency_stop("test", &SystemClock)
        .expect("stop");
    let service = serve(dir.path(), &provider, 1);
    let (_, created) = service.call("POST", "", "{}");
    let id = created["conversation"]["conversation_id"].as_str().unwrap();
    let (status, refused) = service.send(id, json!({"text": "hello"}));
    assert_eq!(
        (status, &refused["error"]),
        (409, &json!("emergency_stop_active"))
    );
    assert!(provider.requests.try_recv().is_err());
}

#[test]
fn a_quiet_stream_notices_a_closed_client_and_the_emergency_stop_ends_a_reply() {
    let dir = tempfile::tempdir().expect("tempdir");
    register(dir.path(), "standard");
    let provider = Provider::start(vec![Script {
        text: &["partial "],
        hold: true,
    }]);
    let service = serve(dir.path(), &provider, 1);
    let (_, created) = service.call("POST", "", "{}");
    let id = created["conversation"]["conversation_id"].as_str().unwrap();
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    let start = detail["cursor"].as_str().unwrap().to_string();

    let mut stream = TcpStream::connect(service.addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let head = service.head("GET", &format!("/{id}/events?cursor={start}"));
    write!(stream, "{head}\r\n").expect("write");
    let mut lines = BufReader::new(stream).lines();
    while lines.next().expect("stream open").expect("line") != ": ping" {}
    drop(lines);
    let audit = rusqlite::Connection::open(dir.path().join("audit.sqlite")).expect("audit");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let closed: i64 = audit
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE outcome = 'stream_closed' \
                 AND detail_json LIKE '%write_failed%'",
                [],
                |row| row.get(0),
            )
            .expect("audit rows");
        if closed == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "closed stream not noticed");
        thread::sleep(Duration::from_millis(200));
    }

    assert_eq!(service.send(id, json!({"text": "long one"})).0, 202);
    service.events(id, &start, |e| e["data"]["text"] == "partial ");
    let mut random = DeterministicRandom::new(3);
    Database::open_migrated(dir.path().join("state.sqlite"), &SystemClock, &mut random)
        .expect("db")
        .activate_emergency_stop("test", &SystemClock)
        .expect("stop");
    let frames = service.events(id, &start, ended);
    let data = &frames.last().unwrap()["event"]["data"];
    assert_eq!(data["status"], "cancelled");
    assert!(data.to_string().contains("emergency_stop_active"), "{data}");
}
