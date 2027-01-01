//! Bounded MCP client boundary for the recorded `2026-07-28` protocol revision.
//! Supports stdio and loopback Streamable HTTP fixtures, lazy connection,
//! version negotiation through `server/discover`, capability-scoped discovery,
//! brokered HTTP authentication, deterministic deadlines, cancellation and
//! cleanup. Serving stays disabled.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

use impkeeper_core::clock::Clock;
use impkeeper_security::broker::BrokerTarget;
use impkeeper_security::sandbox::{PreparedSandbox, SandboxProfile, prepare_sandbox};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::WorkerLimits;

pub const MCP_PROTOCOL_VERSION: &str = "2026-07-28";
pub const MCP_SUPPORTED_VERSIONS: [&str; 1] = [MCP_PROTOCOL_VERSION];
pub const MCP_SERVING_ENABLED: bool = false;
pub const MAX_MCP_MESSAGE_BYTES: usize = 65_536;
pub const MAX_MCP_ITEMS: usize = 32;
const MAX_MCP_PAGES: usize = 4;
const MAX_STDIO_ARGS: usize = 16;
const MAX_TOOL_TEXT_BYTES: usize = 16 * 1024;
const MAX_SCHEMA_BYTES: usize = 16 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum McpError {
    IdentityMismatch,
    ServingDisabled,
    VersionUnsupported,
    SchemaRejected,
    InvalidResponse,
    Oversize,
    TransportUnavailable,
    /// The limited stdio server exceeded its CPU or address-space limit.
    ResourceLimitExceeded,
    CredentialDenied,
    WaitingLocked,
    Timeout,
    Cancelled,
    UnknownTool,
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self {
            Self::IdentityMismatch => "identity_mismatch",
            Self::ServingDisabled => "serving_disabled",
            Self::VersionUnsupported => "version_unsupported",
            Self::SchemaRejected => "schema_rejected",
            Self::InvalidResponse => "invalid_response",
            Self::Oversize => "oversize",
            Self::TransportUnavailable => "transport_unavailable",
            Self::ResourceLimitExceeded => crate::RESOURCE_LIMIT_LABEL,
            Self::CredentialDenied => "credential_denied",
            Self::WaitingLocked => "waiting_locked",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::UnknownTool => "unknown_tool",
        };
        f.write_str(label)
    }
}

impl std::error::Error for McpError {}

/// Explicit server identity recorded from the trusted caller. Host, port,
/// path and resolved IP are exact; loopback only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointIdentity {
    pub host: String,
    pub port: u16,
    pub path: String,
    pub resolved_ip: String,
}

impl EndpointIdentity {
    pub fn loopback(port: u16, path: &str) -> Self {
        Self {
            host: "127.0.0.1".into(),
            port,
            path: path.into(),
            resolved_ip: "127.0.0.1".into(),
        }
    }

    fn validate(&self) -> Result<(), McpError> {
        let loopback_host = self.host == "127.0.0.1" || self.host == "localhost";
        if !loopback_host
            || self.resolved_ip != "127.0.0.1"
            || self.port == 0
            || !self.path.starts_with('/')
            || self.path.len() > 128
            || self.path.contains([' ', '?', '#', '\r', '\n'])
        {
            return Err(McpError::IdentityMismatch);
        }
        Ok(())
    }

    pub fn broker_target(&self) -> BrokerTarget {
        BrokerTarget {
            host: self.host.clone(),
            port: self.port,
            path: self.path.clone(),
            host_header: self.host.clone(),
            resolved_ip: self.resolved_ip.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum McpTransportSpec {
    Stdio {
        program: PathBuf,
        args: Vec<OsString>,
        /// Absolute project root the client confines the server to: the WP02
        /// `mcp` Landlock+seccomp profile is applied in the child before
        /// `exec` (ADR 0228).
        project_root: PathBuf,
    },
    StreamableHttp {
        endpoint: EndpointIdentity,
    },
}

#[derive(Debug, Clone)]
pub enum McpServerIdentity {
    StdioProcess { program: PathBuf },
    HttpEndpoint(EndpointIdentity),
}

#[derive(Debug)]
pub struct McpClientSpec {
    pub server_id: String,
    pub transport: McpTransportSpec,
    pub identity: McpServerIdentity,
    /// Optional stdio server limit override; omitted or zero fields select
    /// the host defaults (`60` CPU seconds, `8192` MiB address space, `4096`
    /// MiB resident memory).
    pub limits: Option<WorkerLimits>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Capabilities {
    pub tools: bool,
    pub resources: bool,
    pub prompts: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoverySummary {
    pub server_id: String,
    pub version: String,
    pub capabilities: Capabilities,
    pub server_info_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip)]
    pub input_schema: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResourceInfo {
    pub uri: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromptInfo {
    pub name: String,
    pub arguments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Discovery {
    pub tools: Vec<ToolInfo>,
    pub resources: Vec<ResourceInfo>,
    pub prompts: Vec<PromptInfo>,
    pub pages: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolCallResult {
    pub text: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct ShutdownReport {
    pub stopped: bool,
    pub killed: bool,
    pub cancel_notification_sent: bool,
}

#[derive(Debug, Clone)]
pub struct HttpReply {
    pub status: u16,
    pub content_type: String,
    pub body: String,
}

/// Request control passed to the HTTP post closure so fixtures can advance a
/// fixed clock or request cancellation after the request is sent, and so the
/// closure can poll cancellation/deadline state without wall-clock sleeps.
pub struct IoControl<'a> {
    deadline: Option<i64>,
    clock: Option<&'a dyn Clock>,
    cancelled: &'a dyn Fn() -> bool,
}

impl IoControl<'_> {
    pub fn check(&self) -> Result<(), McpError> {
        if (self.cancelled)() {
            Err(McpError::Cancelled)
        } else if deadline_expired(self.deadline, self.clock) {
            Err(McpError::Timeout)
        } else {
            Ok(())
        }
    }
}

pub type HttpPost<'a> = Box<
    dyn for<'b> FnMut(
            &EndpointIdentity,
            &BrokerTarget,
            &[(String, String)],
            &[u8],
            &mut IoControl<'b>,
        ) -> Result<HttpReply, McpError>
        + 'a,
>;

struct Negotiated {
    version: String,
    capabilities: Capabilities,
    server_info_present: bool,
}

enum StdioMessage {
    Line(Result<String, &'static str>),
    Closed,
}

struct StdioState {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: mpsc::Receiver<StdioMessage>,
    reader: Option<JoinHandle<()>>,
    /// Normalized resident-memory bound sampled at each stdio poll tick.
    resident_memory_mb: u32,
}

enum RpcFailure {
    Transport(McpError),
    Version { supported: Vec<String> },
    Other,
}

pub struct McpClient<'a> {
    spec: McpClientSpec,
    version: String,
    negotiated: Option<Negotiated>,
    known_tools: BTreeMap<String, Value>,
    stdio: Option<StdioState>,
    http_post: Option<HttpPost<'a>>,
    http_connected: bool,
    next_id: u64,
    trace: Vec<&'static str>,
    on_request_sent: Option<Box<dyn FnMut() + 'a>>,
}

/// Serving is disabled by default and not implemented for WP04: starting it
/// always fails closed without opening a listener.
pub fn start_serving() -> Result<(), McpError> {
    Err(McpError::ServingDisabled)
}

pub fn serving_enabled() -> bool {
    MCP_SERVING_ENABLED
}

fn deadline_expired(deadline: Option<i64>, clock: Option<&dyn Clock>) -> bool {
    match (deadline, clock) {
        (Some(deadline), Some(clock)) => clock.now_unix_seconds() >= deadline,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

fn state_check(
    cancelled: &impl Fn() -> bool,
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
) -> Result<(), McpError> {
    if cancelled() {
        Err(McpError::Cancelled)
    } else if deadline_expired(deadline, clock) {
        Err(McpError::Timeout)
    } else {
        Ok(())
    }
}

fn valid_version(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..].iter().all(u8::is_ascii_digit)
}

fn validate_spec(spec: &McpClientSpec) -> Result<(), McpError> {
    let id = &spec.server_id;
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        return Err(McpError::IdentityMismatch);
    }
    match (&spec.transport, &spec.identity) {
        (
            McpTransportSpec::Stdio {
                program,
                args,
                project_root,
            },
            McpServerIdentity::StdioProcess { program: expected },
        ) => {
            if program != expected
                || !program.is_absolute()
                || !project_root.is_absolute()
                || args.len() > MAX_STDIO_ARGS
                || args.iter().any(|arg| arg.len() > 256)
            {
                return Err(McpError::IdentityMismatch);
            }
            Ok(())
        }
        (
            McpTransportSpec::StreamableHttp { endpoint },
            McpServerIdentity::HttpEndpoint(expected),
        ) => {
            if endpoint != expected {
                return Err(McpError::IdentityMismatch);
            }
            endpoint.validate()
        }
        _ => Err(McpError::IdentityMismatch),
    }
}

fn prepare_stdio_sandbox(program: &Path, project_root: &Path) -> Result<PreparedSandbox, McpError> {
    if !program.is_absolute()
        || !project_root.is_absolute()
        || !program.is_file()
        || !project_root.is_dir()
    {
        return Err(McpError::TransportUnavailable);
    }
    // Read+execute only: the host-supplied server executable plus the existing
    // system runtime roots needed by its dynamic loader. Writes stay confined
    // to the project root by the `mcp` profile.
    let mut roots: Vec<&Path> = vec![program];
    for runtime in ["/usr", "/lib", "/lib64", "/bin"] {
        let path = Path::new(runtime);
        if path.exists() {
            roots.push(path);
        }
    }
    prepare_sandbox(SandboxProfile::Mcp, project_root, &roots)
        .map_err(|_| McpError::TransportUnavailable)
}

fn spawn_stdio(
    program: &PathBuf,
    args: &[OsString],
    project_root: &Path,
    limits: Option<WorkerLimits>,
) -> Result<StdioState, McpError> {
    // Build the isolation plan in the parent so the child `pre_exec` closure
    // allocates nothing; any failure refuses the spawn before an exec.
    let prepared = prepare_stdio_sandbox(program, project_root)?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let limits = limits
        .map(WorkerLimits::normalized)
        .unwrap_or_else(WorkerLimits::host_default);
    limits.apply_to(&mut command);
    // SAFETY: the closure runs between fork and exec; `PreparedSandbox::apply`
    // only uses pre-built C strings, stack values and raw syscalls.
    unsafe {
        command.pre_exec(move || {
            prepared
                .apply()
                .map_err(|_| std::io::Error::from_raw_os_error(libc::EPERM))
        });
    }
    let mut child = command
        .spawn()
        .map_err(|_| McpError::TransportUnavailable)?;
    let stdin = child.stdin.take();
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(McpError::TransportUnavailable);
    };
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::Builder::new()
        .name("impkeeper-mcp-stdio".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut buf = Vec::new();
                let mut limited = (&mut reader).take((MAX_MCP_MESSAGE_BYTES + 1) as u64);
                match limited.read_until(b'\n', &mut buf) {
                    Ok(0) => {
                        let _ = tx.send(StdioMessage::Closed);
                        return;
                    }
                    Ok(_) => {
                        if buf.len() > MAX_MCP_MESSAGE_BYTES {
                            let _ = tx.send(StdioMessage::Line(Err("oversize")));
                            return;
                        }
                        match String::from_utf8(buf) {
                            Ok(line) => {
                                if tx
                                    .send(StdioMessage::Line(Ok(line.trim_end().to_string())))
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            Err(_) => {
                                let _ = tx.send(StdioMessage::Line(Err("utf8")));
                                return;
                            }
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(StdioMessage::Line(Err("io")));
                        return;
                    }
                }
            }
        });
    if reader.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(McpError::TransportUnavailable);
    }
    Ok(StdioState {
        child,
        stdin,
        rx,
        reader: reader.ok(),
        resident_memory_mb: limits.resident_memory_mb,
    })
}

fn response_for(value: &Value, id: &str) -> Result<Option<Value>, RpcFailure> {
    let Some(object) = value.as_object() else {
        return Err(RpcFailure::Transport(McpError::InvalidResponse));
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(RpcFailure::Transport(McpError::InvalidResponse));
    }
    if object.contains_key("method") {
        // Notifications are ignored; server-initiated requests are forbidden
        // by the 2026-07-28 revision.
        if object.contains_key("id") {
            return Err(RpcFailure::Transport(McpError::InvalidResponse));
        }
        return Ok(None);
    }
    let Some(response_id) = object.get("id") else {
        return Err(RpcFailure::Transport(McpError::InvalidResponse));
    };
    if response_id.as_str() != Some(id) {
        return Err(RpcFailure::Transport(McpError::InvalidResponse));
    }
    if let Some(error) = object.get("error") {
        return Err(map_rpc_error(error));
    }
    match object.get("result") {
        Some(result) => Ok(Some(result.clone())),
        None => Err(RpcFailure::Transport(McpError::InvalidResponse)),
    }
}

fn map_rpc_error(error: &Value) -> RpcFailure {
    let Some(object) = error.as_object() else {
        return RpcFailure::Other;
    };
    let code = object.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code == -32022
        && let Some(list) = object
            .get("data")
            .and_then(|data| data.get("supported"))
            .and_then(Value::as_array)
    {
        let versions: Vec<String> = list
            .iter()
            .filter_map(Value::as_str)
            .filter(|value| valid_version(value))
            .take(8)
            .map(str::to_string)
            .collect();
        if !versions.is_empty() {
            return RpcFailure::Version {
                supported: versions,
            };
        }
    }
    RpcFailure::Other
}

fn parse_http_reply(reply: &HttpReply, id: &str) -> Result<Value, RpcFailure> {
    if reply.status != 200 && reply.status != 400 {
        return Err(RpcFailure::Transport(McpError::InvalidResponse));
    }
    let content_type = reply
        .content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if content_type == "application/json" {
        if reply.body.len() > MAX_MCP_MESSAGE_BYTES {
            return Err(RpcFailure::Transport(McpError::Oversize));
        }
        let value: Value = serde_json::from_str(&reply.body)
            .map_err(|_| RpcFailure::Transport(McpError::InvalidResponse))?;
        response_for(&value, id)?.ok_or(RpcFailure::Transport(McpError::InvalidResponse))
    } else if content_type == "text/event-stream" {
        if reply.status != 200 {
            return Err(RpcFailure::Transport(McpError::InvalidResponse));
        }
        let mut ignored = 0usize;
        for line in reply.body.lines() {
            let line = line.trim_end_matches('\r');
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data.is_empty() {
                continue;
            }
            let value: Value = serde_json::from_str(data)
                .map_err(|_| RpcFailure::Transport(McpError::InvalidResponse))?;
            if let Some(result) = response_for(&value, id)? {
                return Ok(result);
            }
            ignored += 1;
            if ignored > MAX_MCP_ITEMS {
                return Err(RpcFailure::Transport(McpError::InvalidResponse));
            }
        }
        Err(RpcFailure::Transport(McpError::InvalidResponse))
    } else {
        Err(RpcFailure::Transport(McpError::InvalidResponse))
    }
}

fn rpc_to_mcp(error: RpcFailure) -> McpError {
    match error {
        RpcFailure::Transport(err) => err,
        RpcFailure::Version { .. } => McpError::VersionUnsupported,
        RpcFailure::Other => McpError::InvalidResponse,
    }
}

fn complete_object(result: &Value) -> Result<&Map<String, Value>, McpError> {
    let Some(object) = result.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    match object.get("resultType") {
        None => {}
        Some(Value::String(kind)) if kind == "complete" => {}
        _ => return Err(McpError::SchemaRejected),
    }
    Ok(object)
}

fn parse_capabilities(value: &Value) -> Result<Capabilities, McpError> {
    let Some(object) = value.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    if object.len() > 32 {
        return Err(McpError::SchemaRejected);
    }
    for (key, value) in object {
        if key.len() > 64 || !value.is_object() {
            return Err(McpError::SchemaRejected);
        }
    }
    Ok(Capabilities {
        tools: object.contains_key("tools"),
        resources: object.contains_key("resources"),
        prompts: object.contains_key("prompts"),
    })
}

fn parse_next_cursor(object: &Map<String, Value>) -> Result<Option<String>, McpError> {
    match object.get("nextCursor") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(cursor))
            if !cursor.is_empty()
                && cursor.len() <= 128
                && !cursor.bytes().any(|b| b.is_ascii_control()) =>
        {
            Ok(Some(cursor.clone()))
        }
        _ => Err(McpError::SchemaRejected),
    }
}

fn validate_input_schema(schema: &Value) -> Result<(), McpError> {
    let Some(object) = schema.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    if object.get("type").and_then(Value::as_str) != Some("object") {
        return Err(McpError::SchemaRejected);
    }
    let Some(properties) = object.get("properties") else {
        return Ok(());
    };
    let Some(properties) = properties.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    if let Some(required) = object.get("required") {
        let Some(list) = required.as_array() else {
            return Err(McpError::SchemaRejected);
        };
        if list.len() > 64 {
            return Err(McpError::SchemaRejected);
        }
        for field in list {
            let Some(field) = field.as_str() else {
                return Err(McpError::SchemaRejected);
            };
            if !properties.contains_key(field) {
                return Err(McpError::SchemaRejected);
            }
        }
    }
    let mut header_names: Vec<String> = Vec::new();
    for prop_schema in properties.values() {
        let Some(prop_object) = prop_schema.as_object() else {
            return Err(McpError::SchemaRejected);
        };
        let Some(header) = prop_object.get("x-mcp-header") else {
            continue;
        };
        let Some(header) = header.as_str() else {
            return Err(McpError::SchemaRejected);
        };
        if header.is_empty()
            || header.len() > 64
            || !header
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || header_names
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(header))
        {
            return Err(McpError::SchemaRejected);
        }
        let kind = prop_object
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !matches!(kind, "string" | "integer" | "boolean") {
            return Err(McpError::SchemaRejected);
        }
        header_names.push(header.to_string());
    }
    Ok(())
}

fn parse_tool(value: &Value) -> Result<ToolInfo, McpError> {
    let Some(object) = value.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    let Some(name) = object.get("name").and_then(Value::as_str) else {
        return Err(McpError::SchemaRejected);
    };
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        return Err(McpError::SchemaRejected);
    }
    let description = match object.get("description") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.len() <= 1024 => Some(text.clone()),
        _ => return Err(McpError::SchemaRejected),
    };
    if let Some(_meta) = object.get("_meta")
        && !_meta.is_object()
    {
        return Err(McpError::SchemaRejected);
    }
    let schema = object.get("inputSchema").ok_or(McpError::SchemaRejected)?;
    validate_input_schema(schema)?;
    let serialized = serde_json::to_string(schema).map_err(|_| McpError::SchemaRejected)?;
    if serialized.len() > MAX_SCHEMA_BYTES {
        return Err(McpError::SchemaRejected);
    }
    Ok(ToolInfo {
        name: name.to_string(),
        description,
        input_schema: schema.clone(),
    })
}

fn parse_resource(value: &Value) -> Result<ResourceInfo, McpError> {
    let Some(object) = value.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    let Some(uri) = object.get("uri").and_then(Value::as_str) else {
        return Err(McpError::SchemaRejected);
    };
    let Some(name) = object.get("name").and_then(Value::as_str) else {
        return Err(McpError::SchemaRejected);
    };
    if uri.is_empty()
        || uri.len() > 256
        || uri
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        || name.is_empty()
        || name.len() > 128
        || name.bytes().any(|b| b.is_ascii_control())
    {
        return Err(McpError::SchemaRejected);
    }
    Ok(ResourceInfo {
        uri: uri.to_string(),
        name: name.to_string(),
    })
}

fn parse_prompt(value: &Value) -> Result<PromptInfo, McpError> {
    let Some(object) = value.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    let Some(name) = object.get("name").and_then(Value::as_str) else {
        return Err(McpError::SchemaRejected);
    };
    if name.is_empty() || name.len() > 128 || name.bytes().any(|b| b.is_ascii_control()) {
        return Err(McpError::SchemaRejected);
    }
    let mut arguments = Vec::new();
    if let Some(list) = object.get("arguments") {
        let Some(list) = list.as_array() else {
            return Err(McpError::SchemaRejected);
        };
        if list.len() > MAX_MCP_ITEMS {
            return Err(McpError::SchemaRejected);
        }
        for argument in list {
            let Some(argument) = argument.as_object() else {
                return Err(McpError::SchemaRejected);
            };
            let Some(argument_name) = argument.get("name").and_then(Value::as_str) else {
                return Err(McpError::SchemaRejected);
            };
            if argument_name.is_empty()
                || argument_name.len() > 128
                || argument_name.bytes().any(|b| b.is_ascii_control())
            {
                return Err(McpError::SchemaRejected);
            }
            arguments.push(argument_name.to_string());
        }
    }
    Ok(PromptInfo {
        name: name.to_string(),
        arguments,
    })
}

fn validate_arguments(schema: &Value, arguments: &Value) -> Result<(), McpError> {
    let Some(arguments) = arguments.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    let Some(schema) = schema.as_object() else {
        return Err(McpError::SchemaRejected);
    };
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for field in required {
            if let Some(field) = field.as_str()
                && !arguments.contains_key(field)
            {
                return Err(McpError::SchemaRejected);
            }
        }
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        if schema.get("additionalProperties").and_then(Value::as_bool) == Some(false) {
            for key in arguments.keys() {
                if !properties.contains_key(key) {
                    return Err(McpError::SchemaRejected);
                }
            }
        }
        for (key, value) in arguments {
            let Some(property) = properties.get(key).and_then(Value::as_object) else {
                continue;
            };
            let kind = property.get("type").and_then(Value::as_str);
            let matches = match kind {
                Some("string") => value.is_string(),
                Some("boolean") => value.is_boolean(),
                Some("integer") => value.as_i64().is_some(),
                Some("number") => value.is_number(),
                Some("object") => value.is_object(),
                Some("array") => value.is_array(),
                _ => true,
            };
            if !matches {
                return Err(McpError::SchemaRejected);
            }
        }
    }
    Ok(())
}

impl<'a> McpClient<'a> {
    pub fn new(spec: McpClientSpec, http_post: Option<HttpPost<'a>>) -> Result<Self, McpError> {
        validate_spec(&spec)?;
        if matches!(spec.transport, McpTransportSpec::StreamableHttp { .. }) && http_post.is_none()
        {
            return Err(McpError::TransportUnavailable);
        }
        Ok(Self {
            spec,
            version: MCP_PROTOCOL_VERSION.to_string(),
            negotiated: None,
            known_tools: BTreeMap::new(),
            stdio: None,
            http_post,
            http_connected: false,
            next_id: 0,
            trace: vec!["client_created"],
            on_request_sent: None,
        })
    }

    pub fn set_request_hook(&mut self, hook: Box<dyn FnMut() + 'a>) {
        self.on_request_sent = Some(hook);
    }

    pub fn trace(&self) -> &[&'static str] {
        &self.trace
    }

    pub fn capabilities(&self) -> Option<Capabilities> {
        self.negotiated.as_ref().map(|n| n.capabilities)
    }

    pub fn negotiated_version(&self) -> Option<&str> {
        self.negotiated.as_ref().map(|n| n.version.as_str())
    }

    pub fn stdio_spawned(&self) -> bool {
        self.trace.contains(&"stdio_spawned")
    }

    pub fn stdio_stopped(&self) -> bool {
        self.trace
            .iter()
            .any(|label| matches!(*label, "stdio_exited" | "stdio_killed"))
    }

    fn next_request(&mut self, method: &str, mut params: Value) -> (String, String) {
        self.next_id += 1;
        let id = format!("req-{}", self.next_id);
        if !params.is_object() {
            params = json!({});
        }
        let meta = json!({
            "io.modelcontextprotocol/protocolVersion": self.version,
            "io.modelcontextprotocol/clientInfo": {
                "name": "impkeeper-fixture-client",
                "version": "0.1.0"
            },
            "io.modelcontextprotocol/clientCapabilities": {}
        });
        if let Some(object) = params.as_object_mut() {
            object.insert("_meta".into(), meta);
        }
        let message = json!({
            "jsonrpc": "2.0",
            "id": &id,
            "method": method,
            "params": params
        });
        (id, message.to_string())
    }

    fn exchange(
        &mut self,
        method: &str,
        params: Value,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Value, RpcFailure> {
        state_check(cancelled, deadline, clock).map_err(RpcFailure::Transport)?;
        let (id, message) = self.next_request(method, params.clone());
        match &self.spec.transport {
            McpTransportSpec::Stdio { .. } => {
                self.exchange_stdio(&id, &message, deadline, clock, cancelled)
            }
            McpTransportSpec::StreamableHttp { endpoint } => {
                let endpoint = endpoint.clone();
                self.exchange_http(
                    &endpoint, &id, method, &params, &message, deadline, clock, cancelled,
                )
            }
        }
    }

    fn exchange_stdio(
        &mut self,
        id: &str,
        message: &str,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Value, RpcFailure> {
        if self.stdio.is_none() {
            let McpTransportSpec::Stdio {
                program,
                args,
                project_root,
            } = &self.spec.transport
            else {
                return Err(RpcFailure::Transport(McpError::TransportUnavailable));
            };
            let state = spawn_stdio(program, args, project_root, self.spec.limits)
                .map_err(RpcFailure::Transport)?;
            self.trace.push("stdio_spawned");
            self.stdio = Some(state);
        }
        {
            let Some(state) = self.stdio.as_mut() else {
                return Err(RpcFailure::Transport(McpError::TransportUnavailable));
            };
            let Some(stdin) = state.stdin.as_mut() else {
                return Err(RpcFailure::Transport(McpError::TransportUnavailable));
            };
            if writeln!(stdin, "{message}")
                .and_then(|_| stdin.flush())
                .is_err()
            {
                return Err(RpcFailure::Transport(McpError::TransportUnavailable));
            }
        }
        if let Some(hook) = self.on_request_sent.as_mut() {
            hook();
        }
        let mut ignored = 0usize;
        loop {
            if let Err(err) = state_check(cancelled, deadline, clock) {
                let reason = if err == McpError::Timeout {
                    "timeout"
                } else {
                    "cancelled"
                };
                let notification = json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/cancelled",
                    "params": {"requestId": id, "reason": reason}
                })
                .to_string();
                let label = if err == McpError::Timeout {
                    "timeout_notification_sent"
                } else {
                    "cancel_notification_sent"
                };
                self.stop_stdio(Some(&notification), Some(label));
                self.trace.push(if err == McpError::Timeout {
                    "timeout"
                } else {
                    "cancelled"
                });
                return Err(RpcFailure::Transport(err));
            }
            // A stdio server over its resident-memory bound is stopped and
            // refused with the existing resource-limit outcome (ADR 0229).
            let over_resident = self.stdio.as_ref().is_some_and(|state| {
                crate::resident_exceeded(state.child.id(), state.resident_memory_mb)
            });
            if over_resident {
                let _ = self.stop_stdio(None, None);
                self.trace.push("resource_limit_exceeded");
                return Err(RpcFailure::Transport(McpError::ResourceLimitExceeded));
            }
            let recv = self
                .stdio
                .as_ref()
                .map(|state| state.rx.recv_timeout(POLL_INTERVAL));
            let message = match recv {
                Some(Ok(message)) => message,
                Some(Err(RecvTimeoutError::Timeout)) => continue,
                Some(Err(RecvTimeoutError::Disconnected)) | None => {
                    return Err(self.stdio_closed_error());
                }
            };
            match message {
                StdioMessage::Closed => {
                    return Err(self.stdio_closed_error());
                }
                StdioMessage::Line(Err(_)) => {
                    return Err(RpcFailure::Transport(McpError::InvalidResponse));
                }
                StdioMessage::Line(Ok(line)) => {
                    if line.len() > MAX_MCP_MESSAGE_BYTES {
                        return Err(RpcFailure::Transport(McpError::Oversize));
                    }
                    let Ok(value) = serde_json::from_str::<Value>(&line) else {
                        return Err(RpcFailure::Transport(McpError::InvalidResponse));
                    };
                    if let Some(result) = response_for(&value, id)? {
                        return Ok(result);
                    }
                    ignored += 1;
                    if ignored > MAX_MCP_ITEMS {
                        return Err(RpcFailure::Transport(McpError::InvalidResponse));
                    }
                }
            }
        }
    }

    fn stdio_closed_error(&mut self) -> RpcFailure {
        // EOF can arrive just before the exit status is collectable; poll
        // briefly with a bounded sleep (same 100 ms bound as `stop_stdio`) so
        // a signal-terminated server is reported as over-limit rather than as
        // a plain transport close.
        let mut limit = false;
        if let Some(state) = self.stdio.as_mut() {
            for _ in 0..50 {
                match state.child.try_wait() {
                    Ok(Some(status)) => {
                        limit = crate::resource_limit_exit(&status);
                        break;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                    Err(_) => break,
                }
            }
        }
        if limit {
            self.trace.push("resource_limit_exceeded");
            RpcFailure::Transport(McpError::ResourceLimitExceeded)
        } else {
            RpcFailure::Transport(McpError::TransportUnavailable)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn exchange_http(
        &mut self,
        endpoint: &EndpointIdentity,
        id: &str,
        method: &str,
        params: &Value,
        message: &str,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Value, RpcFailure> {
        let target = endpoint.broker_target();
        let mut headers: Vec<(String, String)> = vec![
            ("Host".into(), endpoint.host.clone()),
            ("Content-Type".into(), "application/json".into()),
            (
                "Accept".into(),
                "application/json, text/event-stream".into(),
            ),
            ("MCP-Protocol-Version".into(), self.version.clone()),
            ("Mcp-Method".into(), method.to_string()),
            ("Connection".into(), "close".into()),
        ];
        let call_name = match method {
            "tools/call" => params
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string),
            "resources/read" => params
                .get("uri")
                .and_then(Value::as_str)
                .map(str::to_string),
            "prompts/get" => params
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string),
            _ => None,
        };
        if let Some(name) = call_name {
            if name.is_empty() || name.len() > 256 || name.bytes().any(|b| b.is_ascii_control()) {
                return Err(RpcFailure::Transport(McpError::SchemaRejected));
            }
            headers.push(("Mcp-Name".into(), name));
        }
        if !self.http_connected {
            self.http_connected = true;
            self.trace.push("http_request");
        }
        let cancelled_dyn: &dyn Fn() -> bool = cancelled;
        let reply = {
            let Some(post) = self.http_post.as_mut() else {
                return Err(RpcFailure::Transport(McpError::TransportUnavailable));
            };
            let mut control = IoControl {
                deadline,
                clock,
                cancelled: cancelled_dyn,
            };
            post(
                endpoint,
                &target,
                &headers,
                message.as_bytes(),
                &mut control,
            )
        };
        let reply = match reply {
            Ok(reply) => reply,
            Err(err) => {
                match err {
                    McpError::Timeout => self.trace.push("timeout"),
                    McpError::Cancelled => self.trace.push("cancelled"),
                    _ => {}
                }
                return Err(RpcFailure::Transport(err));
            }
        };
        parse_http_reply(&reply, id)
    }

    pub fn connect_and_discover(
        &mut self,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<DiscoverySummary, McpError> {
        if let Some(negotiated) = &self.negotiated {
            return Ok(DiscoverySummary {
                server_id: self.spec.server_id.clone(),
                version: negotiated.version.clone(),
                capabilities: negotiated.capabilities,
                server_info_present: negotiated.server_info_present,
            });
        }
        self.trace.push("discover_request");
        let result = match self.exchange("server/discover", json!({}), deadline, clock, cancelled) {
            Ok(value) => value,
            Err(RpcFailure::Transport(err)) => return Err(err),
            Err(RpcFailure::Version { supported }) => {
                self.trace.push("discover_version_error");
                let mutual = supported
                    .iter()
                    .find(|version| MCP_SUPPORTED_VERSIONS.contains(&version.as_str()))
                    .cloned();
                match mutual {
                    Some(version) if version == self.version => {
                        match self.exchange(
                            "server/discover",
                            json!({}),
                            deadline,
                            clock,
                            cancelled,
                        ) {
                            Ok(value) => value,
                            Err(RpcFailure::Transport(err)) => return Err(err),
                            Err(_) => {
                                self.trace.push("version_unsupported");
                                return Err(McpError::VersionUnsupported);
                            }
                        }
                    }
                    _ => {
                        self.trace.push("version_unsupported");
                        return Err(McpError::VersionUnsupported);
                    }
                }
            }
            Err(RpcFailure::Other) => return Err(McpError::InvalidResponse),
        };
        let Some(object) = result.as_object() else {
            return Err(McpError::SchemaRejected);
        };
        match object.get("resultType") {
            None => {}
            Some(Value::String(kind)) if kind == "complete" => {}
            _ => return Err(McpError::SchemaRejected),
        }
        let Some(versions) = object.get("supportedVersions").and_then(Value::as_array) else {
            return Err(McpError::SchemaRejected);
        };
        if versions.is_empty()
            || versions.len() > 8
            || !versions
                .iter()
                .all(|value| value.as_str().is_some_and(valid_version))
        {
            return Err(McpError::SchemaRejected);
        }
        if !versions
            .iter()
            .any(|value| value.as_str() == Some(self.version.as_str()))
        {
            self.trace.push("version_unsupported");
            return Err(McpError::VersionUnsupported);
        }
        let capabilities =
            parse_capabilities(object.get("capabilities").ok_or(McpError::SchemaRejected)?)?;
        let server_info_present = object
            .get("_meta")
            .and_then(|meta| meta.get("io.modelcontextprotocol/serverInfo"))
            .is_some();
        self.trace.push("discover_ok");
        self.negotiated = Some(Negotiated {
            version: self.version.clone(),
            capabilities,
            server_info_present,
        });
        Ok(DiscoverySummary {
            server_id: self.spec.server_id.clone(),
            version: self.version.clone(),
            capabilities,
            server_info_present,
        })
    }

    pub fn discover_features(
        &mut self,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Discovery, McpError> {
        let capabilities = self
            .negotiated
            .as_ref()
            .map(|negotiated| negotiated.capabilities)
            .ok_or(McpError::InvalidResponse)?;
        let mut discovery = Discovery::default();
        let mut pages = 0usize;
        if capabilities.tools {
            let (tools, used) = self.list_tools(deadline, clock, cancelled)?;
            discovery.tools = tools;
            pages += used;
        }
        if capabilities.resources {
            let (resources, used) = self.list_resources(deadline, clock, cancelled)?;
            discovery.resources = resources;
            pages += used;
        }
        if capabilities.prompts {
            let (prompts, used) = self.list_prompts(deadline, clock, cancelled)?;
            discovery.prompts = prompts;
            pages += used;
        }
        discovery.pages = pages;
        self.trace.push("features_discovered");
        Ok(discovery)
    }

    fn list_tools(
        &mut self,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<(Vec<ToolInfo>, usize), McpError> {
        let mut cursor: Option<String> = None;
        let mut seen_cursors: Vec<String> = Vec::new();
        let mut tools = Vec::new();
        let mut schemas = BTreeMap::new();
        let mut pages = 0usize;
        loop {
            if pages >= MAX_MCP_PAGES {
                return Err(McpError::SchemaRejected);
            }
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            self.trace.push("tools_list");
            let result = self
                .exchange("tools/list", params, deadline, clock, cancelled)
                .map_err(rpc_to_mcp)?;
            pages += 1;
            let object = complete_object(&result)?;
            let Some(list) = object.get("tools").and_then(Value::as_array) else {
                return Err(McpError::SchemaRejected);
            };
            if tools.len() + list.len() > MAX_MCP_ITEMS {
                return Err(McpError::SchemaRejected);
            }
            for item in list {
                let tool = parse_tool(item)?;
                if schemas.contains_key(&tool.name) {
                    return Err(McpError::SchemaRejected);
                }
                schemas.insert(tool.name.clone(), tool.input_schema.clone());
                tools.push(tool);
            }
            match parse_next_cursor(object)? {
                Some(next) => {
                    if seen_cursors.contains(&next) || cursor.as_deref() == Some(next.as_str()) {
                        return Err(McpError::SchemaRejected);
                    }
                    seen_cursors.push(next.clone());
                    cursor = Some(next);
                }
                None => break,
            }
        }
        self.known_tools = schemas;
        Ok((tools, pages))
    }

    fn list_resources(
        &mut self,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<(Vec<ResourceInfo>, usize), McpError> {
        let mut cursor: Option<String> = None;
        let mut seen_cursors: Vec<String> = Vec::new();
        let mut resources = Vec::new();
        let mut pages = 0usize;
        loop {
            if pages >= MAX_MCP_PAGES {
                return Err(McpError::SchemaRejected);
            }
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            self.trace.push("resources_list");
            let result = self
                .exchange("resources/list", params, deadline, clock, cancelled)
                .map_err(rpc_to_mcp)?;
            pages += 1;
            let object = complete_object(&result)?;
            let Some(list) = object.get("resources").and_then(Value::as_array) else {
                return Err(McpError::SchemaRejected);
            };
            if resources.len() + list.len() > MAX_MCP_ITEMS {
                return Err(McpError::SchemaRejected);
            }
            for item in list {
                resources.push(parse_resource(item)?);
            }
            match parse_next_cursor(object)? {
                Some(next) => {
                    if seen_cursors.contains(&next) || cursor.as_deref() == Some(next.as_str()) {
                        return Err(McpError::SchemaRejected);
                    }
                    seen_cursors.push(next.clone());
                    cursor = Some(next);
                }
                None => break,
            }
        }
        Ok((resources, pages))
    }

    fn list_prompts(
        &mut self,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<(Vec<PromptInfo>, usize), McpError> {
        let mut cursor: Option<String> = None;
        let mut seen_cursors: Vec<String> = Vec::new();
        let mut prompts = Vec::new();
        let mut pages = 0usize;
        loop {
            if pages >= MAX_MCP_PAGES {
                return Err(McpError::SchemaRejected);
            }
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            self.trace.push("prompts_list");
            let result = self
                .exchange("prompts/list", params, deadline, clock, cancelled)
                .map_err(rpc_to_mcp)?;
            pages += 1;
            let object = complete_object(&result)?;
            let Some(list) = object.get("prompts").and_then(Value::as_array) else {
                return Err(McpError::SchemaRejected);
            };
            if prompts.len() + list.len() > MAX_MCP_ITEMS {
                return Err(McpError::SchemaRejected);
            }
            for item in list {
                prompts.push(parse_prompt(item)?);
            }
            match parse_next_cursor(object)? {
                Some(next) => {
                    if seen_cursors.contains(&next) || cursor.as_deref() == Some(next.as_str()) {
                        return Err(McpError::SchemaRejected);
                    }
                    seen_cursors.push(next.clone());
                    cursor = Some(next);
                }
                None => break,
            }
        }
        Ok((prompts, pages))
    }

    pub fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
        deadline: Option<i64>,
        clock: Option<&dyn Clock>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<ToolCallResult, McpError> {
        let schema = self
            .known_tools
            .get(name)
            .cloned()
            .ok_or(McpError::UnknownTool)?;
        validate_arguments(&schema, &arguments)?;
        self.trace.push("tool_call");
        let result = self
            .exchange(
                "tools/call",
                json!({"name": name, "arguments": arguments}),
                deadline,
                clock,
                cancelled,
            )
            .map_err(rpc_to_mcp)?;
        let object = complete_object(&result)?;
        let is_error = match object.get("isError") {
            None => false,
            Some(Value::Bool(value)) => *value,
            _ => return Err(McpError::SchemaRejected),
        };
        let Some(content) = object.get("content").and_then(Value::as_array) else {
            return Err(McpError::SchemaRejected);
        };
        if content.len() > MAX_MCP_ITEMS {
            return Err(McpError::SchemaRejected);
        }
        let mut text = String::new();
        for item in content {
            let Some(item) = item.as_object() else {
                return Err(McpError::SchemaRejected);
            };
            match item.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let Some(part) = item.get("text").and_then(Value::as_str) else {
                        return Err(McpError::SchemaRejected);
                    };
                    if text.len() + part.len() > MAX_TOOL_TEXT_BYTES {
                        return Err(McpError::Oversize);
                    }
                    text.push_str(part);
                }
                _ => return Err(McpError::SchemaRejected),
            }
        }
        Ok(ToolCallResult { text, is_error })
    }

    pub fn shutdown(&mut self) -> ShutdownReport {
        self.stop_stdio(None, None)
    }

    fn stop_stdio(
        &mut self,
        notification: Option<&str>,
        notification_label: Option<&'static str>,
    ) -> ShutdownReport {
        let mut report = ShutdownReport::default();
        let mut stopped_label: Option<&'static str> = None;
        if let Some(state) = self.stdio.as_mut() {
            if let Some(text) = notification
                && let Some(stdin) = state.stdin.as_mut()
                && writeln!(stdin, "{text}")
                    .and_then(|_| stdin.flush())
                    .is_ok()
            {
                report.cancel_notification_sent = true;
            }
            state.stdin.take();
            let mut exited = false;
            for _ in 0..50 {
                match state.child.try_wait() {
                    Ok(Some(_)) => {
                        exited = true;
                        break;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                    Err(_) => break,
                }
            }
            if exited {
                report.stopped = true;
                stopped_label = Some("stdio_exited");
            } else {
                let _ = state.child.kill();
                report.stopped = state.child.wait().is_ok();
                report.killed = true;
                stopped_label = Some("stdio_killed");
            }
            if let Some(handle) = state.reader.take() {
                let _ = handle.join();
            }
        }
        if report.cancel_notification_sent
            && let Some(label) = notification_label
        {
            self.trace.push(label);
        }
        if let Some(label) = stopped_label {
            self.trace.push(label);
        }
        report
    }
}

impl Drop for McpClient<'_> {
    fn drop(&mut self) {
        if let Some(state) = self.stdio.as_mut() {
            state.stdin.take();
            if !matches!(state.child.try_wait(), Ok(Some(_))) {
                let _ = state.child.kill();
                let _ = state.child.wait();
            }
            if let Some(handle) = state.reader.take() {
                let _ = handle.join();
            }
        }
    }
}
