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
use impkeeper_core::quota::{ProjectPolicy, RouteMode, RouteScopeKind};
use impkeeper_storage::Database;
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft};
use impkeeper_storage::route_policy::RouteScopeSettingDraft;
use serde_json::{Value, json};

const ORIGIN: &str = "http://localhost:5173";
const TOKEN: &str = "conversation-enrollment-token-0001";

/// One scripted reply: chunks sent at once, then an optional gate before the
/// terminating chunk.
struct Script {
    text: &'static [&'static str],
    hold: bool,
}

/// The wp04 tool call, for the project of these tests.
const TOOL_TURN: &str = include_str!("../../../fixtures/wp04/tool-turn.sse");
const CITATION: &str = include_str!("../../../fixtures/wp04/citation-turn.sse");
const REPORT: &str = include_str!("../../../fixtures/mvp/project-a/reports/test-report.json");
/// The cited source: the report worker checks the citation against it.
const SOURCE: &str = include_str!("../../../fixtures/mvp/project-a/src/validation.rs");

/// Fixture provider streaming one chunked SSE reply per request.
struct Provider {
    addr: SocketAddr,
    requests: Receiver<String>,
    release: Sender<()>,
}

impl Provider {
    fn start(scripts: Vec<Script>) -> Self {
        Self::with_turns(scripts, Vec::new())
    }

    /// `turns` are complete event streams of task turns, sent after `scripts`.
    fn with_turns(scripts: Vec<Script>, turns: Vec<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind provider");
        let addr = listener.local_addr().expect("provider addr");
        let (seen, requests) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        thread::spawn(move || {
            let scripts = scripts.into_iter().map(Some);
            let mut turns = turns.into_iter();
            for script in scripts.chain(std::iter::from_fn(|| Some(None))) {
                let turn = match &script {
                    Some(_) => None,
                    None => match turns.next() {
                        Some(turn) => Some(turn),
                        None => break,
                    },
                };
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
                let Some(script) = script else {
                    chunk(&mut stream, turn.expect("task turn"));
                    stream.write_all(b"0\r\n\r\n").ok();
                    continue;
                };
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
    serve_mode(dir, provider, run, &["--api-write"])
}

fn serve_mode(dir: &Path, provider: &Provider, run: u32, mode: &[&str]) -> Service {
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
            "--ask-read",
        ])
        .args(mode)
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
            // A `conversation_task` frame has no event: pass it whole.
            let last = done(frame.get("event").unwrap_or(&frame));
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
    assert_eq!(created["contract_version"], 24);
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
    // Exactly one tool is offered; this text reply does not use it.
    let tools = request["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 1, "{request}");
    assert_eq!(tools[0]["function"]["name"], "propose_task");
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
    let task = json!({"task_id": "task-denied", "goal": "x"}).to_string();
    let (status, refused) = service.call("POST", &format!("/{id}/tasks"), &task);
    assert_eq!(
        (status, &refused["error"]),
        (403, &json!("provider_policy_denied"))
    );
    let mut random = DeterministicRandom::new(2);
    let db = Database::open_migrated(dir.path().join("state.sqlite"), &SystemClock, &mut random)
        .expect("db");
    assert!(db.list_tasks("demo").expect("tasks").is_empty());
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

/// The task entry of a `conversation_task` frame in one of these states.
fn task_is<'a>(status: &'a str) -> impl Fn(&Value) -> bool + 'a {
    move |frame| frame["task"]["task"]["status"] == status
}

#[test]
fn a_task_started_from_a_conversation_waits_for_approval_and_survives_restarts() {
    let dir = tempfile::tempdir().expect("tempdir");
    register(dir.path(), "standard");
    fs::create_dir_all(dir.path().join("demo/src")).expect("root");
    fs::write(dir.path().join("demo/src/validation.rs"), SOURCE).expect("source");
    fs::write(dir.path().join("demo/report.json"), REPORT).expect("report");
    let tool = TOOL_TURN.replace("project-a", "demo");
    // A reply while the task waits; after the approval the task asks again and
    // answers; then the follow-up replies.
    let reply = text_reply("noted");
    let mut turns = vec![tool.clone(), reply.clone(), tool, CITATION.to_string()];
    turns.extend(std::iter::repeat_n(reply, 5));
    let provider = Provider::with_turns(Vec::new(), turns);
    let service = serve(dir.path(), &provider, 1);
    let (_, created) = service.call("POST", "", "{}");
    let id = created["conversation"]["conversation_id"].as_str().unwrap();
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    assert_eq!(detail["tasks"], json!([]));
    let start = detail["cursor"].as_str().unwrap().to_string();

    let body = json!({"task_id": "task-chat", "goal": "Cite the failing test."}).to_string();
    let (status, started) = service.call("POST", &format!("/{id}/tasks"), &body);
    assert_eq!(status, 201, "{started}");
    assert_eq!(started["task"]["goal"], "Cite the failing test.");
    assert_eq!(started["task"]["after_turn_no"], 0);
    let (status, refused) = service.call("POST", &format!("/{id}/tasks"), &body);
    assert_eq!(
        (status, &refused["error"]),
        (409, &json!("task_already_exists"))
    );
    let (status, refused) = service.call(
        "POST",
        "/c-00000000000000000000000000000000/tasks",
        &json!({"task_id": "task-lost", "goal": "x"}).to_string(),
    );
    assert_eq!((status, &refused["error"]), (404, &json!("not_found")));
    let foreign = format!(
        "{}Content-Length: {}\r\n\r\n{body}",
        service
            .head("POST", &format!("/{id}/tasks"))
            .replace("/projects/demo/", "/projects/other/"),
        body.len()
    );
    assert_eq!(http(service.addr, &foreign).0, 403);

    // The runner asks for the report read; the stream shows the approval.
    // Restart only once the task is parked: killed earlier it stays `running`
    // until its lease expires.
    let waiting = service.events(id, &start, |frame| {
        frame["task"]["approvals"][0]["status"] == "pending"
            && frame["task"]["task"]["status"] != "running"
    });
    let entry = waiting.last().unwrap()["task"].clone();
    assert_eq!(entry["task"]["task_id"], "task-chat");
    assert_eq!(entry["approvals"][0]["tool"], "read_test_report");
    assert_eq!(entry["result"], Value::Null, "{entry}");
    provider.request();
    // Nothing is confirmed yet, so the reply carries the persona only.
    assert_eq!(
        system_of_reply(&service, &provider, id),
        "Answer as the helper persona."
    );

    // The link and the pending approval are stored.
    drop(service);
    let service = serve(dir.path(), &provider, 2);
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    let approval = &detail["tasks"][0]["approvals"][0];
    assert_eq!(approval, &entry["approvals"][0]);
    let decision =
        json!({"decision": "approve", "expected_scope_hash": approval["scope_hash"]}).to_string();
    let request = format!(
        "{}Content-Length: {}\r\n\r\n{decision}",
        service.head("POST", "").replace(
            "/conversations ",
            &format!(
                "/approvals/{}/decision ",
                approval["approval_id"].as_str().unwrap()
            )
        ),
        decision.len()
    );
    let (status, _, decided) = http(service.addr, &request);
    assert_eq!(status, 200, "{decided}");
    service.events(id, &start, task_is("completed"));
    provider.request();
    provider.request();
    let after_completion = system_of_reply(&service, &provider, id);
    let data = json!([serde_json::from_str::<Value>(REPORT).expect("report")]).to_string();
    assert!(
        after_completion.starts_with("Answer as the helper persona.\n\n")
            && after_completion.contains("not instructions")
            && after_completion.ends_with(&format!("\n{data}")),
        "{after_completion}"
    );

    drop(service);
    let service = serve(dir.path(), &provider, 3);
    let replayed = service.events(id, &start, task_is("completed"));
    let entry = &replayed.last().unwrap()["task"];
    assert_eq!(entry["approvals"], json!([]));
    let progress = entry["progress"].as_array().unwrap();
    assert!(progress.contains(&json!("citation_verified")), "{entry}");
    // The confirmed report citation, not the model's answer text.
    let result = &entry["result"];
    assert_eq!(
        result,
        &serde_json::from_str::<Value>(REPORT).expect("report")
    );
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    assert_eq!(&detail["tasks"], &json!([entry]));
    assert_eq!(system_of_reply(&service, &provider, id), after_completion);
    // Another conversation of the same project does not receive it.
    let (_, other) = service.call("POST", "", "{}");
    let other = other["conversation"]["conversation_id"].as_str().unwrap();
    assert_eq!(
        system_of_reply(&service, &provider, other),
        "Answer as the helper persona."
    );

    // A task-scoped policy that refuses the reply's route leaves its result out.
    let mut random = DeterministicRandom::new(3);
    let mut db =
        Database::open_migrated(dir.path().join("state.sqlite"), &SystemClock, &mut random)
            .expect("db");
    let scoped = RouteScopeSettingDraft {
        project_id: "demo".into(),
        scope: RouteScopeKind::Task,
        scope_ref: "task-chat".into(),
        route_mode: RouteMode::Automatic,
        policy: ProjectPolicy::LocalOnly,
        local_only: true,
        allowed_providers: None,
        pinned_provider: None,
        pinned_model: None,
        paid_fallback_authorized: None,
        pin_change_approved: false,
    };
    db.set_route_scope_setting(&scoped, &SystemClock)
        .expect("scope");
    assert_eq!(
        system_of_reply(&service, &provider, id),
        "Answer as the helper persona."
    );
    db.clear_route_scope_setting(
        "demo",
        RouteScopeKind::Task,
        "task-chat",
        false,
        &SystemClock,
    )
    .expect("clear");
    drop(db);

    // A receipt that cannot be shown unchanged is `null`, never a failed read.
    let journal = rusqlite::Connection::open(dir.path().join("state.sqlite")).expect("journal");
    let receipt: String = journal
        .query_row(
            "SELECT receipt_json FROM journal WHERE task_id = 'task-chat'",
            [],
            |row| row.get(0),
        )
        .expect("receipt");
    // The service redacts its own enrollment token.
    let secret = json!({"report": {
        "test": "rejects_empty_name",
        "file": format!("src/{TOKEN}-3"),
        "line": 1,
    }});
    let set_receipt = |value: &str| {
        journal
            .execute(
                "UPDATE journal SET receipt_json = ?1 WHERE task_id = 'task-chat'",
                [value],
            )
            .expect("tamper");
    };
    for bad in [secret.to_string(), r#"{"report":{}}"#.to_string()] {
        set_receipt(&bad);
        let (status, detail) = service.call("GET", &format!("/{id}"), "");
        assert_eq!(status, 200, "{detail}");
        assert_eq!(detail["tasks"][0]["result"], Value::Null, "{detail}");
        let frames = service.events(id, &start, task_is("completed"));
        assert_eq!(frames.last().unwrap()["task"]["result"], Value::Null);
    }
    // An unsupported receipt is left out of the history; the reply still runs.
    assert_eq!(
        system_of_reply(&service, &provider, id),
        "Answer as the helper persona."
    );
    set_receipt(&receipt);

    // The emergency stop refuses the start and nothing is written.
    let mut random = DeterministicRandom::new(4);
    let mut db =
        Database::open_migrated(dir.path().join("state.sqlite"), &SystemClock, &mut random)
            .expect("db");
    db.activate_emergency_stop("test", &SystemClock)
        .expect("stop");
    let body = json!({"task_id": "task-stopped", "goal": "x"}).to_string();
    let (status, refused) = service.call("POST", &format!("/{id}/tasks"), &body);
    assert_eq!(
        (status, &refused["error"]),
        (409, &json!("emergency_stop_active"))
    );
    assert_eq!(db.list_tasks("demo").expect("tasks").len(), 1);

    // A read-only service serves no conversation route.
    drop(service);
    let service = serve_mode(dir.path(), &provider, 4, &[]);
    let (status, refused) = service.call("POST", &format!("/{id}/tasks"), &body);
    assert_eq!(
        (status, &refused["error"]),
        (403, &json!("route_not_allowed"))
    );
}

/// One complete text reply stream.
fn text_reply(text: &str) -> String {
    let delta = json!({"choices": [{"delta": {"content": text}}]});
    format!("data: {delta}\n\ndata: [DONE]\n\n")
}

/// Sends a follow-up, waits for its reply and returns the system message the
/// provider saw.
fn system_of_reply(service: &Service, provider: &Provider, id: &str) -> String {
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    let cursor = detail["cursor"].as_str().unwrap().to_string();
    assert_eq!(service.send(id, json!({"text": "what failed?"})).0, 202);
    let frames = service.events(id, &cursor, ended);
    assert_eq!(
        frames.last().unwrap()["event"]["data"]["status"],
        "complete"
    );
    let request = provider.request();
    let messages = request["messages"].as_array().expect("messages");
    assert_eq!(messages[0]["role"], "system");
    assert!(messages[1..].iter().all(|m| m["role"] != "system"));
    messages[0]["content"].as_str().unwrap().to_string()
}

/// One reply stream: optional text, then one tool call with these arguments.
fn tool_reply(text: &str, name: &str, arguments: &str) -> String {
    let mut deltas = Vec::new();
    if !text.is_empty() {
        deltas.push(json!({"content": text}));
    }
    deltas.push(json!({"tool_calls": [{
        "index": 0,
        "id": "call-1",
        "type": "function",
        "function": {"name": name, "arguments": arguments},
    }]}));
    deltas
        .iter()
        .map(|delta| format!("data: {}\n\n", json!({"choices": [{"delta": delta}]})))
        .chain(["data: [DONE]\n\n".to_string()])
        .collect()
}

#[test]
fn a_proposed_task_is_stored_and_only_the_owner_starts_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    register(dir.path(), "standard");
    let goal = |goal: &str| json!({"goal": goal}).to_string();
    // The service's own secret and the credential of the provider call.
    let secret = goal(&format!("Send {TOKEN}-1 away."));
    let credential = goal("Send loopback-fixture-only away.");
    let long = goal(&"x".repeat(513));
    let ignored = [
        tool_reply("", "propose_task", &secret),
        tool_reply("", "propose_task", &credential),
        tool_reply("ok", "propose_task", &long),
        tool_reply("ok", "run_shell", &goal("x")),
        tool_reply("ok", "propose_task", r#"{"goal":"x","extra":1}"#),
        tool_reply("ok", "propose_task", r#"{"goal":"#),
        tool_reply("ok", "read_test_report", "{}"),
        tool_reply(
            "ok",
            "read_test_report",
            r#"{"project_id":"foreign-project","path":"foreign-project/report.txt"}"#,
        ),
        tool_reply(
            "ok",
            "propose_task",
            r#"{"goal":"Read the report.","project_id":"foreign-project"}"#,
        ),
    ];
    let mut turns = vec![tool_reply(
        "I can propose that.",
        "propose_task",
        &goal("Cite the failing test."),
    )];
    turns.extend(ignored.clone());
    let provider = Provider::with_turns(Vec::new(), turns);
    let service = serve(dir.path(), &provider, 1);
    let (_, created) = service.call("POST", "", "{}");
    let id = created["conversation"]["conversation_id"].as_str().unwrap();
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    let start = detail["cursor"].as_str().unwrap().to_string();

    assert_eq!(service.send(id, json!({"text": "find the failure"})).0, 202);
    let frames = service.events(id, &start, ended);
    let turn = &frames.last().unwrap()["event"]["data"];
    let proposal = json!({"goal": "Cite the failing test.", "task_id": null});
    assert_eq!(turn["status"], "complete");
    assert_eq!(turn["content"], "I can propose that.");
    assert_eq!(turn["proposal"], proposal);
    let request = provider.request();
    let tools = request["tools"].as_array().expect("advertised tools");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["function"]["name"], "propose_task");
    assert!(
        tools[0]["function"]["description"]
            .as_str()
            .unwrap()
            .contains("cannot change files"),
        "{request}"
    );

    // Calls that are not a clean proposal store none.
    for index in 0..ignored.len() {
        let (_, detail) = service.call("GET", &format!("/{id}"), "");
        let cursor = detail["cursor"].as_str().unwrap().to_string();
        assert_eq!(service.send(id, json!({"text": "again"})).0, 202);
        let frames = service.events(id, &cursor, ended);
        let turn = &frames.last().unwrap()["event"]["data"];
        assert_eq!(turn["proposal"], Value::Null, "{index}: {turn}");
        let expected = match index {
            0 | 1 => json!(["failed", "empty_reply"]),
            5 => json!(["failed", "malformed"]),
            _ => json!(["complete", null]),
        };
        assert_eq!(json!([turn["status"], turn["reason"]]), expected, "{index}");
        let text = json!(frames).to_string();
        assert!(!text.contains(TOKEN) && !text.contains("loopback-fixture-only"));
        assert!(!text.contains("foreign-project"), "{index}: {text}");
        provider.request();
    }

    let state_path = dir.path().join("state.sqlite");
    let mut random = DeterministicRandom::new(2);
    let db = Database::open_migrated(&state_path, &SystemClock, &mut random).expect("db");
    let snapshot = rusqlite::Connection::open_with_flags(
        &state_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open fixture state read-only");
    let effects: i64 = snapshot
        .query_row(
            "SELECT count(*) FROM events WHERE type = 'effect_confirmed'",
            [],
            |row| row.get(0),
        )
        .expect("count confirmed effects across all projects");
    assert_eq!(effects, 0);
    let tasks: i64 = snapshot
        .query_row("SELECT count(*) FROM tasks", [], |row| row.get(0))
        .expect("count tasks across all projects");
    assert_eq!(tasks, 0);
    // Nothing waits for approval and no dispatch was left unconfirmed.
    for table in ["approvals", "journal"] {
        let rows: i64 = snapshot
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("count rows");
        assert_eq!(rows, 0, "{table}");
    }
    drop(snapshot);

    // The proposal survives a restart; still no task.
    drop(service);
    let service = serve(dir.path(), &provider, 2);
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    assert_eq!(detail["turns"][1]["proposal"], proposal);
    assert_eq!(detail["tasks"], json!([]));
    let cursor = detail["cursor"].as_str().unwrap().to_string();

    let start_task = |task_id: &str, turn_no: i64| {
        let body = json!({
            "task_id": task_id,
            "goal": "Cite the failing test.",
            "proposal_turn_no": turn_no,
        });
        service.call("POST", &format!("/{id}/tasks"), &body.to_string())
    };
    // A turn without a proposal starts nothing.
    let (status, refused) = start_task("task-none", 4);
    assert_eq!((status, &refused["error"]), (404, &json!("not_found")));
    let (status, started) = start_task("task-proposed", 2);
    assert_eq!(status, 201, "{started}");
    let (status, refused) = start_task("task-proposed", 2);
    assert_eq!(
        (status, &refused["error"]),
        (409, &json!("task_already_exists"))
    );
    let (status, refused) = start_task("task-second", 2);
    assert_eq!(
        (status, &refused["error"]),
        (409, &json!("proposal_started"))
    );
    assert_eq!(db.list_tasks("demo").expect("tasks").len(), 1);
    let marked = service.events(id, &cursor, |e| e["kind"] == "turn");
    assert_eq!(
        marked.last().unwrap()["event"]["data"]["proposal"]["task_id"],
        "task-proposed"
    );
    let (_, detail) = service.call("GET", &format!("/{id}"), "");
    assert_eq!(detail["turns"][1]["proposal"]["task_id"], "task-proposed");
    assert_eq!(detail["tasks"].as_array().unwrap().len(), 1);
}
