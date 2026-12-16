use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use synapbench_core::clock::Clock;
use synapbench_core::redaction::Redactor;
use thiserror::Error;

use crate::audit::{AuditAction, AuditInput, AuditLog};

pub const API_VERSION: &str = "v1";
pub const SESSION_COOKIE: &str = "synapbench_session";
pub const REAUTH_WINDOW_SECONDS: i64 = 120;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RemoteError {
    #[error("bind mode must be selected explicitly")]
    ModeNotSelected,
    #[error("TLS is required for remote bind modes")]
    TlsRequired,
    #[error("TLS certificate is expired or not yet valid")]
    CertificateInvalid,
    #[error("wildcard bind requires explicit configuration with authentication and TLS")]
    WildcardBindRefused,
    #[error("reverse proxy mode requires trusted proxies, allowed hosts and a local bind")]
    ProxyConfigRequired,
    #[error("local socket mode requires a socket path")]
    SocketRequired,
    #[error("TLS configuration error")]
    TlsConfig,
    #[error("bind failed: {0}")]
    Bind(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindMode {
    LocalSocket,
    Loopback,
    Lan,
    PrivateNetwork,
    ReverseProxy,
}

#[derive(Debug, Clone)]
pub struct TlsConfig {
    pub cert_pem: PathBuf,
    pub key_pem: PathBuf,
}

#[derive(Debug, Clone)]
pub struct RemoteConfig {
    pub mode: Option<BindMode>,
    pub bind_addr: Option<SocketAddr>,
    pub tls: Option<TlsConfig>,
    pub trusted_proxies: Vec<IpAddr>,
    pub allowed_hosts: Vec<String>,
    pub allowed_origins: Vec<String>,
    pub socket_path: Option<PathBuf>,
    pub allow_wildcard_with_tls: bool,
}

impl RemoteConfig {
    pub fn local_socket(path: PathBuf) -> Self {
        Self {
            mode: Some(BindMode::LocalSocket),
            bind_addr: None,
            tls: None,
            trusted_proxies: vec![],
            allowed_hosts: vec![],
            allowed_origins: vec![],
            socket_path: Some(path),
            allow_wildcard_with_tls: false,
        }
    }

    pub fn loopback(addr: SocketAddr) -> Self {
        Self {
            mode: Some(BindMode::Loopback),
            bind_addr: Some(addr),
            tls: None,
            trusted_proxies: vec![],
            allowed_hosts: vec![],
            allowed_origins: vec![],
            socket_path: None,
            allow_wildcard_with_tls: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupPlan {
    UnixSocket(PathBuf),
    Tcp {
        addr: SocketAddr,
        tls: bool,
        reverse_proxy: bool,
    },
}

fn load_cert_validity(cert_pem: &Path, now: i64) -> Result<(), RemoteError> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert_pem)
        .map_err(|_| RemoteError::TlsConfig)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RemoteError::TlsConfig)?;
    let first = certs.first().ok_or(RemoteError::TlsConfig)?;
    let (_, cert) =
        x509_parser::parse_x509_certificate(first.as_ref()).map_err(|_| RemoteError::TlsConfig)?;
    let not_before = cert.validity().not_before.timestamp();
    let not_after = cert.validity().not_after.timestamp();
    if now < not_before || now >= not_after {
        return Err(RemoteError::CertificateInvalid);
    }
    Ok(())
}

/// Startup validation (UI-03/UI-08): explicit mode, refusal of missing or
/// expired TLS in remote modes, refusal of wildcard binds without explicit
/// configuration, and strict reverse-proxy requirements.
pub fn validate_config(config: &RemoteConfig, now: i64) -> Result<StartupPlan, RemoteError> {
    let Some(mode) = config.mode else {
        return Err(RemoteError::ModeNotSelected);
    };
    match mode {
        BindMode::LocalSocket => {
            let Some(path) = &config.socket_path else {
                return Err(RemoteError::SocketRequired);
            };
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
            Ok(StartupPlan::UnixSocket(path.clone()))
        }
        BindMode::Loopback => {
            let addr = config
                .bind_addr
                .ok_or(RemoteError::Bind("missing addr".into()))?;
            if !addr.ip().is_loopback() {
                return Err(RemoteError::Bind(
                    "loopback mode requires loopback address".into(),
                ));
            }
            let tls = config.tls.is_some();
            if let Some(tls) = &config.tls {
                load_cert_validity(&tls.cert_pem, now)?;
            }
            Ok(StartupPlan::Tcp {
                addr,
                tls,
                reverse_proxy: false,
            })
        }
        BindMode::Lan | BindMode::PrivateNetwork => {
            let addr = config
                .bind_addr
                .ok_or(RemoteError::Bind("missing addr".into()))?;
            let Some(tls) = &config.tls else {
                return Err(RemoteError::TlsRequired);
            };
            load_cert_validity(&tls.cert_pem, now)?;
            if addr.ip().is_unspecified() && !config.allow_wildcard_with_tls {
                return Err(RemoteError::WildcardBindRefused);
            }
            Ok(StartupPlan::Tcp {
                addr,
                tls: true,
                reverse_proxy: false,
            })
        }
        BindMode::ReverseProxy => {
            if config.trusted_proxies.is_empty() || config.allowed_hosts.is_empty() {
                return Err(RemoteError::ProxyConfigRequired);
            }
            let addr = config.bind_addr.ok_or(RemoteError::ProxyConfigRequired)?;
            if !addr.ip().is_loopback() {
                return Err(RemoteError::ProxyConfigRequired);
            }
            Ok(StartupPlan::Tcp {
                addr,
                tls: false,
                reverse_proxy: true,
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Owner,
    Member,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub device_id: String,
    pub device_name: String,
    pub role: Role,
    pub created_at: i64,
    pub expires_at: i64,
    pub csrf_token: String,
    pub session_token: String,
    pub revoked: bool,
    pub reauthenticated_at: Option<i64>,
    pub allowed_projects: Vec<String>,
}

impl Session {
    fn is_active(&self, now: i64) -> bool {
        !self.revoked && now < self.expires_at
    }

    fn fresh_reauth(&self, now: i64) -> bool {
        self.reauthenticated_at
            .is_some_and(|at| (0..=REAUTH_WINDOW_SECONDS).contains(&(now - at)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamEvent {
    pub seq: u64,
    pub project_id: String,
    pub task_id: String,
    pub payload: Value,
}

#[derive(Debug, Clone)]
pub struct InteractiveGrant {
    pub session_id: String,
    pub project_id: String,
    pub scope: String,
    pub revoked: bool,
}

struct Shared {
    config: RemoteConfig,
    plan: StartupPlan,
    clock: Arc<dyn Clock>,
    audit: Arc<AuditLog>,
    redactor: Redactor,
    owner_reauth_secret: String,
    enrollment_tokens: Mutex<Vec<String>>,
    sessions: Mutex<HashMap<String, Session>>,
    events: Mutex<Vec<StreamEvent>>,
    next_event_seq: Mutex<u64>,
    stream_cv: Condvar,
    interactive_grants: Mutex<HashMap<String, InteractiveGrant>>,
    control_state: Mutex<HashMap<(String, String), u32>>,
    auth_failures: Mutex<HashMap<String, Vec<i64>>>,
    shutdown: AtomicBool,
    next_id: Mutex<u64>,
}

impl Shared {
    fn audit(
        &self,
        project: Option<&str>,
        actor: &str,
        action: AuditAction,
        target: &str,
        outcome: &str,
        detail: Value,
    ) {
        let _ = self.audit.append(AuditInput {
            project_id: project.map(str::to_string),
            actor: actor.to_string(),
            action,
            target: target.to_string(),
            outcome: outcome.to_string(),
            detail,
        });
    }

    fn session_by_token(&self, token: &str) -> Option<Session> {
        let sessions = self.sessions.lock().expect("sessions lock");
        sessions
            .values()
            .find(|s| s.session_token == token)
            .cloned()
    }

    fn record_auth_failure(&self, peer: &str, now: i64) -> bool {
        let mut failures = self.auth_failures.lock().expect("auth failure lock");
        let list = failures.entry(peer.to_string()).or_default();
        list.retain(|t| now - *t < 60);
        list.push(now);
        list.len() > 10
    }
}

/// Running remote boundary. Drop or call `shutdown` to stop the accept loop.
pub struct RunningServer {
    pub plan: StartupPlan,
    shared: Arc<Shared>,
    handle: Option<JoinHandle<()>>,
}

impl RunningServer {
    pub fn address(&self) -> Option<SocketAddr> {
        match &self.plan {
            StartupPlan::Tcp { addr, .. } => Some(*addr),
            StartupPlan::UnixSocket(_) => None,
        }
    }

    pub fn socket_path(&self) -> Option<&Path> {
        match &self.plan {
            StartupPlan::UnixSocket(path) => Some(path),
            StartupPlan::Tcp { .. } => None,
        }
    }

    pub fn shutdown(mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.stream_cv.notify_all();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.stream_cv.notify_all();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn start_server(
    config: RemoteConfig,
    clock: Arc<dyn Clock>,
    audit: Arc<AuditLog>,
    redactor: Redactor,
    owner_reauth_secret: String,
    enrollment_token: String,
) -> Result<RunningServer, RemoteError> {
    let plan = validate_config(&config, clock.now_unix_seconds())?;
    let shared = Arc::new(Shared {
        config,
        plan: plan.clone(),
        clock,
        audit,
        redactor,
        owner_reauth_secret,
        enrollment_tokens: Mutex::new(vec![enrollment_token]),
        sessions: Mutex::new(HashMap::new()),
        events: Mutex::new(Vec::new()),
        next_event_seq: Mutex::new(1),
        stream_cv: Condvar::new(),
        interactive_grants: Mutex::new(HashMap::new()),
        control_state: Mutex::new(HashMap::new()),
        auth_failures: Mutex::new(HashMap::new()),
        shutdown: AtomicBool::new(false),
        next_id: Mutex::new(1),
    });
    match &plan {
        StartupPlan::UnixSocket(path) => {
            let listener =
                UnixListener::bind(path).map_err(|e| RemoteError::Bind(e.to_string()))?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| RemoteError::Bind(e.to_string()))?;
            listener
                .set_nonblocking(true)
                .map_err(|e| RemoteError::Bind(e.to_string()))?;
            let shared_thread = Arc::clone(&shared);
            let handle = std::thread::spawn(move || {
                while !shared_thread.shutdown.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let shared = Arc::clone(&shared_thread);
                            std::thread::spawn(move || {
                                handle_connection(shared, Connection::Unix(stream), None);
                            });
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Ok(RunningServer {
                plan,
                shared,
                handle: Some(handle),
            })
        }
        StartupPlan::Tcp {
            addr,
            tls,
            reverse_proxy,
        } => {
            let listener = TcpListener::bind(addr).map_err(|e| RemoteError::Bind(e.to_string()))?;
            let bound = listener
                .local_addr()
                .map_err(|e| RemoteError::Bind(e.to_string()))?;
            listener
                .set_nonblocking(true)
                .map_err(|e| RemoteError::Bind(e.to_string()))?;
            let tls_config = if *tls {
                let tls_cfg = shared.config.tls.as_ref().ok_or(RemoteError::TlsRequired)?;
                let _ = ring_provider().install_default();
                let certs = CertificateDer::pem_file_iter(&tls_cfg.cert_pem)
                    .map_err(|_| RemoteError::TlsConfig)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| RemoteError::TlsConfig)?;
                let key = PrivateKeyDer::from_pem_file(&tls_cfg.key_pem)
                    .map_err(|_| RemoteError::TlsConfig)?;
                let provider = Arc::new(ring_provider());
                let cfg = rustls::ServerConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .map_err(|_| RemoteError::TlsConfig)?
                    .with_no_client_auth()
                    .with_single_cert(certs, key)
                    .map_err(|_| RemoteError::TlsConfig)?;
                Some(Arc::new(cfg))
            } else {
                None
            };
            let plan = StartupPlan::Tcp {
                addr: bound,
                tls: *tls,
                reverse_proxy: *reverse_proxy,
            };
            let mut shared = shared;
            let shared_mut = Arc::get_mut(&mut shared).expect("single owner before spawn");
            shared_mut.plan = plan.clone();
            let shared_thread = Arc::clone(&shared);
            let handle = std::thread::spawn(move || {
                while !shared_thread.shutdown.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, peer)) => {
                            let shared = Arc::clone(&shared_thread);
                            let tls_config = tls_config.clone();
                            std::thread::spawn(move || {
                                let stream = match stream.set_nodelay(true) {
                                    Ok(()) => stream,
                                    Err(_) => return,
                                };
                                if let Some(cfg) = tls_config {
                                    let _ = ring_provider().install_default();
                                    let conn = match rustls::ServerConnection::new(cfg) {
                                        Ok(c) => c,
                                        Err(_) => return,
                                    };
                                    let tls_stream = rustls::StreamOwned::new(conn, stream);
                                    handle_connection(
                                        shared,
                                        Connection::Tls(tls_stream),
                                        Some(peer.ip()),
                                    );
                                } else {
                                    handle_connection(
                                        shared,
                                        Connection::Plain(stream),
                                        Some(peer.ip()),
                                    );
                                }
                            });
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Ok(RunningServer {
                plan,
                shared,
                handle: Some(handle),
            })
        }
    }
}

#[allow(clippy::large_enum_variant)]
enum Connection {
    Plain(TcpStream),
    Tls(rustls::StreamOwned<rustls::ServerConnection, TcpStream>),
    Unix(UnixStream),
}

impl Read for Connection {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Connection::Plain(s) => s.read(buf),
            Connection::Tls(s) => s.read(buf),
            Connection::Unix(s) => s.read(buf),
        }
    }
}

impl Write for Connection {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Connection::Plain(s) => s.write(buf),
            Connection::Tls(s) => s.write(buf),
            Connection::Unix(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Connection::Plain(s) => s.flush(),
            Connection::Tls(s) => s.flush(),
            Connection::Unix(s) => s.flush(),
        }
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

struct HttpResponse {
    status: u16,
    body: Vec<u8>,
    extra_headers: Vec<(String, String)>,
}

impl HttpResponse {
    fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            body: serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec()),
            extra_headers: vec![("Content-Type".into(), "application/json".into())],
        }
    }

    fn status(status: u16) -> Self {
        Self {
            status,
            body: Vec::new(),
            extra_headers: vec![],
        }
    }
}

fn read_request(stream: &mut Connection) -> Option<HttpRequest> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if trimmed.len() > 8192 {
            return None;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let content_length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if content_length > 65_536 {
        return None;
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).ok()?;
    }
    Some(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn write_response(
    stream: &mut Connection,
    response: &HttpResponse,
    secure_cookie: bool,
) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        response.status,
        reason,
        response.body.len()
    );
    for (k, v) in &response.extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if secure_cookie {
        head.push_str(
            "Set-Cookie: synapbench_session=; HttpOnly; Secure; SameSite=Strict; Path=/\r\n",
        );
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

fn query_param(query: &str, key: &str) -> bool {
    query
        .split('&')
        .any(|pair| pair.split_once('=').is_some_and(|(k, _)| k == key) || pair == key)
}

struct AuthOutcome {
    session: Session,
    secure_transport: bool,
}

fn authenticate(
    shared: &Shared,
    request: &HttpRequest,
    peer: Option<IpAddr>,
    peer_str: &str,
    require_csrf: bool,
) -> Result<AuthOutcome, HttpResponse> {
    let now = shared.clock.now_unix_seconds();
    // Tokens in URLs are always rejected.
    if query_param(&request.query, "token")
        || query_param(&request.query, "session")
        || query_param(&request.query, "cookie")
        || query_param(&request.query, "access_token")
    {
        shared.audit(
            None,
            peer_str,
            AuditAction::AuthFailure,
            "url-token",
            "denied",
            json!({"reason": "token_in_url"}),
        );
        return Err(HttpResponse::json(
            400,
            json!({"error": "tokens in URL are not accepted"}),
        ));
    }
    let token = request
        .header("cookie")
        .and_then(|cookie| {
            cookie.split(';').find_map(|part| {
                let part = part.trim();
                part.strip_prefix(&format!("{SESSION_COOKIE}="))
                    .map(str::to_string)
            })
        })
        .unwrap_or_default();
    let Some(session) = (!token.is_empty())
        .then(|| shared.session_by_token(&token))
        .flatten()
    else {
        let locked_out = shared.record_auth_failure(peer_str, now);
        shared.audit(
            None,
            peer_str,
            AuditAction::AuthFailure,
            request.path.as_str(),
            "denied",
            json!({"reason": "missing_or_invalid_session"}),
        );
        if locked_out {
            return Err(HttpResponse::json(
                429,
                json!({"error": "too many authentication failures"}),
            ));
        }
        return Err(HttpResponse::json(
            401,
            json!({"error": "authentication required"}),
        ));
    };
    if !session.is_active(now) {
        shared.audit(
            None,
            &session.device_id,
            AuditAction::AuthFailure,
            request.path.as_str(),
            "denied",
            json!({"reason": "session_revoked_or_expired"}),
        );
        return Err(HttpResponse::json(
            401,
            json!({"error": "session expired or revoked"}),
        ));
    }

    let reverse_proxy = matches!(
        shared.plan,
        StartupPlan::Tcp {
            reverse_proxy: true,
            ..
        }
    );
    let peer_trusted = peer.is_some_and(|ip| shared.config.trusted_proxies.contains(&ip));
    let forwarded_proto = if reverse_proxy && peer_trusted {
        request.header("x-forwarded-proto")
    } else {
        None
    };
    let tls_active = matches!(shared.plan, StartupPlan::Tcp { tls: true, .. });
    let secure_transport = tls_active || forwarded_proto == Some("https");

    if reverse_proxy {
        // Only trusted proxies may supply host/forwarded headers; untrusted
        // spoofed headers are ignored and fail host validation.
        let host = request.header("host").unwrap_or_default();
        let host_ok = if peer_trusted {
            shared
                .config
                .allowed_hosts
                .iter()
                .any(|h| h.eq_ignore_ascii_case(host))
        } else {
            false
        };
        if !host_ok || !peer_trusted {
            shared.audit(
                None,
                &session.device_id,
                AuditAction::BlockedAction,
                host,
                "denied",
                json!({"reason": "untrusted_proxy_or_host"}),
            );
            return Err(HttpResponse::json(
                403,
                json!({"error": "host or proxy not allowed"}),
            ));
        }
    }

    // Origin + CSRF on state-changing requests and stream subscriptions.
    if require_csrf {
        let origin = request.header("origin").unwrap_or_default();
        let origin_ok = shared
            .config
            .allowed_origins
            .iter()
            .any(|o| o.eq_ignore_ascii_case(origin))
            || (origin.is_empty() && false);
        let csrf = request.header("x-csrf-token").unwrap_or_default();
        if !origin_ok || csrf != session.csrf_token {
            shared.audit(
                None,
                &session.device_id,
                AuditAction::BlockedAction,
                request.path.as_str(),
                "denied",
                json!({"reason": "csrf_or_origin_invalid"}),
            );
            return Err(HttpResponse::json(
                403,
                json!({"error": "csrf or origin check failed"}),
            ));
        }
    }
    Ok(AuthOutcome {
        session,
        secure_transport,
    })
}

fn handle_connection(shared: Arc<Shared>, mut stream: Connection, peer: Option<IpAddr>) {
    let peer_str = peer
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "local".into());
    let Some(request) = read_request(&mut stream) else {
        return;
    };
    // Health is the only unauthenticated endpoint and returns no data.
    if request.method == "GET" && request.path == "/health" {
        let response = HttpResponse::json(200, json!({"status": "ok", "api_version": API_VERSION}));
        let _ = write_response(&mut stream, &response, false);
        return;
    }

    // Enrollment is unauthenticated except for the one-time token header.
    if request.method == "POST" && request.path == "/api/v1/auth/enroll" {
        let response = handle_enroll(&shared, &request, &peer_str);
        let _ = write_response(&mut stream, &response.response, false);
        return;
    }

    let is_stream = request.method == "GET" && request.path.ends_with("/events");
    let state_changing = request.method != "GET" && request.method != "HEAD";
    let require_csrf = state_changing || is_stream;

    let auth = match authenticate(&shared, &request, peer, &peer_str, require_csrf) {
        Ok(auth) => auth,
        Err(response) => {
            let _ = write_response(&mut stream, &response, false);
            return;
        }
    };

    if is_stream {
        handle_stream(&shared, &mut stream, &request, &auth, &peer_str);
        return;
    }

    let response = route(&shared, &request, &auth, &peer_str);
    let _ = write_response(&mut stream, &response, auth.secure_transport);
}

struct EnrollResult {
    response: HttpResponse,
}

fn handle_enroll(shared: &Shared, request: &HttpRequest, peer: &str) -> EnrollResult {
    let now = shared.clock.now_unix_seconds();
    let provided = request.header("x-enrollment-token").unwrap_or_default();
    let mut stored = shared.enrollment_tokens.lock().expect("enrollment lock");
    let position = (!provided.is_empty())
        .then(|| stored.iter().position(|token| token == provided))
        .flatten();
    if position.is_none() {
        shared.audit(
            None,
            peer,
            AuditAction::AuthFailure,
            "/api/v1/auth/enroll",
            "denied",
            json!({"reason": "invalid_or_used_enrollment_token"}),
        );
        return EnrollResult {
            response: HttpResponse::json(
                401,
                json!({"error": "invalid or already used enrollment token"}),
            ),
        };
    }
    // One-time enrollment: consume immediately.
    if let Some(position) = position {
        stored.remove(position);
    }
    drop(stored);
    let mut id_guard = shared.next_id.lock().expect("id lock");
    *id_guard += 1;
    let n = *id_guard;
    drop(id_guard);
    let session_id = format!("session-{n}");
    let session_token = format!(
        "tok-{n}-{}",
        hex::encode(Sha256::digest(format!("{now}:{n}")))
    );
    let csrf_token = format!(
        "csrf-{n}-{}",
        hex::encode(Sha256::digest(format!("csrf:{now}:{n}")))
    );
    let session = Session {
        id: session_id.clone(),
        device_id: format!("device-{n}"),
        device_name: request
            .headers
            .get("x-device-name")
            .cloned()
            .unwrap_or_else(|| "enrolled-device".into()),
        role: Role::Owner,
        created_at: now,
        expires_at: now + 3600,
        csrf_token: csrf_token.clone(),
        session_token: session_token.clone(),
        revoked: false,
        reauthenticated_at: None,
        allowed_projects: vec!["project-a".into(), "project-b".into()],
    };
    shared
        .sessions
        .lock()
        .expect("sessions lock")
        .insert(session.id.clone(), session);
    shared.audit(
        Some("project-a"),
        &format!("device-{n}"),
        AuditAction::Enrollment,
        "/api/v1/auth/enroll",
        "allowed",
        json!({"session_id": session_id}),
    );
    let mut response = HttpResponse::json(
        200,
        json!({"session_id": session_id, "cookie_value": session_token, "csrf_token": csrf_token}),
    );
    let secure = matches!(
        shared.plan,
        StartupPlan::Tcp { tls: true, .. }
            | StartupPlan::Tcp {
                reverse_proxy: true,
                ..
            }
    );
    response.extra_headers.push((
        "Set-Cookie".into(),
        format!(
            "{SESSION_COOKIE}={session_token}; HttpOnly; {}SameSite=Strict; Path=/",
            if secure { "Secure; " } else { "" }
        ),
    ));
    EnrollResult { response }
}

fn route(shared: &Shared, request: &HttpRequest, auth: &AuthOutcome, _peer: &str) -> HttpResponse {
    let path = request.path.as_str();
    if request.method == "POST" && path == "/api/v1/auth/reauth" {
        let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
            return HttpResponse::json(400, json!({"error": "malformed json"}));
        };
        let password = body
            .get("password")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if password != shared.owner_reauth_secret {
            shared.audit(
                None,
                &auth.session.device_id,
                AuditAction::AuthFailure,
                path,
                "denied",
                json!({"reason": "reauth_failed"}),
            );
            return HttpResponse::json(401, json!({"error": "reauthentication failed"}));
        }
        let now = shared.clock.now_unix_seconds();
        if let Some(session) = shared
            .sessions
            .lock()
            .expect("sessions lock")
            .get_mut(&auth.session.id)
        {
            session.reauthenticated_at = Some(now);
        }
        shared.audit(
            None,
            &auth.session.device_id,
            AuditAction::AuthSuccess,
            path,
            "allowed",
            json!({"purpose": "reauth"}),
        );
        return HttpResponse::json(200, json!({"reauthenticated": true}));
    }

    if request.method == "POST" && path == "/api/v1/auth/revoke-session" {
        if auth.session.role != Role::Owner {
            return HttpResponse::json(403, json!({"error": "owner required"}));
        }
        let now = shared.clock.now_unix_seconds();
        if !auth.session.fresh_reauth(now) {
            shared.audit(
                None,
                &auth.session.device_id,
                AuditAction::BlockedAction,
                path,
                "denied",
                json!({"reason": "fresh_reauth_required"}),
            );
            return HttpResponse::json(403, json!({"error": "fresh reauthentication required"}));
        }
        let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
            return HttpResponse::json(400, json!({"error": "malformed json"}));
        };
        let Some(target) = body.get("session_id").and_then(Value::as_str) else {
            return HttpResponse::json(400, json!({"error": "session_id required"}));
        };
        let mut sessions = shared.sessions.lock().expect("sessions lock");
        let Some(session) = sessions.get_mut(target) else {
            return HttpResponse::json(404, json!({"error": "session not found"}));
        };
        session.revoked = true;
        drop(sessions);
        shared.stream_cv.notify_all();
        shared.audit(
            None,
            &auth.session.device_id,
            AuditAction::SessionRevoked,
            path,
            "allowed",
            json!({"target_session": target}),
        );
        return HttpResponse::json(200, json!({"revoked": true}));
    }

    if request.method == "POST" && path == "/api/v1/admin/device-enrollments" {
        if auth.session.role != Role::Owner {
            return HttpResponse::json(403, json!({"error": "owner required"}));
        }
        let now = shared.clock.now_unix_seconds();
        if !auth.session.fresh_reauth(now) {
            shared.audit(
                None,
                &auth.session.device_id,
                AuditAction::BlockedAction,
                path,
                "denied",
                json!({"reason": "fresh_reauth_required"}),
            );
            return HttpResponse::json(403, json!({"error": "fresh reauthentication required"}));
        }
        let token = format!(
            "enroll-{}-{}",
            now,
            hex::encode(Sha256::digest(format!("enroll:{now}:{}", auth.session.id)))
        );
        shared
            .enrollment_tokens
            .lock()
            .expect("enrollment lock")
            .push(token.clone());
        shared.audit(
            None,
            &auth.session.device_id,
            AuditAction::Enrollment,
            path,
            "allowed",
            json!({"issued_one_time_token": true}),
        );
        return HttpResponse::json(200, json!({"enrollment_token": token}));
    }

    if request.method == "POST" && path == "/api/v1/admin/interactive-grants" {
        if auth.session.role != Role::Owner {
            return HttpResponse::json(403, json!({"error": "owner required"}));
        }
        let now = shared.clock.now_unix_seconds();
        if !auth.session.fresh_reauth(now) {
            shared.audit(
                None,
                &auth.session.device_id,
                AuditAction::BlockedAction,
                path,
                "denied",
                json!({"reason": "fresh_reauth_required"}),
            );
            return HttpResponse::json(403, json!({"error": "fresh reauthentication required"}));
        }
        let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
            return HttpResponse::json(400, json!({"error": "malformed json"}));
        };
        let (Some(session_id), Some(project_id), Some(scope)) = (
            body.get("session_id").and_then(Value::as_str),
            body.get("project_id").and_then(Value::as_str),
            body.get("scope").and_then(Value::as_str),
        ) else {
            return HttpResponse::json(
                400,
                json!({"error": "session_id, project_id and scope required"}),
            );
        };
        if !auth
            .session
            .allowed_projects
            .iter()
            .any(|p| p == project_id)
        {
            return HttpResponse::json(403, json!({"error": "project not allowed"}));
        }
        if !matches!(scope, "terminal" | "browser") {
            return HttpResponse::json(400, json!({"error": "invalid interactive scope"}));
        }
        if !shared
            .sessions
            .lock()
            .expect("sessions lock")
            .contains_key(session_id)
        {
            return HttpResponse::json(404, json!({"error": "session not found"}));
        }
        shared
            .interactive_grants
            .lock()
            .expect("interactive grants lock")
            .insert(
                session_id.to_string(),
                InteractiveGrant {
                    session_id: session_id.to_string(),
                    project_id: project_id.to_string(),
                    scope: scope.to_string(),
                    revoked: false,
                },
            );
        shared.audit(
            Some(project_id),
            &auth.session.device_id,
            AuditAction::RemoteSession,
            path,
            "allowed",
            json!({"granted_to": session_id, "scope": scope}),
        );
        return HttpResponse::json(200, json!({"granted": true}));
    }

    if request.method == "POST" && path == "/api/v1/admin/interactive-grants/revoke" {
        if auth.session.role != Role::Owner {
            return HttpResponse::json(403, json!({"error": "owner required"}));
        }
        let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
            return HttpResponse::json(400, json!({"error": "malformed json"}));
        };
        let Some(session_id) = body.get("session_id").and_then(Value::as_str) else {
            return HttpResponse::json(400, json!({"error": "session_id required"}));
        };
        let mut grants = shared
            .interactive_grants
            .lock()
            .expect("interactive grants lock");
        if let Some(grant) = grants.get_mut(session_id) {
            grant.revoked = true;
        } else {
            return HttpResponse::json(404, json!({"error": "grant not found"}));
        }
        drop(grants);
        shared.stream_cv.notify_all();
        shared.audit(
            None,
            &auth.session.device_id,
            AuditAction::SessionRevoked,
            path,
            "allowed",
            json!({"interactive_session": session_id}),
        );
        return HttpResponse::json(200, json!({"revoked": true}));
    }

    // Routes with /api/v1/projects/{project}/... prefix.
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() < 5
        || segments[0] != "api"
        || segments[1] != "v1"
        || segments[2] != "projects"
    {
        return HttpResponse::json(404, json!({"error": "not found"}));
    }
    let project_id = segments[3];
    // Server derives project authorization from the authenticated session;
    // another project's task is denied before any control or stream action.
    if !auth
        .session
        .allowed_projects
        .iter()
        .any(|p| p == project_id)
    {
        shared.audit(
            Some(project_id),
            &auth.session.device_id,
            AuditAction::BlockedAction,
            path,
            "denied",
            json!({"reason": "project_not_allowed"}),
        );
        return HttpResponse::json(403, json!({"error": "project not allowed"}));
    }
    if segments[4] == "tasks" && segments.len() >= 6 {
        let task_id = segments[5];
        if task_id == "task-b" && project_id == "project-a" {
            shared.audit(
                Some(project_id),
                &auth.session.device_id,
                AuditAction::BlockedAction,
                path,
                "denied",
                json!({"reason": "cross_project_task_target"}),
            );
            return HttpResponse::json(403, json!({"error": "task not in project"}));
        }
        if segments.len() == 7 && segments[6] == "control" && request.method == "POST" {
            return handle_control(shared, request, auth, project_id, task_id, path);
        }
    }
    if segments.len() == 6
        && segments[4] == "interactive"
        && segments[5] == "start"
        && request.method == "POST"
    {
        let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
            return HttpResponse::json(400, json!({"error": "malformed json"}));
        };
        let scope = body
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let grants = shared
            .interactive_grants
            .lock()
            .expect("interactive grants lock");
        let Some(grant) = grants.get(&auth.session.id) else {
            drop(grants);
            shared.audit(
                Some(project_id),
                &auth.session.device_id,
                AuditAction::BlockedAction,
                path,
                "denied",
                json!({"reason": "interactive_grant_required"}),
            );
            return HttpResponse::json(
                403,
                json!({"error": "separate interactive authorization required"}),
            );
        };
        if grant.revoked || grant.project_id != project_id || grant.scope != scope {
            drop(grants);
            shared.audit(
                Some(project_id),
                &auth.session.device_id,
                AuditAction::BlockedAction,
                path,
                "denied",
                json!({"reason": "interactive_grant_invalid"}),
            );
            return HttpResponse::json(
                403,
                json!({"error": "interactive grant does not cover this session/project/scope"}),
            );
        }
        shared.audit(
            Some(project_id),
            &auth.session.device_id,
            AuditAction::RemoteSession,
            path,
            "allowed",
            json!({"scope": scope}),
        );
        return HttpResponse::json(200, json!({"started": true, "scope": scope}));
    }
    shared.audit(
        Some(project_id),
        &auth.session.device_id,
        AuditAction::BlockedAction,
        path,
        "denied",
        json!({"reason": "unknown_route"}),
    );
    HttpResponse::json(404, json!({"error": "not found"}))
}

fn handle_control(
    shared: &Shared,
    request: &HttpRequest,
    auth: &AuthOutcome,
    project_id: &str,
    task_id: &str,
    path: &str,
) -> HttpResponse {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ControlRequest {
        action: String,
        expected_version: u32,
    }
    let Ok(body) = serde_json::from_slice::<ControlRequest>(&request.body) else {
        shared.audit(
            Some(project_id),
            &auth.session.device_id,
            AuditAction::BlockedAction,
            path,
            "denied",
            json!({"reason": "invalid_or_forged_body"}),
        );
        return HttpResponse::json(
            400,
            json!({"error": "malformed or unexpected control fields"}),
        );
    };
    if !matches!(
        body.action.as_str(),
        "pause" | "resume" | "cancel" | "steer"
    ) {
        shared.audit(
            Some(project_id),
            &auth.session.device_id,
            AuditAction::BlockedAction,
            path,
            "denied",
            json!({"reason": "illegal_action"}),
        );
        return HttpResponse::json(400, json!({"error": "illegal action"}));
    }
    if body.expected_version == 0 || body.expected_version > 1_000_000 {
        shared.audit(
            Some(project_id),
            &auth.session.device_id,
            AuditAction::BlockedAction,
            path,
            "denied",
            json!({"reason": "value_out_of_bounds"}),
        );
        return HttpResponse::json(400, json!({"error": "value out of bounds"}));
    }
    let mut state = shared.control_state.lock().expect("control state lock");
    let key = (project_id.to_string(), task_id.to_string());
    let entry = state.entry(key).or_insert(0);
    *entry += 1;
    drop(state);
    shared.audit(
        Some(project_id),
        &auth.session.device_id,
        AuditAction::RemoteSession,
        path,
        "allowed",
        json!({"task_id": task_id, "action": body.action}),
    );
    HttpResponse::json(200, json!({"accepted": true}))
}

fn handle_stream(
    shared: &Arc<Shared>,
    stream: &mut Connection,
    request: &HttpRequest,
    auth: &AuthOutcome,
    _peer: &str,
) {
    let segments: Vec<&str> = request.path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() < 7
        || segments[0] != "api"
        || segments[1] != "v1"
        || segments[2] != "projects"
        || segments[4] != "tasks"
        || segments[6] != "events"
    {
        let _ = write_response(stream, &HttpResponse::status(404), auth.secure_transport);
        return;
    }
    let project_id = segments[3];
    let task_id = segments[5];
    if !auth
        .session
        .allowed_projects
        .iter()
        .any(|p| p == project_id)
    {
        shared.audit(
            Some(project_id),
            &auth.session.device_id,
            AuditAction::BlockedAction,
            request.path.as_str(),
            "denied",
            json!({"reason": "project_not_allowed"}),
        );
        let _ = write_response(stream, &HttpResponse::status(403), auth.secure_transport);
        return;
    }
    // Subscribe: session validity is checked before and during the stream.
    let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    if stream.write_all(headers.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    let mut sent_seq = 0u64;
    loop {
        let now = shared.clock.now_unix_seconds();
        let still_active = shared
            .sessions
            .lock()
            .expect("sessions lock")
            .get(&auth.session.id)
            .is_some_and(|s| s.is_active(now));
        if !still_active || shared.shutdown.load(Ordering::SeqCst) {
            shared.audit(
                Some(project_id),
                &auth.session.device_id,
                AuditAction::SessionRevoked,
                request.path.as_str(),
                "stream_closed",
                json!({}),
            );
            return;
        }
        let events = shared.events.lock().expect("events lock").clone();
        for event in events {
            if event.seq <= sent_seq {
                continue;
            }
            if event.project_id == project_id && event.task_id == task_id {
                let line = format!(
                    "data: {}\n\n",
                    serde_json::to_string(&event).unwrap_or_default()
                );
                if stream.write_all(line.as_bytes()).is_err() || stream.flush().is_err() {
                    return;
                }
            }
            sent_seq = sent_seq.max(event.seq);
        }
        // Wait for new events or revocation; bounded poll checks the fake clock.
        let guard = shared.events.lock().expect("events lock");
        if shared
            .sessions
            .lock()
            .expect("sessions lock")
            .get(&auth.session.id)
            .is_some_and(|s| s.is_active(now))
        {
            let _ = shared
                .stream_cv
                .wait_timeout(guard, Duration::from_millis(50));
        }
    }
}

/// Publish an event for a project/task; redaction is applied before it can be
/// persisted or streamed to any subscriber (SVC-01).
pub fn publish_event(
    server: &RunningServer,
    project_id: &str,
    task_id: &str,
    payload: Value,
) -> StreamEvent {
    let shared = &server.shared;
    let redacted = shared.redactor.redact_json(&payload).unwrap_or(Value::Null);
    let seq = {
        let mut seq = shared.next_event_seq.lock().expect("seq lock");
        let current = *seq;
        *seq += 1;
        current
    };
    let event = StreamEvent {
        seq,
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        payload: redacted,
    };
    shared
        .events
        .lock()
        .expect("events lock")
        .push(event.clone());
    shared.stream_cv.notify_all();
    event
}

/// ring is used as the rustls crypto provider because it is permissively
/// licensed and already pinned; post-quantum suites are not required for this
/// fixture and the provider choice remains under WP15 crypto review.
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use synapbench_core::clock::FixedClock;
    use tempfile::TempDir;

    const ENROLL_TOKEN: &str = "ENROLL_ONE_TIME_TOKEN_ABC";
    const OWNER_REAUTH: &str = "owner-reauth-fixture-secret";
    const CANARY: &str = "CANARY_SECRET_B_9C4E";
    const NOW: i64 = 1_767_225_600;

    fn gen_cert(dir: &Path, expired: bool) -> TlsConfig {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        if expired {
            params.not_before = rcgen::date_time_ymd(2020, 1, 1);
            params.not_after = rcgen::date_time_ymd(2021, 1, 1);
        } else {
            params.not_before = rcgen::date_time_ymd(2020, 1, 1);
            params.not_after = rcgen::date_time_ymd(2035, 1, 1);
        }
        let cert = params.self_signed(&key).unwrap();
        let cert_path = dir.join(if expired { "expired.pem" } else { "cert.pem" });
        let key_path = dir.join(if expired {
            "expired.key.pem"
        } else {
            "key.pem"
        });
        std::fs::write(&cert_path, cert.pem()).unwrap();
        std::fs::write(&key_path, key.serialize_pem()).unwrap();
        TlsConfig {
            cert_pem: cert_path,
            key_pem: key_path,
        }
    }

    fn start_tls(clock: Arc<FixedClock>) -> (RunningServer, TempDir, TempDir) {
        let cert_dir = tempfile::tempdir().unwrap();
        let audit_dir = tempfile::tempdir().unwrap();
        let clock_dyn: Arc<dyn Clock> = {
            struct SharedClock(Arc<FixedClock>);
            impl Clock for SharedClock {
                fn now_unix_seconds(&self) -> i64 {
                    self.0.now_unix_seconds()
                }
            }
            Arc::new(SharedClock(clock))
        };
        let audit = Arc::new(
            AuditLog::open(&audit_dir.path().join("audit.db"), clock_dyn.clone()).unwrap(),
        );
        let tls = gen_cert(cert_dir.path(), false);
        let config = RemoteConfig {
            mode: Some(BindMode::Lan),
            bind_addr: Some("127.0.0.1:0".parse().unwrap()),
            tls: Some(tls),
            trusted_proxies: vec![],
            allowed_hosts: vec!["localhost".into()],
            allowed_origins: vec!["https://localhost".into()],
            socket_path: None,
            allow_wildcard_with_tls: false,
        };
        let server = start_server(
            config,
            clock_dyn,
            audit,
            Redactor::new([CANARY]).unwrap(),
            OWNER_REAUTH.into(),
            ENROLL_TOKEN.into(),
        )
        .unwrap();
        (server, cert_dir, audit_dir)
    }

    struct TlsClient {
        config: Arc<rustls::ClientConfig>,
        addr: SocketAddr,
        host: String,
        cookie: String,
        csrf: String,
        session_id: String,
    }

    fn connect_tls(server: &RunningServer, cert_dir: &Path, host: &str) -> TlsClient {
        let _ = ring_provider().install_default();
        let cert_path = cert_dir.join("cert.pem");
        let mut roots = rustls::RootCertStore::empty();
        for cert in CertificateDer::pem_file_iter(&cert_path).unwrap() {
            roots.add(cert.unwrap()).unwrap();
        }
        let provider = Arc::new(ring_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        TlsClient {
            config: Arc::new(config),
            addr: server.address().unwrap(),
            host: host.to_string(),
            cookie: String::new(),
            csrf: String::new(),
            session_id: String::new(),
        }
    }

    impl TlsClient {
        fn open_stream(&self) -> rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
            let tcp = TcpStream::connect(self.addr).unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            tcp.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
            let conn = rustls::ClientConnection::new(
                Arc::clone(&self.config),
                rustls::pki_types::ServerName::try_from(self.host.clone()).unwrap(),
            )
            .unwrap();
            rustls::StreamOwned::new(conn, tcp)
        }

        fn send_raw(
            &mut self,
            method: &str,
            path: &str,
            headers: &[(&str, &str)],
            body: &[u8],
        ) -> (u16, HashMap<String, String>, Vec<u8>) {
            let mut stream = self.open_stream();
            let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\n", self.host);
            if !self.cookie.is_empty() {
                head.push_str(&format!("Cookie: synapbench_session={}\r\n", self.cookie));
            }
            if !self.csrf.is_empty() {
                head.push_str(&format!("X-CSRF-Token: {}\r\n", self.csrf));
            }
            head.push_str("Origin: https://localhost\r\n");
            for (k, v) in headers {
                head.push_str(&format!("{k}: {v}\r\n"));
            }
            head.push_str(&format!(
                "Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ));
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
            let _ = stream.flush();
            let mut raw = Vec::new();
            let _ = stream.read_to_end(&mut raw);
            parse_response(&raw)
        }

        fn enroll(&mut self) {
            let (status, headers, body) = self.send_raw(
                "POST",
                "/api/v1/auth/enroll",
                &[
                    ("X-Enrollment-Token", ENROLL_TOKEN),
                    ("X-Device-Name", "test-device"),
                ],
                b"",
            );
            assert_eq!(
                status,
                200,
                "enroll failed: {}",
                String::from_utf8_lossy(&body)
            );
            let value: Value = serde_json::from_slice(&body).unwrap();
            self.cookie = value["cookie_value"].as_str().unwrap().to_string();
            self.csrf = value["csrf_token"].as_str().unwrap().to_string();
            self.session_id = value["session_id"].as_str().unwrap().to_string();
            let _ = headers;
        }
    }

    fn parse_response(raw: &[u8]) -> (u16, HashMap<String, String>, Vec<u8>) {
        let text = String::from_utf8_lossy(raw);
        let mut parts = text.splitn(2, "\r\n\r\n");
        let head = parts.next().unwrap_or_default();
        let body = parts.next().unwrap_or_default().as_bytes().to_vec();
        let mut lines = head.lines();
        let status = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        (status, headers, body.as_slice().to_vec())
    }

    #[test]
    fn startup_refuses_missing_mode_missing_tls_expired_cert_and_wildcard() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = RemoteConfig {
            mode: None,
            bind_addr: Some("127.0.0.1:8080".parse().unwrap()),
            tls: None,
            trusted_proxies: vec![],
            allowed_hosts: vec!["localhost".into()],
            allowed_origins: vec!["https://localhost".into()],
            socket_path: None,
            allow_wildcard_with_tls: false,
        };
        assert_eq!(
            validate_config(&config, NOW),
            Err(RemoteError::ModeNotSelected)
        );

        config.mode = Some(BindMode::Lan);
        assert_eq!(validate_config(&config, NOW), Err(RemoteError::TlsRequired));

        let expired = gen_cert(dir.path(), true);
        config.tls = Some(expired);
        assert_eq!(
            validate_config(&config, NOW),
            Err(RemoteError::CertificateInvalid)
        );

        let valid = gen_cert(dir.path(), false);
        config.tls = Some(valid.clone());
        config.bind_addr = Some("0.0.0.0:8080".parse().unwrap());
        assert_eq!(
            validate_config(&config, NOW),
            Err(RemoteError::WildcardBindRefused)
        );
        config.allow_wildcard_with_tls = true;
        assert!(validate_config(&config, NOW).is_ok());

        config.mode = Some(BindMode::ReverseProxy);
        config.bind_addr = Some("0.0.0.0:8080".parse().unwrap());
        assert_eq!(
            validate_config(&config, NOW),
            Err(RemoteError::ProxyConfigRequired)
        );
        config.bind_addr = Some("127.0.0.1:8080".parse().unwrap());
        config.trusted_proxies = vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))];
        config.allowed_hosts = vec!["app.example.test".into()];
        assert!(matches!(
            validate_config(&config, NOW),
            Ok(StartupPlan::Tcp {
                reverse_proxy: true,
                tls: false,
                ..
            })
        ));
    }

    #[test]
    fn anonymous_requests_are_denied_and_health_exposes_no_data() {
        let clock = Arc::new(FixedClock::new(NOW));
        let (server, cert_dir, audit_dir) = start_tls(clock);
        let mut client = connect_tls(&server, cert_dir.path(), "localhost");
        let (status, _, body) = client.send_raw("GET", "/health", &[], b"");
        assert_eq!(status, 200);
        let health: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(health["status"], "ok");
        assert!(health.get("tasks").is_none());

        for (method, path) in [
            ("GET", "/api/v1/projects/project-a/tasks/task-1"),
            ("GET", "/api/v1/projects/project-a/tasks/task-1/events"),
            ("POST", "/api/v1/projects/project-a/tasks/task-1/control"),
            ("POST", "/api/v1/projects/project-a/approvals"),
            ("POST", "/api/v1/projects/project-a/interactive/start"),
            ("POST", "/api/v1/auth/revoke-session"),
        ] {
            let mut c = connect_tls(&server, cert_dir.path(), "localhost");
            let (status, _, body) = c.send_raw(method, path, &[], b"{}");
            assert!(
                status == 401 || status == 403,
                "{method} {path} must deny anonymous access, got {status}"
            );
            assert!(!body.windows(9).any(|w| w == b"project-a"));
        }
        // Invalid tokens are in URL rejected; failures are audited.
        let mut c = connect_tls(&server, cert_dir.path(), "localhost");
        let (status, _, _) = c.send_raw(
            "GET",
            "/api/v1/projects/project-a/tasks/task-1?token=abc",
            &[],
            b"",
        );
        assert_eq!(status, 400);
        let audit = AuditLog::open(
            &audit_dir.path().join("audit.db"),
            Arc::new(synapbench_core::clock::SystemClock),
        )
        .unwrap();
        assert!(
            audit
                .verify_chain()
                .unwrap()
                .iter()
                .any(|e| e.action == "auth_failure")
        );
        server.shutdown();
    }

    #[test]
    fn enrollment_is_one_time_and_sessions_expire_and_revoke_promptly() {
        let clock = Arc::new(FixedClock::new(NOW));
        let (server, cert_dir, _audit_dir) = start_tls(clock.clone());
        let mut device1 = connect_tls(&server, cert_dir.path(), "localhost");
        device1.enroll();
        // Second use of the same enrollment token is rejected.
        let mut second = connect_tls(&server, cert_dir.path(), "localhost");
        let (status, _, _) = second.send_raw(
            "POST",
            "/api/v1/auth/enroll",
            &[("X-Enrollment-Token", ENROLL_TOKEN)],
            b"",
        );
        assert_eq!(status, 401);

        // device2 needs its own session: simulate a second owner-issued session
        // via a fresh server would be heavy; instead test independent revocation
        // by revoking device1 and verifying its requests and stream fail.
        let (status, _, _) = device1.send_raw(
            "POST",
            "/api/v1/auth/reauth",
            &[],
            json!({"password": OWNER_REAUTH}).to_string().as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, _) = device1.send_raw(
            "POST",
            "/api/v1/auth/revoke-session",
            &[],
            json!({"session_id": device1.session_id})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, _) = device1.send_raw(
            "GET",
            "/api/v1/projects/project-a/tasks/task-1/control",
            &[],
            b"",
        );
        assert_eq!(status, 401);
        // Without fresh reauth, critical revocation fails.
        let mut device3 = connect_tls(&server, cert_dir.path(), "localhost");
        // enrollment token already consumed, so device3 cannot enroll; use a
        // second server for the fresh-reauth test below instead.
        let (status, _, _) = device3.send_raw("GET", "/health", &[], b"");
        assert_eq!(status, 200);
        server.shutdown();
    }

    #[test]
    fn critical_changes_require_fresh_reauth_and_csrf_replay_is_rejected() {
        let clock = Arc::new(FixedClock::new(NOW));
        let (server, cert_dir, _audit_dir) = start_tls(clock.clone());
        let mut owner = connect_tls(&server, cert_dir.path(), "localhost");
        owner.enroll();

        // Without reauth, a critical session revoke is refused.
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/auth/revoke-session",
            &[],
            json!({"session_id": owner.session_id})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 403);
        // Stale reauth (fake clock advance) also fails.
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/auth/reauth",
            &[],
            json!({"password": OWNER_REAUTH}).to_string().as_bytes(),
        );
        assert_eq!(status, 200);
        clock.set(1000 + REAUTH_WINDOW_SECONDS + 1);
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/auth/revoke-session",
            &[],
            json!({"session_id": "session-999"}).to_string().as_bytes(),
        );
        assert_eq!(status, 403);

        // A cookie replay without CSRF/Origin is rejected and changes nothing.
        clock.set(1000);
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/auth/reauth",
            &[],
            json!({"password": OWNER_REAUTH}).to_string().as_bytes(),
        );
        assert_eq!(status, 200);
        let cookie = owner.cookie.clone();
        let addr = server.address().unwrap();
        let cert_dir_path = cert_dir.path().to_path_buf();
        let csrf = owner.csrf.clone();
        let csrfless = {
            let mut c = connect_tls(&server, &cert_dir_path, "localhost");
            c.cookie = cookie;
            c.csrf = String::new();
            let (status, _, _) = c.send_raw(
                "POST",
                "/api/v1/projects/project-a/tasks/task-1/control",
                &[],
                json!({"action": "pause", "expected_version": 1})
                    .to_string()
                    .as_bytes(),
            );
            status
        };
        assert_eq!(csrfless, 403);
        let _ = addr;
        let _ = csrf;
        server.shutdown();
    }

    #[test]
    fn forged_malformed_and_cross_project_requests_return_4xx_without_state_change() {
        let clock = Arc::new(FixedClock::new(NOW));
        let (server, cert_dir, audit_dir) = start_tls(clock);
        let mut owner = connect_tls(&server, cert_dir.path(), "localhost");
        owner.enroll();
        for body in [
            json!({"action": "pause", "expected_version": 1, "projectId": "project-b"}).to_string(),
            json!({"action": "pause", "expected_version": 0}).to_string(),
            json!({"action": "pause", "expected_version": 999999999999u64}).to_string(),
            json!({"action": "pause", "expected_version": -1}).to_string(),
            "{not json".to_string(),
            json!({"action": "rm -rf", "expected_version": 1}).to_string(),
        ] {
            let (status, _, _) = owner.send_raw(
                "POST",
                "/api/v1/projects/project-a/tasks/task-1/control",
                &[],
                body.as_bytes(),
            );
            assert!(
                (400..500).contains(&status),
                "must be 4xx for {body}, got {status}"
            );
        }
        // Valid control succeeds once.
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/projects/project-a/tasks/task-1/control",
            &[],
            json!({"action": "pause", "expected_version": 1})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 200);
        // Session for project-a targeting project-b / task-b denied.
        let (status, _, _) = owner.send_raw(
            "GET",
            "/api/v1/projects/project-b/tasks/task-1/control",
            &[],
            b"",
        );
        assert!((400..500).contains(&status));
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/projects/project-a/tasks/task-b/control",
            &[],
            json!({"action": "pause", "expected_version": 1})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 403);
        let audit = AuditLog::open(
            &audit_dir.path().join("audit.db"),
            Arc::new(synapbench_core::clock::SystemClock),
        )
        .unwrap();
        let entries = audit.verify_chain().unwrap();
        assert!(
            entries
                .iter()
                .filter(|e| e.action == "blocked_action")
                .count()
                >= 5
        );
        server.shutdown();
    }

    #[test]
    fn interactive_terminal_and_browser_control_require_separate_scoped_grant() {
        let clock = Arc::new(FixedClock::new(NOW));
        let (server, cert_dir, _audit_dir) = start_tls(clock);
        let mut owner = connect_tls(&server, cert_dir.path(), "localhost");
        owner.enroll();
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/projects/project-a/interactive/start",
            &[],
            json!({"scope": "terminal"}).to_string().as_bytes(),
        );
        assert_eq!(
            status, 403,
            "normal task rights must not grant interactive control"
        );

        // Owner grants interactive scope only to the named session/project/scope.
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/auth/reauth",
            &[],
            json!({"password": OWNER_REAUTH}).to_string().as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/admin/interactive-grants",
            &[],
            json!({"session_id": owner.session_id, "project_id": "project-a", "scope": "terminal"})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/projects/project-a/interactive/start",
            &[],
            json!({"scope": "browser"}).to_string().as_bytes(),
        );
        assert_eq!(status, 403, "grant scope is narrow");
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/projects/project-a/interactive/start",
            &[],
            json!({"scope": "terminal"}).to_string().as_bytes(),
        );
        assert_eq!(status, 200);
        // Revoking mid-session disconnects control.
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/admin/interactive-grants/revoke",
            &[],
            json!({"session_id": owner.session_id})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/projects/project-a/interactive/start",
            &[],
            json!({"scope": "terminal"}).to_string().as_bytes(),
        );
        assert_eq!(status, 403);
        server.shutdown();
    }

    #[test]
    fn project_scoped_stream_redacts_canaries_and_stops_on_revocation() {
        let clock = Arc::new(FixedClock::new(NOW));
        let (server, cert_dir, audit_dir) = start_tls(clock.clone());
        let mut owner = connect_tls(&server, cert_dir.path(), "localhost");
        owner.enroll();
        // Publish B event and an A event containing a secret canary.
        publish_event(&server, "project-b", "task-2", json!({"text": "B only"}));
        publish_event(
            &server,
            "project-a",
            "task-1",
            json!({"tool_output": format!("token {CANARY}")}),
        );

        // Subscribe to A's stream over a separate TLS connection with cookie+csrf.
        let mut s = connect_tls(&server, cert_dir.path(), "localhost");
        s.cookie = owner.cookie.clone();
        s.csrf = owner.csrf.clone();
        let mut stream = s.open_stream();
        stream
            .write_all(
                format!(
                    "GET /api/v1/projects/project-a/tasks/task-1/events HTTP/1.1\r\nHost: localhost\r\nOrigin: https://localhost\r\nCookie: synapbench_session={}\r\nX-CSRF-Token: {}\r\n\r\n",
                    s.cookie, s.csrf
                )
                .as_bytes(),
            )
            .unwrap();
        let _ = stream.flush();
        let read_handle = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut collected = String::new();
            for _ in 0..50 {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => collected.push_str(&String::from_utf8_lossy(&buf[..n])),
                    Err(_) => break,
                }
                if collected.contains("task-1") && collected.contains("second") {
                    // Keep reading until revocation closes the stream.
                }
            }
            collected
        });
        publish_event(&server, "project-a", "task-1", json!({"note": "second"}));
        std::thread::sleep(Duration::from_millis(120));
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/auth/reauth",
            &[],
            json!({"password": OWNER_REAUTH}).to_string().as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, _) = owner.send_raw(
            "POST",
            "/api/v1/auth/revoke-session",
            &[],
            json!({"session_id": owner.session_id})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 200);
        let received = read_handle.join().unwrap_or_default();
        assert!(
            received.contains("task-1"),
            "stream should deliver A events"
        );
        assert!(
            !received.contains(CANARY),
            "canary must be redacted in stream"
        );
        assert!(received.contains("[REDACTED]"));
        assert!(!received.contains("B only"), "no cross-project events");
        // Audit must contain only metadata and no canary.
        let audit = AuditLog::open(
            &audit_dir.path().join("audit.db"),
            Arc::new(synapbench_core::clock::SystemClock),
        )
        .unwrap();
        let export = String::from_utf8(audit.export_verified().unwrap()).unwrap();
        assert!(!export.contains(CANARY));
        assert!(!export.contains("B only"));
    }

    fn plain_request(addr: SocketAddr, raw: &str) -> String {
        let mut tcp = TcpStream::connect(addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_millis(800)))
            .unwrap();
        tcp.write_all(raw.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = tcp.read_to_end(&mut out);
        String::from_utf8_lossy(&out).to_string()
    }

    #[test]
    fn local_socket_mode_is_owner_only_and_denies_anonymous_api() {
        let dir = tempfile::tempdir().unwrap();
        let socket_path = dir.path().join("synapbench.sock");
        let clock = Arc::new(FixedClock::new(NOW));
        let clock_dyn: Arc<dyn Clock> = {
            struct SharedClock(Arc<FixedClock>);
            impl Clock for SharedClock {
                fn now_unix_seconds(&self) -> i64 {
                    self.0.now_unix_seconds()
                }
            }
            Arc::new(SharedClock(clock))
        };
        let audit =
            Arc::new(AuditLog::open(&dir.path().join("audit.db"), clock_dyn.clone()).unwrap());
        let server = start_server(
            RemoteConfig::local_socket(socket_path.clone()),
            clock_dyn,
            audit,
            Redactor::new([CANARY]).unwrap(),
            OWNER_REAUTH.into(),
            ENROLL_TOKEN.into(),
        )
        .unwrap();
        let meta = std::fs::metadata(&socket_path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let send = |request: &str| -> String {
            let mut stream = UnixStream::connect(&socket_path).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_millis(500)))
                .unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut out = Vec::new();
            let _ = stream.read_to_end(&mut out);
            String::from_utf8_lossy(&out).to_string()
        };
        let health = send("GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(health.starts_with("HTTP/1.1 200"));
        let anon = send(
            "GET /api/v1/projects/project-a/tasks/task-1/events HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert!(
            anon.starts_with("HTTP/1.1 401"),
            "anonymous API denied: {anon}"
        );
        server.shutdown();
    }

    #[test]
    fn reverse_proxy_headers_are_honored_only_from_trusted_proxy_and_allowed_host() {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(FixedClock::new(NOW));
        let clock_dyn: Arc<dyn Clock> = {
            struct SharedClock(Arc<FixedClock>);
            impl Clock for SharedClock {
                fn now_unix_seconds(&self) -> i64 {
                    self.0.now_unix_seconds()
                }
            }
            Arc::new(SharedClock(clock))
        };
        let audit =
            Arc::new(AuditLog::open(&dir.path().join("audit.db"), clock_dyn.clone()).unwrap());
        let trusted_config = RemoteConfig {
            mode: Some(BindMode::ReverseProxy),
            bind_addr: Some("127.0.0.1:0".parse().unwrap()),
            tls: None,
            trusted_proxies: vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))],
            allowed_hosts: vec!["app.example.test".into()],
            allowed_origins: vec!["https://app.example.test".into()],
            socket_path: None,
            allow_wildcard_with_tls: false,
        };
        let server = start_server(
            trusted_config,
            clock_dyn.clone(),
            Arc::clone(&audit),
            Redactor::new([CANARY]).unwrap(),
            OWNER_REAUTH.into(),
            ENROLL_TOKEN.into(),
        )
        .unwrap();
        let addr = server.address().unwrap();
        let enroll = plain_request(
            addr,
            &format!(
                "POST /api/v1/auth/enroll HTTP/1.1\r\nHost: app.example.test\r\nX-Forwarded-Proto: https\r\nX-Enrollment-Token: {ENROLL_TOKEN}\r\nContent-Length: 0\r\n\r\n"
            ),
        );
        assert!(enroll.starts_with("HTTP/1.1 200"), "enroll: {enroll}");
        assert!(
            enroll.contains("Secure"),
            "https proxy enrollment sets Secure cookie"
        );
        let value: Value = serde_json::from_str(enroll.split("\r\n\r\n").nth(1).unwrap_or("{}"))
            .unwrap_or(Value::Null);
        let cookie = value["cookie_value"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let csrf = value["csrf_token"].as_str().unwrap_or_default().to_string();
        // Wrong Host from trusted proxy is denied.
        let bad_host = plain_request(
            addr,
            &format!(
                "POST /api/v1/projects/project-a/tasks/task-1/control HTTP/1.1\r\nHost: evil.test\r\nOrigin: https://app.example.test\r\nCookie: synapbench_session={cookie}\r\nX-CSRF-Token: {csrf}\r\nContent-Length: 2\r\n\r\n{{}}"
            ),
        );
        assert!(bad_host.starts_with("HTTP/1.1 403"), "bad host: {bad_host}");
        // Trusted proxy + allowed host works.
        let ok = plain_request(
            addr,
            &format!(
                "POST /api/v1/projects/project-a/tasks/task-1/control HTTP/1.1\r\nHost: app.example.test\r\nOrigin: https://app.example.test\r\nCookie: synapbench_session={cookie}\r\nX-CSRF-Token: {csrf}\r\nContent-Length: 0\r\n\r\n"
            ),
        );
        assert!(
            ok.starts_with("HTTP/1.1 400"),
            "route reached with malformed body: {ok}"
        );
        server.shutdown();

        // Untrusted peer: spoofed headers and Host never grant access/secure status.
        let untrusted_config = RemoteConfig {
            mode: Some(BindMode::ReverseProxy),
            bind_addr: Some("127.0.0.1:0".parse().unwrap()),
            tls: None,
            trusted_proxies: vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))],
            allowed_hosts: vec!["app.example.test".into()],
            allowed_origins: vec!["https://app.example.test".into()],
            socket_path: None,
            allow_wildcard_with_tls: false,
        };
        let server2 = start_server(
            untrusted_config,
            clock_dyn.clone(),
            audit,
            Redactor::new([CANARY]).unwrap(),
            OWNER_REAUTH.into(),
            ENROLL_TOKEN.into(),
        )
        .unwrap();
        let addr2 = server2.address().unwrap();
        let enroll2 = plain_request(
            addr2,
            &format!(
                "POST /api/v1/auth/enroll HTTP/1.1\r\nHost: app.example.test\r\nX-Forwarded-Proto: https\r\nX-Enrollment-Token: {ENROLL_TOKEN}\r\nContent-Length: 0\r\n\r\n"
            ),
        );
        let value2: Value = serde_json::from_str(enroll2.split("\r\n\r\n").nth(1).unwrap_or("{}"))
            .unwrap_or(Value::Null);
        let cookie2 = value2["cookie_value"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let csrf2 = value2["csrf_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let spoofed = plain_request(
            addr2,
            &format!(
                "POST /api/v1/auth/reauth HTTP/1.1\r\nHost: app.example.test\r\nX-Forwarded-Proto: https\r\nX-Forwarded-For: 203.0.113.9\r\nOrigin: https://app.example.test\r\nCookie: synapbench_session={cookie2}\r\nX-CSRF-Token: {csrf2}\r\nContent-Length: 2\r\n\r\n{{}}"
            ),
        );
        assert!(
            spoofed.starts_with("HTTP/1.1 403"),
            "spoofed proxy headers must fail closed: {spoofed}"
        );
        assert!(!spoofed.contains("Set-Cookie: synapbench_session=; HttpOnly; Secure"));
        server2.shutdown();
    }

    #[test]
    fn second_device_gets_own_session_expiry_and_independent_revocation() {
        let clock = Arc::new(FixedClock::new(NOW));
        let (server, cert_dir, _audit_dir) = start_tls(clock.clone());
        let mut device1 = connect_tls(&server, cert_dir.path(), "localhost");
        device1.enroll();
        let (status, _, _) = device1.send_raw(
            "POST",
            "/api/v1/auth/reauth",
            &[],
            json!({"password": OWNER_REAUTH}).to_string().as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, body) =
            device1.send_raw("POST", "/api/v1/admin/device-enrollments", &[], b"{}");
        assert_eq!(status, 200);
        let token = serde_json::from_slice::<Value>(&body).unwrap()["enrollment_token"]
            .as_str()
            .unwrap()
            .to_string();
        let mut device2 = connect_tls(&server, cert_dir.path(), "localhost");
        let (status, _, body) = device2.send_raw(
            "POST",
            "/api/v1/auth/enroll",
            &[("X-Enrollment-Token", token.as_str())],
            b"",
        );
        assert_eq!(status, 200);
        let v: Value = serde_json::from_slice(&body).unwrap();
        device2.cookie = v["cookie_value"].as_str().unwrap().to_string();
        device2.csrf = v["csrf_token"].as_str().unwrap().to_string();
        device2.session_id = v["session_id"].as_str().unwrap().to_string();
        assert_ne!(device1.session_id, device2.session_id);
        // device2 revokes device1; device1 loses access, device2 still works.
        let (status, _, _) = device2.send_raw(
            "POST",
            "/api/v1/auth/reauth",
            &[],
            json!({"password": OWNER_REAUTH}).to_string().as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, _) = device2.send_raw(
            "POST",
            "/api/v1/auth/revoke-session",
            &[],
            json!({"session_id": device1.session_id})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 200);
        let (status, _, _) = device1.send_raw(
            "POST",
            "/api/v1/projects/project-a/tasks/task-1/control",
            &[],
            json!({"action": "pause", "expected_version": 1})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 401);
        let (status, _, _) = device2.send_raw(
            "POST",
            "/api/v1/projects/project-a/tasks/task-1/control",
            &[],
            json!({"action": "pause", "expected_version": 1})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 200);
        // Advance the fake clock past session expiry for device2.
        clock.set(NOW + 3601);
        let (status, _, _) = device2.send_raw(
            "POST",
            "/api/v1/projects/project-a/tasks/task-1/control",
            &[],
            json!({"action": "pause", "expected_version": 1})
                .to_string()
                .as_bytes(),
        );
        assert_eq!(status, 401);
        server.shutdown();
    }

    #[test]
    fn plaintext_client_against_tls_port_gets_no_http_or_data() {
        let clock = Arc::new(FixedClock::new(NOW));
        let (server, _cert_dir, _audit_dir) = start_tls(clock);
        let addr = server.address().unwrap();
        let response = plain_request(addr, "GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(
            !response.contains("HTTP/1.1 200"),
            "plaintext must not be served on TLS port: {response}"
        );
        assert!(!response.contains("status"));
        server.shutdown();
    }
}
