//! Worker-node side of pairing (`worker ...`, ADR 0173, ADR 0175). The node
//! can only report its status; it executes nothing.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use impkeeper_security::enrollment::is_https_origin;
use impkeeper_security::worker_client::{WorkerServer, pinned_post, server_fingerprint};
use impkeeper_security::worker_store::{
    normalize_pairing_code, valid_worker_kind, valid_worker_name,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_STATE_BYTES: u64 = 4096;

#[derive(Debug, Args)]
pub struct WorkerArgs {
    #[command(subcommand)]
    pub command: WorkerCommand,
}

#[derive(Debug, Subcommand)]
pub enum WorkerCommand {
    /// Pair this machine with a server using the code shown there.
    Pair(WorkerPairArgs),
    /// Report this node's status to the paired server.
    Status(WorkerStatusArgs),
}

#[derive(Debug, Args)]
pub struct WorkerPairArgs {
    /// HTTPS origin of the server, for example `https://192.168.1.20:8443`.
    #[arg(long)]
    pub url: String,
    /// Name the owner sees when confirming (1..=64 printable ASCII).
    #[arg(long)]
    pub name: String,
    /// Kind of node, one word (1..=32 letters, digits, `_` or `-`).
    #[arg(long = "type")]
    pub kind: String,
    /// New file that keeps the credential and the pinned certificate (0600).
    #[arg(long)]
    pub state: PathBuf,
}

#[derive(Debug, Args)]
pub struct WorkerStatusArgs {
    #[arg(long)]
    pub state: PathBuf,
    #[arg(long, value_enum)]
    pub status: NodeStatus,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum NodeStatus {
    Idle,
    Busy,
    Error,
}

impl NodeStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Busy => "busy",
            Self::Error => "error",
        }
    }
}

#[derive(Serialize, Deserialize)]
struct State {
    url: String,
    certificate_sha256: String,
    worker_id: String,
    credential: String,
}

fn server(url: &str) -> Result<WorkerServer, Box<dyn std::error::Error>> {
    let invalid = || "invalid worker input: url";
    if !is_https_origin(url) {
        return Err(invalid().into());
    }
    let authority = url.strip_prefix("https://").ok_or_else(invalid)?;
    let (host, port) = match authority.strip_prefix('[') {
        Some(rest) => {
            let (host, after) = rest.split_once(']').ok_or_else(invalid)?;
            (host, after.strip_prefix(':'))
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    Ok(WorkerServer {
        host: host.to_string(),
        port: port.map_or(Ok(443), str::parse).map_err(|_| invalid())?,
        authority: authority.to_string(),
    })
}

fn ask(prompt: &str) -> Result<String, Box<dyn std::error::Error>> {
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().take(256).read_line(&mut line)?;
    println!();
    Ok(line.trim().to_string())
}

fn refusal(status: u16) -> &'static str {
    match status {
        401 => "refused: wrong, used or expired code, or unknown or revoked worker",
        403 => "worker is not confirmed yet, or the server refused this host name",
        429 => "too many failed attempts; wait and try again",
        _ => "server refused the request",
    }
}

/// The new state file, removed again unless pairing completes.
struct StateFile<'a> {
    file: File,
    path: &'a Path,
    keep: bool,
}

impl<'a> StateFile<'a> {
    fn create(path: &'a Path) -> Option<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .ok()?;
        Some(Self {
            file,
            path,
            keep: false,
        })
    }
}

impl Drop for StateFile<'_> {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(self.path);
        }
    }
}

fn pair(args: &WorkerPairArgs) -> Result<(), Box<dyn std::error::Error>> {
    let target = server(&args.url)?;
    if !valid_worker_name(&args.name) {
        return Err("invalid worker input: name".into());
    }
    if !valid_worker_kind(&args.kind) {
        return Err("invalid worker input: type".into());
    }
    let state_error = "invalid worker input: state (must be a new file in a writable directory)";
    if std::fs::symlink_metadata(&args.state).is_ok() {
        return Err(state_error.into());
    }

    let fingerprint = server_fingerprint(&target)?;
    println!("Server certificate SHA-256: {fingerprint}");
    if ask("Type yes if the server shows the same fingerprint: ")? != "yes" {
        return Err("fingerprint not confirmed; nothing was sent".into());
    }
    let code = normalize_pairing_code(&ask("Pairing code: ")?)
        .ok_or("invalid worker input: pairing code")?;
    let body = serde_json::to_vec(&json!({ "name": args.name, "type": args.kind }))?;
    // Before the code is spent: a place for the credential must exist.
    let mut state_file = StateFile::create(&args.state).ok_or(state_error)?;
    let (status, body) = pinned_post(
        &target,
        &fingerprint,
        "/api/v1/worker/pair",
        &[("X-Pairing-Code", &code)],
        &body,
    )?;
    if status != 200 {
        return Err(refusal(status).into());
    }
    let answer: Value = serde_json::from_slice(&body)?;
    let field = |name: &str| {
        answer[name]
            .as_str()
            .filter(|text| text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            .map(str::to_string)
            .ok_or("unexpected server response")
    };
    let state = State {
        url: args.url.clone(),
        certificate_sha256: fingerprint,
        worker_id: field("worker_id")?,
        credential: field("credential")?,
    };
    state_file.file.write_all(&serde_json::to_vec(&state)?)?;
    state_file.keep = true;
    println!(
        "Paired as {id}. On the server, confirm it: impkeeper pair confirm --worker {id}",
        id = state.worker_id
    );
    Ok(())
}

fn read_state(path: &Path) -> Option<State> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    // The credential must be readable by the owner only.
    if !metadata.is_file() || metadata.permissions().mode() & 0o077 != 0 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_STATE_BYTES).read_to_end(&mut bytes).ok()?;
    let state: State = serde_json::from_slice(&bytes).ok()?;
    state
        .credential
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        .then_some(state)
}

fn status(args: &WorkerStatusArgs) -> Result<(), Box<dyn std::error::Error>> {
    let state = read_state(&args.state)
        .ok_or("invalid worker input: state (must be a mode-0600 state file)")?;
    let body = serde_json::to_vec(&json!({ "status": args.status.as_str() }))?;
    let (code, _) = pinned_post(
        &server(&state.url)?,
        &state.certificate_sha256,
        "/api/v1/worker/status",
        &[("Authorization", &format!("Bearer {}", state.credential))],
        &body,
    )?;
    if code != 200 {
        return Err(refusal(code).into());
    }
    println!(
        "{}",
        json!({ "worker_id": state.worker_id, "recorded": args.status.as_str() })
    );
    Ok(())
}

pub fn run(args: &WorkerArgs) -> Result<(), Box<dyn std::error::Error>> {
    match &args.command {
        WorkerCommand::Pair(args) => pair(args),
        WorkerCommand::Status(args) => status(args),
    }
}
