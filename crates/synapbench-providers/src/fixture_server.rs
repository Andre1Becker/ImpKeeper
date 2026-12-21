use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct CapturedRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl CapturedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn body_json(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

#[derive(Debug, Clone)]
pub struct FixtureChunk {
    pub data: Vec<u8>,
    pub delay_ms: u64,
}

#[derive(Debug, Clone)]
pub struct FixtureResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub delay_ms: u64,
    /// When non-empty the server sends a `Transfer-Encoding: chunked` body
    /// with one flushed HTTP chunk per non-empty entry (ignoring `body`);
    /// empty entries are skipped because a zero-length chunk would terminate
    /// the body.
    pub chunks: Vec<FixtureChunk>,
}

impl FixtureResponse {
    pub fn sse(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: body.into(),
            delay_ms: 0,
            chunks: Vec::new(),
        }
    }

    pub fn ndjson(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), "application/x-ndjson".into())],
            body: body.into(),
            delay_ms: 0,
            chunks: Vec::new(),
        }
    }

    pub fn json(status: u16, value: &Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: value.to_string().into_bytes(),
            delay_ms: 0,
            chunks: Vec::new(),
        }
    }

    /// Scripted chunked streaming response: each non-empty entry becomes one
    /// flushed `Transfer-Encoding: chunked` chunk, delayed by its `delay_ms`
    /// first; empty entries are skipped.
    pub fn stream_chunks(chunks: impl IntoIterator<Item = (Vec<u8>, u64)>) -> Self {
        Self {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: Vec::new(),
            delay_ms: 0,
            chunks: chunks
                .into_iter()
                .map(|(data, delay_ms)| FixtureChunk { data, delay_ms })
                .collect(),
        }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn with_delay_ms(mut self, delay_ms: u64) -> Self {
        self.delay_ms = delay_ms;
        self
    }
}

/// Scripted loopback HTTP/1.1 fixture server. Each accepted request consumes
/// the next scripted response; requests are captured for assertions.
pub struct FixtureServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<CapturedRequest>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FixtureServer {
    pub fn start(script: Vec<FixtureResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fixture listener");
        let addr = listener.local_addr().expect("fixture addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let script = Arc::new(Mutex::new(VecDeque::from(script)));
        let captured = Arc::clone(&requests);
        let flag = Arc::clone(&shutdown);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = incoming else {
                    continue;
                };
                handle_connection(stream, &script, &captured);
            }
        });
        Self {
            addr,
            requests,
            shutdown,
            handle: Some(handle),
        }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub fn requests(&self) -> Vec<CapturedRequest> {
        self.requests.lock().expect("requests lock").clone()
    }

    pub fn request_count(&self) -> usize {
        self.requests.lock().expect("requests lock").len()
    }
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(
    stream: TcpStream,
    script: &Arc<Mutex<VecDeque<FixtureResponse>>>,
    captured: &Arc<Mutex<Vec<CapturedRequest>>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(clone);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        let _ = reader.read_exact(&mut body);
    }
    let request = CapturedRequest {
        method,
        path,
        headers,
        body,
    };
    // Capture before responding so assertions observe rejected/aborted calls.
    captured.lock().expect("capture lock").push(request);

    let response = script
        .lock()
        .expect("script lock")
        .pop_front()
        .unwrap_or_else(|| {
            FixtureResponse::json(
                500,
                &json!({"error": {"code": "script_exhausted", "message": "no scripted response"}}),
            )
        });
    if response.delay_ms > 0 {
        thread::sleep(Duration::from_millis(response.delay_ms));
    }
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let mut stream = stream;
    let content_length_line = if response.chunks.is_empty() {
        format!("Content-Length: {}\r\n", response.body.len())
    } else {
        "Transfer-Encoding: chunked\r\n".to_string()
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n{}Connection: close\r\n",
        response.status, reason, content_length_line
    );
    for (name, value) in &response.headers {
        if response.chunks.is_empty() || !name.eq_ignore_ascii_case("content-length") {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    if response.chunks.is_empty() {
        let _ = stream.write_all(&response.body);
        let _ = stream.flush();
        return;
    }
    for chunk in &response.chunks {
        // A zero-length HTTP chunk is the body terminator; empty scripted
        // entries are skipped instead of emitting a premature terminator.
        if chunk.data.is_empty() {
            continue;
        }
        if chunk.delay_ms > 0 {
            thread::sleep(Duration::from_millis(chunk.delay_ms));
        }
        let size_line = format!("{:x}\r\n", chunk.data.len());
        if stream.write_all(size_line.as_bytes()).is_err()
            || stream.write_all(&chunk.data).is_err()
            || stream.write_all(b"\r\n").is_err()
            || stream.flush().is_err()
        {
            // The client aborted mid-stream and closed the connection.
            return;
        }
    }
    let _ = stream.write_all(b"0\r\n\r\n");
    let _ = stream.flush();
}

/// Build an SSE body from `data:` payload strings.
pub fn sse_data_body(payloads: &[&str]) -> Vec<u8> {
    let mut out = String::new();
    for payload in payloads {
        out.push_str("data: ");
        out.push_str(payload);
        out.push_str("\n\n");
    }
    out.into_bytes()
}

/// Build an SSE body from named (`event:`) payload pairs, one `data:` line each.
pub fn sse_named_body(events: &[(&str, &str)]) -> Vec<u8> {
    let mut out = String::new();
    for (event, payload) in events {
        out.push_str("event: ");
        out.push_str(event);
        out.push('\n');
        out.push_str("data: ");
        out.push_str(payload);
        out.push_str("\n\n");
    }
    out.into_bytes()
}

pub fn ndjson_body(lines: &[&str]) -> Vec<u8> {
    let mut out = String::new();
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out.into_bytes()
}
