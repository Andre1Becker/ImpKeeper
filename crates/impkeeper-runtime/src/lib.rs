//! Bounded, read-only report runs over WP03 normalized provider events.
//! No transport, filesystem path selection or credential access is granted here.

pub mod browser;
pub mod dryrun;
pub mod handoff;
pub mod mcp;
pub mod pool;
pub mod shell;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use impkeeper_core::clock::Clock;
use impkeeper_providers::contract::{
    ErrorKind, MAX_TEXT_BYTES, Message, MessageToolCall, NormalizedEvent, ProviderRequest,
    ResponseFormat, Role, ToolSpec,
};
use impkeeper_security::approvals::{ApprovalError, ApprovalOutcome, ApprovalScope, ApprovalStore};
use impkeeper_security::policy::{Decision, PolicyEngine, PolicyRequest, Profile, RiskTier};
use serde::{Deserialize, Serialize};
use serde_json::json;

const TOOL: &str = "read_test_report";
/// Name of the additive bounded repository-confined read tool (FT-01).
pub const READ_REPOSITORY_FILE_TOOL: &str = "read_repository_file";
/// Maximum bytes of one bounded repository-confined read.
pub const MAX_REPOSITORY_READ_BYTES: usize = 4096;
/// Largest repository file readable through bounded byte ranges.
pub const MAX_REPOSITORY_FILE_BYTES: u64 = 262_144;
/// Maximum length in bytes of one requested relative repository path.
pub const MAX_REPOSITORY_PATH_CHARS: usize = 160;
/// Fixed maximum number of repository read calls dispatched in one attempt.
pub const MAX_REPOSITORY_READ_CALLS: usize = 4;
/// Maximum tool dispatches and continuation provider turns of one fresh
/// runner exchange (`run_tool_turn_loop`).
const MAX_TOOL_TURNS: usize = 1;
/// Fixed refusal label for a tool call beyond the loop bound.
pub const TOOL_TURN_LIMIT: &str = "tool_turn_limit";
/// Fixed refusal of a multi-read loop turn whose accumulated reported usage
/// reached the fixed token or cost budget before any read or dispatch.
pub const TOOL_LOOP_BUDGET: &str = "tool_loop_budget";
/// Fixed refusal of a multi-read loop model turn that carries more than one
/// tool call. The single-call `run_report`/`run_tool_turn_loop` keep their
/// `InvalidStream` refusal of a second tool call in one turn.
pub const PARALLEL_TOOL_CALLS: &str = "parallel_tool_calls";
/// Fixed refusal of a `read_test_report` call after a repository read of the
/// same multi-read attempt was dispatched.
pub const REPORT_AFTER_READ: &str = "report_after_read";
/// Fixed fallback refusal when even empty repository content cannot fit the
/// model-facing tool result bound.
pub const TOOL_RESULT_TOO_LARGE: &str = "tool_result_too_large";
/// Fixed per-attempt token budget of the multi-read loop (sum of reported
/// provider token usage; unreported usage counts zero).
pub const MAX_TOOL_LOOP_TOKENS: u64 = impkeeper_core::TOOL_LOOP_TOKEN_BUDGET;
/// Fixed per-attempt cost budget of the multi-read loop in micro-units of the
/// provider-reported cost estimate (unreported cost counts zero).
pub const MAX_TOOL_LOOP_COST_MICROS: u64 = impkeeper_core::TOOL_LOOP_COST_BUDGET_MICROS;
/// Largest assistant text per model turn.
pub const MAX_MODEL_TEXT_BYTES: usize = 4096;
/// Largest model-facing tool result text of one repository read.
pub const MAX_TOOL_RESULT_BYTES: usize = 8192;
/// Fixed refusal labels of the repository-confined read tool.
pub const READ_PATH_INVALID: &str = "read_path_invalid";
pub const READ_PATH_OUTSIDE_ROOT: &str = "read_path_outside_root";
pub const READ_FILE_MISSING: &str = "read_file_missing";
pub const READ_FILE_UNAVAILABLE: &str = "read_file_unavailable";
pub const READ_NOT_A_FILE: &str = "read_not_a_file";
pub const READ_FILE_TOO_LARGE: &str = "read_file_too_large";
pub const READ_FILE_BINARY: &str = "read_file_binary";
/// Fixed refusal label of a byte range that is out of bounds, too long or
/// would split a UTF-8 character.
pub const READ_RANGE_INVALID: &str = "read_range_invalid";
/// Name of the additive reversible multi-file patch tool (FT-04a).
pub const APPLY_REPOSITORY_PATCH_TOOL: &str = "apply_repository_patch";
/// Fixed bounds of one multi-file patch request (FT-04a).
pub const MAX_PATCH_FILES: usize = 8;
pub const MAX_PATCH_FILE_BYTES: usize = 65_536;
pub const MAX_PATCH_TOTAL_BYTES: usize = 131_072;
/// Largest bounded worktree diff returned in a patch result (FT-04a).
pub const MAX_WORKTREE_DIFF_BYTES: usize = 8192;
/// Fixed refusal labels of the patch tool (FT-04a).
pub const PATCH_INVALID: &str = "patch_invalid";
pub const PATCH_PATH_INVALID: &str = "patch_path_invalid";
pub const PATCH_PATH_OUTSIDE_ROOT: &str = "patch_path_outside_root";
pub const PATCH_FILE_MISSING: &str = "patch_file_missing";
pub const PATCH_NOT_A_FILE: &str = "patch_not_a_file";
pub const PATCH_PRECONDITION: &str = "patch_precondition";
pub const PATCH_TOO_LARGE: &str = "patch_too_large";
pub const PATCH_LIMIT: &str = "patch_limit";
/// Tool-call id of a continuation that replays a confirmed patch result.
pub const RESUMED_PATCH_TOOL_CALL_ID: &str = "synpatch01";
/// Name of the additive offline Cargo build/test tool (FT-04b).
pub const RUN_CARGO_COMMAND_TOOL: &str = "run_cargo_command";
/// Maximum Cargo commands dispatched per attempt (FT-04b).
pub const MAX_CARGO_COMMANDS: usize = 3;
/// Fixed refusal labels of the Cargo command tool before policy/gate.
pub const CARGO_INVALID: &str = "cargo_invalid";
pub const CARGO_LIMIT: &str = "cargo_limit";
pub const CARGO_MANIFEST_MISSING: &str = "cargo_manifest_missing";

/// Durable per-call ID of the 1-based Cargo command call `index` of one
/// attempt: `syntest01`, `syntest02`, ... Nine ASCII alphanumerics, the
/// strictest provider tool-call id format.
pub fn cargo_call_id(index: u32) -> String {
    format!("syntest{index:02}")
}
pub const MAX_REPORT_BYTES: usize = 4096;
/// Fixed refusal label for a worker that exceeded its CPU or address-space limit.
pub const RESOURCE_LIMIT_LABEL: &str = "resource_limit_exceeded";
/// Worker allocation-failure exit code reported by the sandboxed fixtures.
pub const RESOURCE_LIMIT_EXIT_CODE: i32 = 125;
/// Host default address space (`RLIMIT_AS`) in MiB for a worker without a
/// manifest or job limit, matching the extension manifest maximum.
pub const DEFAULT_WORKER_ADDRESS_SPACE_MB: u32 = 8192;
/// Host default CPU limit (`RLIMIT_CPU`) in seconds for a worker without a
/// manifest or job limit, matching the extension manifest host cap.
pub const DEFAULT_WORKER_CPU_SECONDS: u32 = 60;
/// Host default resident memory (RSS) limit in MiB for a supervised worker
/// whose limit is omitted or declared zero (ADR 0229).
pub const DEFAULT_WORKER_RESIDENT_MEMORY_MB: u32 = 4096;
/// Upper bound on the cited source file the sandboxed report worker reads to
/// verify a citation (runner contract 6).
pub const MAX_SOURCE_BYTES: usize = 262_144;
/// Bound on the structural events of one turn (tool calls, usage, terminal).
/// Text and reasoning fragments are bounded by their bytes instead, because a
/// provider decides how finely it splits its stream.
const MAX_EVENTS_PER_TURN: usize = 64;
/// Tool-call id of a continuation that replays a retained report without the
/// original provider call. Nine ASCII alphanumerics, the strictest id format
/// of the supported providers.
const RESUMED_TOOL_CALL_ID: &str = "synread01";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    ToolDenied,
    ReportUnavailable,
    InvalidStream,
    MissingEvidence,
    CitationMismatch,
    Cancelled,
    Waiting,
    ProviderFailed,
    ToolTimeout,
    /// The report was read but the optional post-read hook or pre-continuation
    /// gate failed closed.
    HookFailed,
}

#[derive(Debug, Serialize)]
pub struct RunResult {
    pub outcome: Outcome,
    pub answer: Option<String>,
    pub events: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_error: Option<ErrorKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denial_reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait_reason: Option<&'static str>,
    /// Process-worker lifecycle observed by the supervisor; `None` for the
    /// in-process fixture job whose caller owns its lifecycle flags.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_stopped: Option<bool>,
}

/// Process-isolated worker job. The parent clears the environment, closes
/// stderr, bounds stdout to `MAX_REPORT_BYTES` after the `started` handshake
/// line and kills the child on deadline or cancellation.
pub struct ProcessSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Worker working directory; the fixture sets the project root.
    pub current_dir: Option<PathBuf>,
    /// Optional kernel CPU/address-space and resident-memory limit override;
    /// omitted or zero fields select the host defaults (`60` CPU seconds,
    /// `8192` MiB address space, `4096` MiB resident memory).
    pub limits: Option<WorkerLimits>,
    /// Fixture hook invoked once immediately after spawning, before waiting for
    /// the `started` handshake.
    pub on_spawned: Option<Box<dyn FnMut() + Send>>,
    /// Fixture hook invoked once after the `started` handshake and before the
    /// supervisor re-checks cancellation and the deadline.
    pub on_started: Option<Box<dyn FnMut() + Send>>,
}

/// The single tool job runs either on a named task thread or as an isolated
/// child process.
pub enum ToolJob {
    InProcess(Box<dyn FnOnce(ToolContext) -> Option<Vec<u8>> + Send + 'static>),
    Process(ProcessSpec),
}

/// Revalidation binding for an approval-bound tool dispatch.
pub struct ApprovalCheck<'a> {
    pub store: &'a ApprovalStore,
    pub approval_id: &'a str,
    pub presented_scope: &'a ApprovalScope,
}

/// Result of the runtime-held credential boundary. The runtime never reads a
/// credential value; the fixture caller resolves references through WP02.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialGate {
    Allowed,
    Denied(&'static str),
    WaitingLocked,
}

/// Optional fail-closed hook invoked once after the report is read and parsed
/// as a citation and before the continuation provider turn.
pub type ReportReadHook<'a> = Box<dyn FnMut(&Citation) -> Result<(), &'static str> + 'a>;

/// Optional fail-closed gate invoked once after the report-read hook and
/// before the continuation provider turn.
pub type ContinuationGate<'a> = Box<dyn FnMut() -> Result<(), &'static str> + 'a>;

/// Result of one bounded repository-confined read: the validated relative
/// request path and at most `MAX_REPOSITORY_READ_BYTES` bytes of UTF-8 text.
/// `offset` and `truncated` serialize only when non-default, so a full read
/// keeps the exact `{"path","content"}` shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryRead {
    pub path: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub offset: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// One retained confirmed repository read under its durable per-call ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedRepositoryRead {
    pub call_id: String,
    pub read: RepositoryRead,
}

impl RepositoryRead {
    /// True when the retained path and content satisfy the fixed bounds.
    pub fn is_valid(&self) -> bool {
        valid_repository_path(&self.path)
            && self.content.len() <= MAX_REPOSITORY_READ_BYTES
            && !self.content.as_bytes().contains(&0)
    }
}

/// Optional fail-closed hook invoked once after a repository-confined read
/// and before its continuation provider turn (`run_tool_turn_loop`).
pub type RepositoryReadHook<'a> = Box<dyn FnMut(&RepositoryRead) -> Result<(), &'static str> + 'a>;

/// Operation of one file in a multi-file repository patch (FT-04a).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspacePatchKind {
    Create,
    Replace,
    Delete,
}

impl WorkspacePatchKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Replace => "replace",
            Self::Delete => "delete",
        }
    }
}

/// One validated file change of a multi-file patch request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePatchFile {
    pub path: String,
    pub kind: WorkspacePatchKind,
    pub content: Option<String>,
}

/// One applied file change of a confirmed patch (metadata only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryPatchChange {
    pub path: String,
    pub kind: WorkspacePatchKind,
    pub change_id: String,
}

/// Bounded result of one applied multi-file patch: applied change metadata and
/// the bounded worktree diff text with its honest truncation flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryPatchOutcome {
    pub changes: Vec<RepositoryPatchChange>,
    pub diff: String,
    pub truncated: bool,
}

impl RepositoryPatchOutcome {
    /// True when the retained changes and bounded diff satisfy the fixed
    /// bounds of a replayable patch receipt.
    pub fn is_valid(&self) -> bool {
        !self.changes.is_empty()
            && self.changes.len() <= MAX_PATCH_FILES
            && self.diff.len() <= MAX_WORKTREE_DIFF_BYTES
            && !self.diff.as_bytes().contains(&0)
            && self.changes.iter().all(|change| {
                valid_repository_path(&change.path)
                    && !change.change_id.is_empty()
                    && change.change_id.len() <= 64
                    && change
                        .change_id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))
            })
    }
}

pub type PatchPrecheckHook<'a> =
    Box<dyn FnMut(&[WorkspacePatchFile]) -> Result<(), &'static str> + 'a>;
pub type PatchGateHook<'a> = Box<dyn FnMut() -> Result<(), &'static str> + 'a>;
pub type PatchApplyHook<'a> =
    Box<dyn FnMut(&[WorkspacePatchFile]) -> Result<RepositoryPatchOutcome, &'static str> + 'a>;
/// Dispatch-gate hook of one Cargo command call: mode (`build`/`test`), 1-based
/// call index and durable call id. Returning `Err(label)` denies dispatch.
pub type CargoGateHook<'a> =
    Box<dyn FnMut(&'static str, u32, &str) -> Result<(), &'static str> + 'a>;
/// Run hook of one Cargo command call: returns the verified bounded outcome or
/// a fixed refusal label.
pub type CargoRunHook<'a> =
    Box<dyn FnMut(&'static str, u32, &str) -> Result<CargoCommandOutcome, &'static str> + 'a>;

/// Bounded result of one offline Cargo build/test command (FT-04b).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoCommandOutcome {
    pub command: String,
    pub status: String,
    pub compiled: bool,
    pub passed: bool,
    pub exit_code: i64,
    pub diagnostics: String,
    pub diagnostics_bytes: u64,
    pub diagnostics_truncated: bool,
}

impl CargoCommandOutcome {
    /// True when the retained outcome satisfies the fixed status, consistency
    /// and diagnostics bounds of a replayable cargo receipt.
    pub fn is_valid(&self) -> bool {
        if !matches!(self.command.as_str(), "build" | "test") {
            return false;
        }
        let status_ok = match self.status.as_str() {
            "passed" => self.compiled && self.passed && self.exit_code == 0,
            "compile_failed" => !self.compiled && !self.passed && self.exit_code != 0,
            "test_failed" => {
                self.command == "test" && self.compiled && !self.passed && self.exit_code != 0
            }
            _ => false,
        };
        if !status_ok {
            return false;
        }
        self.diagnostics.len() <= crate::shell::MAX_CARGO_DIAGNOSTICS_BYTES
            && self
                .diagnostics
                .bytes()
                .all(|byte| (0x20..=0x7e).contains(&byte) || byte == b'\n' || byte == b'\t')
            && self.diagnostics_bytes <= crate::shell::MAX_CARGO_OUTPUT_HARD_BYTES
            && self.diagnostics.len() as u64 <= self.diagnostics_bytes
            && self.diagnostics_truncated
                == ((self.diagnostics.len() as u64) < self.diagnostics_bytes)
    }
}

/// One confirmed Cargo command exchange retained for restart replay (FT-04b).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedCargoCommand {
    pub call_id: String,
    pub outcome: CargoCommandOutcome,
}

/// Host-supplied worktree tools of the runner patch loop (FT-04a/FT-04b): the
/// isolated worktree root, the read-only precheck before the dispatch gate,
/// the dispatch journal gate and the apply hook, plus the Cargo command gate
/// and run hooks.
pub struct WorktreeTools<'a> {
    pub root: &'a Path,
    pub patch_precheck: PatchPrecheckHook<'a>,
    pub patch_gate: PatchGateHook<'a>,
    pub patch_apply: PatchApplyHook<'a>,
    pub cargo_gate: CargoGateHook<'a>,
    pub cargo_run: CargoRunHook<'a>,
}

/// Dispatch-time controls. Isolation flags are fixture capabilities here; this
/// slice proves fail-closed policy wiring, not a filesystem sandbox.
#[derive(Default)]
pub struct DispatchControls<'a> {
    pub isolation_required: bool,
    pub isolation_satisfied: bool,
    pub approval: Option<ApprovalCheck<'a>>,
    pub credential: Option<Box<dyn FnMut() -> CredentialGate + 'a>>,
    /// Optional fail-closed gate invoked after policy, approval and credential
    /// checks and immediately before the single tool dispatch. Returning
    /// `Err(label)` denies dispatch with that fixed label and no tool I/O.
    pub dispatch_gate: Option<Box<dyn FnMut() -> Result<(), &'static str> + 'a>>,
    /// Optional hook invoked once after the report is read and parsed as a
    /// citation and before the continuation provider turn. Returning
    /// `Err(label)` fails closed with that fixed label, runs no continuation
    /// turn and writes nothing further.
    pub report_read: Option<ReportReadHook<'a>>,
    /// Optional fail-closed gate invoked once after the report-read hook and
    /// before the continuation provider turn. Returning `Err(label)` ends the
    /// run as `HookFailed` with that fixed label and runs no continuation
    /// provider turn.
    pub continuation_gate: Option<ContinuationGate<'a>>,
    /// Absolute unix-second deadline for the single tool dispatch.
    pub deadline: Option<i64>,
    pub clock: Option<&'a dyn Clock>,
    /// Remaining provider-reported token budget of this attempt carried by the
    /// trusted host (`None` = unlimited). `Some(0)` is over budget: every tool
    /// policy evaluation receives `budget_exhausted = true` and refuses
    /// `budget_exhausted` before any read, spawn, gate or journal row.
    pub budget_remaining: Option<u64>,
}

struct CancelState {
    cancelled: bool,
}

/// Worker-side handle for start notification and cooperative cancellation.
/// A blocked fixture worker waits in `wait_for_cancel` and is woken when the
/// runtime deadline expires or cancellation is observed at dispatch.
#[derive(Clone)]
pub struct ToolContext {
    state: Arc<(Mutex<CancelState>, Condvar)>,
    started_tx: mpsc::Sender<()>,
    started: Arc<AtomicBool>,
}

impl ToolContext {
    pub fn started(&self) {
        if !self.started.swap(true, Ordering::SeqCst) {
            let _ = self.started_tx.send(());
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.0.lock().expect("tool cancel lock").cancelled
    }

    pub fn wait_for_cancel(&self) {
        let (lock, ready) = &*self.state;
        let mut guard = lock.lock().expect("tool cancel lock");
        while !guard.cancelled {
            guard = ready.wait(guard).expect("tool cancel wait");
        }
    }
}

struct CancelHandle(Arc<(Mutex<CancelState>, Condvar)>);

impl CancelHandle {
    fn cancel(&self) {
        let (lock, ready) = &*self.0;
        lock.lock().expect("tool cancel lock").cancelled = true;
        ready.notify_all();
    }
}

enum ToolRun {
    Ready(Vec<u8>),
    Unavailable,
    ResourceLimitExceeded,
    Cancelled,
    TimedOut,
}

enum ProcessExit {
    Success,
    ResourceLimit,
    Failure,
}

/// True when a limited worker ended from a resource signal or the fixture
/// allocation-failure exit code. `SIGKILL` is deliberately mapped fail-closed
/// (any kill of a limited worker is reported as a resource refusal; only
/// fixture workers and bounded OS kills reach here). The fixture exit code
/// `125` (`RESOURCE_LIMIT_EXIT_CODE`) is the documented allocation-failure
/// control for sandboxed fixture workers, never a production convention.
pub(crate) fn resource_limit_exit(status: &std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    matches!(status.signal(), Some(libc::SIGXCPU) | Some(libc::SIGKILL))
        || status.code() == Some(RESOURCE_LIMIT_EXIT_CODE)
}

pub(crate) fn deadline_expired(deadline: Option<i64>, clock: Option<&dyn Clock>) -> bool {
    match (deadline, clock) {
        (Some(deadline), Some(clock)) => clock.now_unix_seconds() >= deadline,
        (Some(_), None) => true, // fail closed when a deadline has no trusted clock
        (None, _) => false,
    }
}

fn execute_tool(
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
    cancelled: &impl Fn() -> bool,
    job: impl FnOnce(ToolContext) -> Option<Vec<u8>> + Send + 'static,
) -> ToolRun {
    if cancelled() {
        return ToolRun::Cancelled;
    }
    if deadline_expired(deadline, clock) {
        return ToolRun::TimedOut;
    }
    let state = Arc::new((Mutex::new(CancelState { cancelled: false }), Condvar::new()));
    let handle = CancelHandle(Arc::clone(&state));
    let (started_tx, started_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    let ctx = ToolContext {
        state: Arc::clone(&state),
        started_tx,
        started: Arc::new(AtomicBool::new(false)),
    };
    let spawned = std::thread::Builder::new()
        .name("impkeeper-tool".into())
        .spawn(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| job(ctx))).unwrap_or(None);
            let _ = result_tx.send(outcome);
        });
    if spawned.is_err() {
        return ToolRun::Unavailable;
    }
    if started_rx.recv().is_ok() {
        if cancelled() {
            handle.cancel();
            let _ = result_rx.recv();
            return ToolRun::Cancelled;
        }
        if deadline_expired(deadline, clock) {
            handle.cancel();
            let _ = result_rx.recv();
            return ToolRun::TimedOut;
        }
    }
    let outcome = result_rx.recv().ok().flatten();
    if cancelled() {
        return ToolRun::Cancelled;
    }
    match outcome {
        Some(bytes) => ToolRun::Ready(bytes),
        None => ToolRun::Unavailable,
    }
}

enum ProcessMessage {
    Started,
    Finished(Option<Vec<u8>>),
}

const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(5);
const MAX_HANDSHAKE_BYTES: u64 = 32;

fn wait_state(
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
    cancelled: &impl Fn() -> bool,
) -> Option<ToolRun> {
    if cancelled() {
        Some(ToolRun::Cancelled)
    } else if deadline_expired(deadline, clock) {
        Some(ToolRun::TimedOut)
    } else {
        None
    }
}

/// Resident set size (KiB) of a live process from `/proc/<pid>/status`
/// (`VmRSS`). Returns `None` when the process exited, was reaped, is a zombie
/// without `VmRSS` or the entry is unreadable, so a race with exit is never
/// classified as over its limit (ADR 0229).
pub(crate) fn resident_kb(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

/// True when a live process's resident memory is strictly above `limit_mb`.
/// A process without a readable sample is never over its limit.
pub(crate) fn resident_exceeded(pid: u32, limit_mb: u32) -> bool {
    resident_kb(pid).is_some_and(|kb| kb > u64::from(limit_mb) * 1024)
}

fn kill_and_reap(child: &mut Child) -> bool {
    let _ = child.kill();
    child.wait().is_ok()
}

fn recv_process(
    rx: &mpsc::Receiver<ProcessMessage>,
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
    cancelled: &impl Fn() -> bool,
    pid: u32,
    resident_memory_mb: u32,
) -> Result<ProcessMessage, ToolRun> {
    loop {
        if let Some(state) = wait_state(deadline, clock, cancelled) {
            return Err(state);
        }
        if resident_exceeded(pid, resident_memory_mb) {
            return Err(ToolRun::ResourceLimitExceeded);
        }
        match rx.recv_timeout(PROCESS_POLL_INTERVAL) {
            Ok(message) => return Ok(message),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Ok(ProcessMessage::Finished(None));
            }
        }
    }
}

fn wait_child_exit(
    child: &mut Child,
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
    cancelled: &impl Fn() -> bool,
    pid: u32,
    resident_memory_mb: u32,
) -> Result<ProcessExit, ToolRun> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(if status.success() {
                    ProcessExit::Success
                } else if resource_limit_exit(&status) {
                    ProcessExit::ResourceLimit
                } else {
                    ProcessExit::Failure
                });
            }
            Ok(None) => {
                if let Some(state) = wait_state(deadline, clock, cancelled) {
                    return Err(state);
                }
                if resident_exceeded(pid, resident_memory_mb) {
                    return Err(ToolRun::ResourceLimitExceeded);
                }
                std::thread::sleep(PROCESS_POLL_INTERVAL);
            }
            Err(_) => return Ok(ProcessExit::Failure),
        }
    }
}

/// Owns a live worker child from spawn until it has exited or been killed and
/// reaped. Any panic unwind (for example from a caller-supplied clock or
/// cancellation closure during supervision) kills and reaps the child and
/// joins the stdout reader, so no worker can escape the pool bound.
struct ProcessGuard {
    child: Child,
    reader: Option<std::thread::JoinHandle<()>>,
    armed: bool,
}

impl ProcessGuard {
    fn new(child: Child, reader: std::thread::JoinHandle<()>) -> Self {
        Self {
            child,
            reader: Some(reader),
            armed: true,
        }
    }

    fn kill_and_reap(&mut self) -> bool {
        self.armed = false;
        let stopped = kill_and_reap(&mut self.child);
        self.join_reader();
        stopped
    }

    fn mark_exited(&mut self) {
        self.armed = false;
        self.join_reader();
    }

    fn join_reader(&mut self) {
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        if self.armed {
            self.armed = false;
            let _ = kill_and_reap(&mut self.child);
        }
        self.join_reader();
    }
}

fn execute_process(
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
    cancelled: &impl Fn() -> bool,
    mut spec: ProcessSpec,
    limits: Option<WorkerLimits>,
) -> (ToolRun, bool, bool) {
    if cancelled() {
        return (ToolRun::Cancelled, false, false);
    }
    if deadline_expired(deadline, clock) {
        return (ToolRun::TimedOut, false, false);
    }
    let mut command = Command::new(&spec.program);
    command
        .args(&spec.args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = &spec.current_dir {
        command.current_dir(dir);
    }
    let limits = match limits {
        // An explicit raw limit (run_limited_process_worker) is applied as
        // given, so an impossible zero limit still prevents the start and a
        // zero resident limit refuses the worker at its first sample.
        Some(explicit) => explicit,
        None => spec
            .limits
            .map(WorkerLimits::normalized)
            .unwrap_or_else(WorkerLimits::host_default),
    };
    limits.apply_to(&mut command);
    let Ok(mut child) = command.spawn() else {
        return (ToolRun::Unavailable, false, false);
    };
    let Some(stdout) = child.stdout.take() else {
        let stopped = kill_and_reap(&mut child);
        return (ToolRun::Unavailable, false, stopped);
    };
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::Builder::new()
        .name("impkeeper-worker-stdout".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut header = Vec::new();
            let read = (&mut reader)
                .take(MAX_HANDSHAKE_BYTES)
                .read_until(b'\n', &mut header);
            let line = header.strip_suffix(b"\n").unwrap_or(&header);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let started = read.is_ok_and(|read| read > 0) && line == b"started";
            if !started || tx.send(ProcessMessage::Started).is_err() {
                let _ = tx.send(ProcessMessage::Finished(None));
                return;
            }
            let mut payload = Vec::new();
            let ok = reader
                .take((MAX_REPORT_BYTES + 1) as u64)
                .read_to_end(&mut payload)
                .is_ok();
            let payload = (ok && payload.len() <= MAX_REPORT_BYTES).then_some(payload);
            let _ = tx.send(ProcessMessage::Finished(payload));
        });
    let Ok(reader) = reader else {
        let stopped = kill_and_reap(&mut child);
        return (ToolRun::Unavailable, false, stopped);
    };
    let mut guard = ProcessGuard::new(child, reader);
    let pid = guard.child.id();
    let resident_memory_mb = limits.resident_memory_mb;
    if let Some(hook) = spec.on_spawned.as_mut()
        && let Err(payload) = catch_unwind(AssertUnwindSafe(hook))
    {
        let _ = guard.kill_and_reap();
        std::panic::resume_unwind(payload);
    }
    let started = match recv_process(&rx, deadline, clock, cancelled, pid, resident_memory_mb) {
        Ok(ProcessMessage::Started) => true,
        Ok(ProcessMessage::Finished(_)) => false,
        Err(state) => {
            let stopped = guard.kill_and_reap();
            return (state, false, stopped);
        }
    };
    if !started {
        let stopped = guard.kill_and_reap();
        return (ToolRun::Unavailable, false, stopped);
    }
    if let Some(hook) = spec.on_started.as_mut()
        && let Err(payload) = catch_unwind(AssertUnwindSafe(hook))
    {
        let _ = guard.kill_and_reap();
        std::panic::resume_unwind(payload);
    }
    if let Some(state) = wait_state(deadline, clock, cancelled) {
        let stopped = guard.kill_and_reap();
        return (state, true, stopped);
    }
    let message = match recv_process(&rx, deadline, clock, cancelled, pid, resident_memory_mb) {
        Ok(message) => message,
        Err(state) => {
            let stopped = guard.kill_and_reap();
            return (state, true, stopped);
        }
    };
    let (state, stopped) = match message {
        ProcessMessage::Finished(Some(bytes)) => {
            match wait_child_exit(
                &mut guard.child,
                deadline,
                clock,
                cancelled,
                pid,
                resident_memory_mb,
            ) {
                Ok(exit) => {
                    guard.mark_exited();
                    if cancelled() {
                        (ToolRun::Cancelled, true)
                    } else {
                        match exit {
                            ProcessExit::Success => (ToolRun::Ready(bytes), true),
                            ProcessExit::ResourceLimit => (ToolRun::ResourceLimitExceeded, true),
                            ProcessExit::Failure => (ToolRun::Unavailable, true),
                        }
                    }
                }
                Err(state) => (state, guard.kill_and_reap()),
            }
        }
        ProcessMessage::Finished(None) | ProcessMessage::Started => {
            (ToolRun::Unavailable, guard.kill_and_reap())
        }
    };
    (state, true, stopped)
}

/// Outcome of a supervised process worker run exposed to generic tool slices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerOutcome {
    Ready,
    Unavailable,
    /// The worker exceeded its CPU, address-space or resident-memory limit (or
    /// exited with the fixture allocation-failure code): fixed
    /// `resource_limit_exceeded` refusal.
    ResourceLimitExceeded,
    Cancelled,
    TimedOut,
}

pub struct WorkerProcessRun {
    pub outcome: WorkerOutcome,
    pub bytes: Option<Vec<u8>>,
    pub worker_started: bool,
    pub worker_stopped: bool,
}

/// Run a `ProcessSpec` worker with the same handshake, payload bound, deadline
/// and kill/reap supervision as the report fixture. The payload stays capped at
/// `MAX_REPORT_BYTES`.
pub fn run_process_worker(
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
    cancelled: &impl Fn() -> bool,
    spec: ProcessSpec,
) -> WorkerProcessRun {
    supervise_worker(deadline, clock, cancelled, spec, None)
}

/// Kernel limits and resident-memory bound for one worker process (ADR 0198,
/// ADR 0226, ADR 0229).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerLimits {
    /// `RLIMIT_AS` in MiB: address space, not resident memory.
    pub address_space_mb: u32,
    /// `RLIMIT_CPU` in seconds.
    pub cpu_seconds: u32,
    /// Resident memory (RSS) bound in MiB sampled by the supervisor and the
    /// stdio MCP client from `/proc/<pid>/status` at each 5 ms poll tick.
    pub resident_memory_mb: u32,
}

impl WorkerLimits {
    /// Host defaults for a worker without a manifest or job limit: 60 CPU
    /// seconds, 8192 MiB address space and 4096 MiB resident memory.
    pub const fn host_default() -> Self {
        Self {
            address_space_mb: DEFAULT_WORKER_ADDRESS_SPACE_MB,
            cpu_seconds: DEFAULT_WORKER_CPU_SECONDS,
            resident_memory_mb: DEFAULT_WORKER_RESIDENT_MEMORY_MB,
        }
    }

    /// A declared zero is never a zero kernel limit: each zero field selects
    /// its host default per ADR 0198/0226/0229.
    pub const fn normalized(self) -> Self {
        Self {
            address_space_mb: if self.address_space_mb == 0 {
                DEFAULT_WORKER_ADDRESS_SPACE_MB
            } else {
                self.address_space_mb
            },
            cpu_seconds: if self.cpu_seconds == 0 {
                DEFAULT_WORKER_CPU_SECONDS
            } else {
                self.cpu_seconds
            },
            resident_memory_mb: if self.resident_memory_mb == 0 {
                DEFAULT_WORKER_RESIDENT_MEMORY_MB
            } else {
                self.resident_memory_mb
            },
        }
    }

    /// Sets both limits in the child before `exec`. A failure fails the spawn,
    /// so a worker that cannot be constrained never runs.
    pub(crate) fn apply_to(self, command: &mut Command) {
        let memory = libc::rlim_t::from(self.address_space_mb) * 1024 * 1024;
        let cpu = libc::rlim_t::from(self.cpu_seconds);
        // SAFETY: the closure runs between fork and exec and calls only
        // async-signal-safe `getrlimit`/`setrlimit` on stack values.
        unsafe {
            command.pre_exec(move || {
                for (resource, wanted) in [(libc::RLIMIT_AS, memory), (libc::RLIMIT_CPU, cpu)] {
                    let mut limit = libc::rlimit {
                        rlim_cur: 0,
                        rlim_max: 0,
                    };
                    if libc::getrlimit(resource, &mut limit) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    // Never raise an already stricter hard limit.
                    limit.rlim_max = limit.rlim_max.min(wanted);
                    limit.rlim_cur = limit.rlim_max;
                    if libc::setrlimit(resource, &limit) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
    }
}

/// `run_process_worker` under kernel memory and CPU limits.
pub fn run_limited_process_worker(
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
    cancelled: &impl Fn() -> bool,
    spec: ProcessSpec,
    limits: WorkerLimits,
) -> WorkerProcessRun {
    supervise_worker(deadline, clock, cancelled, spec, Some(limits))
}

fn supervise_worker(
    deadline: Option<i64>,
    clock: Option<&dyn Clock>,
    cancelled: &impl Fn() -> bool,
    spec: ProcessSpec,
    limits: Option<WorkerLimits>,
) -> WorkerProcessRun {
    let (run, started, stopped) = execute_process(deadline, clock, cancelled, spec, limits);
    let (outcome, bytes) = match run {
        ToolRun::Ready(bytes) => (WorkerOutcome::Ready, Some(bytes)),
        ToolRun::Unavailable => (WorkerOutcome::Unavailable, None),
        ToolRun::ResourceLimitExceeded => (WorkerOutcome::ResourceLimitExceeded, None),
        ToolRun::Cancelled => (WorkerOutcome::Cancelled, None),
        ToolRun::TimedOut => (WorkerOutcome::TimedOut, None),
    };
    WorkerProcessRun {
        outcome,
        bytes,
        worker_started: started,
        worker_stopped: stopped,
    }
}

pub(crate) fn policy_denial_reason(reason: &str) -> &'static str {
    match reason {
        "cross_project_denied" => "cross_project",
        "isolation_unavailable" => "isolation_unavailable",
        "budget_exhausted" => "budget_exhausted",
        "denied_by_project_policy" => "project_policy_denied",
        "observer_is_read_only" => "observer_read_only",
        _ => "policy_denied",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub test: String,
    pub file: String,
    pub line: u32,
}

impl Citation {
    /// Parses and validates a report citation from its exact JSON bytes.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_REPORT_BYTES {
            return None;
        }
        let citation: Self = serde_json::from_slice(bytes).ok()?;
        impkeeper_core::citation::valid_citation(&citation.test, &citation.file, citation.line)
            .then_some(citation)
    }
}

/// Returns whether `source` declares the cited test on the citation's 1-based
/// line (runner contract 6): after leading whitespace and optional `pub`,
/// `pub(crate)` or `async` qualifiers the line starts with `fn <name>(`, where
/// `<name>` is the last `::` segment of `citation.test`. A line past the end
/// of the source, an empty name or any other text fails closed.
pub fn citation_declared_in(source: &str, citation: &Citation) -> bool {
    let Some(name) = citation.test.rsplit("::").next() else {
        return false;
    };
    if name.is_empty() || citation.line == 0 {
        return false;
    }
    let Some(line) = source.split('\n').nth((citation.line - 1) as usize) else {
        return false;
    };
    let line = line.strip_suffix('\r').unwrap_or(line);
    let mut rest = line.trim_start();
    loop {
        let stripped = ["pub(crate) ", "pub ", "async "]
            .iter()
            .find_map(|qualifier| rest.strip_prefix(qualifier));
        match stripped {
            Some(next) => rest = next.trim_start(),
            None => break,
        }
    }
    rest.strip_prefix("fn ")
        .and_then(|after| after.strip_prefix(name))
        .is_some_and(|after| after.starts_with('('))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    project: String,
}

#[derive(Debug)]
enum Turn {
    Tool(ToolCallTurn),
    Text(String),
}

/// One accepted tool call: the unchanged report tool, the additive
/// repository-confined read tool or the additive worktree patch tool.
#[derive(Debug)]
enum ToolCallTurn {
    Report(ToolTurn),
    Repository { call: MessageToolCall, text: String },
    Patch { call: MessageToolCall, text: String },
    Cargo { call: MessageToolCall, text: String },
}

/// The accepted tool call of one turn and the text the model sent with it.
#[derive(Debug)]
struct ToolTurn {
    target_project: String,
    call: MessageToolCall,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileTarget {
    path: String,
    #[serde(default)]
    offset: Option<u64>,
    #[serde(default)]
    length: Option<u64>,
}

enum AcceptedTool {
    Report(String),
    Repository,
    Patch,
    Cargo,
}

/// Arguments of one Cargo command tool call (`build` or `test`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CargoCommandArgument {
    command: String,
}

/// Raw multi-file patch arguments of one model tool call.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatchArguments {
    changes: Vec<PatchChangeArgument>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatchChangeArgument {
    path: String,
    operation: String,
    #[serde(default)]
    content: Option<String>,
}

/// Validates the patch request grammar and fixed bounds before any policy,
/// path check, gate or dispatch. Fixed refusal labels: `patch_invalid`,
/// `patch_path_invalid` and `patch_too_large`.
fn parse_patch_request(
    arguments: &serde_json::Value,
) -> Result<Vec<WorkspacePatchFile>, &'static str> {
    let arguments: PatchArguments =
        serde_json::from_value(arguments.clone()).map_err(|_| PATCH_INVALID)?;
    if arguments.changes.is_empty() || arguments.changes.len() > MAX_PATCH_FILES {
        return Err(PATCH_INVALID);
    }
    let mut files: Vec<WorkspacePatchFile> = Vec::new();
    let mut total_bytes = 0usize;
    for change in arguments.changes {
        if !valid_repository_path(&change.path) {
            return Err(PATCH_PATH_INVALID);
        }
        if files.iter().any(|file| file.path == change.path) {
            return Err(PATCH_INVALID);
        }
        let kind = match change.operation.as_str() {
            "create" => WorkspacePatchKind::Create,
            "replace" => WorkspacePatchKind::Replace,
            "delete" => WorkspacePatchKind::Delete,
            _ => return Err(PATCH_INVALID),
        };
        match (kind, &change.content) {
            (WorkspacePatchKind::Delete, Some(_)) => return Err(PATCH_INVALID),
            (WorkspacePatchKind::Create | WorkspacePatchKind::Replace, None) => {
                return Err(PATCH_INVALID);
            }
            _ => {}
        }
        if let Some(content) = &change.content {
            if content.len() > MAX_PATCH_FILE_BYTES {
                return Err(PATCH_TOO_LARGE);
            }
            total_bytes = total_bytes.saturating_add(content.len());
            if total_bytes > MAX_PATCH_TOTAL_BYTES {
                return Err(PATCH_TOO_LARGE);
            }
        }
        files.push(WorkspacePatchFile {
            path: change.path,
            kind,
            content: change.content,
        });
    }
    Ok(files)
}

/// Worktree confinement and operation precondition check for every file of a
/// validated patch, without writing anything and before the dispatch gate.
/// Fixed refusal labels: `patch_path_invalid`, `patch_path_outside_root`,
/// `patch_file_missing`, `patch_not_a_file`, `patch_precondition`. A create
/// below a not-yet-existing directory refuses `patch_file_missing` because the
/// file-change gate cannot create directories.
fn confine_worktree_patch(root: &Path, files: &[WorkspacePatchFile]) -> Result<(), &'static str> {
    let root = std::fs::canonicalize(root).map_err(|_| PATCH_PATH_OUTSIDE_ROOT)?;
    for file in files {
        if !valid_repository_path(&file.path) {
            return Err(PATCH_PATH_INVALID);
        }
        let target = root.join(&file.path);
        match file.kind {
            WorkspacePatchKind::Create => {
                if std::fs::symlink_metadata(&target).is_ok() {
                    return Err(PATCH_PRECONDITION);
                }
                let parent = target.parent().ok_or(PATCH_PATH_INVALID)?;
                let canonical_parent =
                    std::fs::canonicalize(parent).map_err(|_| PATCH_FILE_MISSING)?;
                if !canonical_parent.starts_with(&root) {
                    return Err(PATCH_PATH_OUTSIDE_ROOT);
                }
            }
            WorkspacePatchKind::Replace | WorkspacePatchKind::Delete => {
                if std::fs::symlink_metadata(&target).is_err() {
                    return Err(PATCH_FILE_MISSING);
                }
                let canonical = std::fs::canonicalize(&target).map_err(|_| PATCH_FILE_MISSING)?;
                if !canonical.starts_with(&root) {
                    return Err(PATCH_PATH_OUTSIDE_ROOT);
                }
                let metadata = std::fs::metadata(&canonical).map_err(|_| PATCH_FILE_MISSING)?;
                if !metadata.is_file() {
                    return Err(PATCH_NOT_A_FILE);
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
enum Failure {
    Runtime {
        outcome: Outcome,
        reason: Option<&'static str>,
    },
    Provider {
        kind: ErrorKind,
        retry_after_s: Option<u64>,
        reset_at: Option<i64>,
    },
}

impl Failure {
    fn deny(reason: &'static str) -> Self {
        Self::Runtime {
            outcome: Outcome::ToolDenied,
            reason: Some(reason),
        }
    }

    fn wait(reason: &'static str) -> Self {
        Self::Runtime {
            outcome: Outcome::Waiting,
            reason: Some(reason),
        }
    }
}

impl From<Outcome> for Failure {
    fn from(outcome: Outcome) -> Self {
        Self::Runtime {
            outcome,
            reason: None,
        }
    }
}

/// Accumulated provider-reported usage of one attempt's loop turns.
#[derive(Debug, Clone, Copy, Default)]
struct LoopUsage {
    tokens: u64,
    cost_micros: u64,
}

impl LoopUsage {
    fn add(&mut self, other: LoopUsage) {
        self.tokens = self.tokens.saturating_add(other.tokens);
        self.cost_micros = self.cost_micros.saturating_add(other.cost_micros);
    }

    /// True once the reported usage reaches either fixed loop budget.
    fn exhausted(&self) -> bool {
        self.tokens >= MAX_TOOL_LOOP_TOKENS || self.cost_micros >= MAX_TOOL_LOOP_COST_MICROS
    }
}

fn receive(
    stream: impl IntoIterator<Item = NormalizedEvent>,
    cancelled: &impl Fn() -> bool,
    repository_enabled: bool,
    parallel_refusal: bool,
    patch_enabled: bool,
) -> Result<(Turn, LoopUsage), Failure> {
    let mut text = String::new();
    let mut tool: Option<(AcceptedTool, MessageToolCall)> = None;
    let mut terminal = None;
    let mut fragment_bytes = 0usize;
    let mut structural_events = 0usize;
    let mut usage = LoopUsage::default();
    for event in stream {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        if terminal.is_some() {
            return Err(Outcome::InvalidStream.into());
        }
        match &event {
            NormalizedEvent::TextDelta { text } | NormalizedEvent::ReasoningDelta { text } => {
                // An empty fragment still costs one byte, so no stream is unbounded.
                fragment_bytes = fragment_bytes.saturating_add(text.len().max(1));
            }
            _ => structural_events += 1,
        }
        if fragment_bytes > MAX_TEXT_BYTES || structural_events > MAX_EVENTS_PER_TURN {
            return Err(Outcome::InvalidStream.into());
        }
        match event {
            NormalizedEvent::TextDelta { text: part } => {
                if part.len() > MAX_MODEL_TEXT_BYTES - text.len() {
                    return Err(Outcome::InvalidStream.into());
                }
                text.push_str(&part);
            }
            NormalizedEvent::ToolCall {
                id,
                name,
                arguments_json,
            } => {
                // In the multi-read loop a model turn with more than one tool
                // call is refused whole as a fixed parallel-call denial before
                // any path, gate or read. The single-call loops keep their
                // existing invalid-stream refusal of a second tool call.
                if tool.is_some() {
                    if parallel_refusal {
                        return Err(Failure::deny(PARALLEL_TOOL_CALLS));
                    }
                    return Err(Outcome::InvalidStream.into());
                }
                if id.is_empty() || id.len() > 128 {
                    return Err(Outcome::InvalidStream.into());
                }
                if name == TOOL {
                    let Target { project } = serde_json::from_value(arguments_json.clone())
                        .map_err(|_| Outcome::InvalidStream)?;
                    if project.is_empty()
                        || project.len() > 128
                        || !project
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                    {
                        return Err(Outcome::InvalidStream.into());
                    }
                    tool = Some((
                        AcceptedTool::Report(project),
                        MessageToolCall {
                            id,
                            name,
                            arguments: arguments_json,
                        },
                    ));
                } else if repository_enabled && name == READ_REPOSITORY_FILE_TOOL {
                    tool = Some((
                        AcceptedTool::Repository,
                        MessageToolCall {
                            id,
                            name,
                            arguments: arguments_json,
                        },
                    ));
                } else if patch_enabled && name == APPLY_REPOSITORY_PATCH_TOOL {
                    tool = Some((
                        AcceptedTool::Patch,
                        MessageToolCall {
                            id,
                            name,
                            arguments: arguments_json,
                        },
                    ));
                } else if patch_enabled && name == RUN_CARGO_COMMAND_TOOL {
                    tool = Some((
                        AcceptedTool::Cargo,
                        MessageToolCall {
                            id,
                            name,
                            arguments: arguments_json,
                        },
                    ));
                } else {
                    return Err(Outcome::InvalidStream.into());
                }
            }
            NormalizedEvent::Done { stop_reason, .. } => terminal = Some(Ok(stop_reason)),
            NormalizedEvent::Error {
                kind,
                retry_after_s,
                reset_at,
                ..
            } => {
                terminal = Some(Err(Failure::Provider {
                    kind,
                    retry_after_s,
                    reset_at,
                }));
            }
            NormalizedEvent::Usage {
                input_tokens,
                output_tokens,
                total_tokens,
                cost,
                ..
            } => {
                let tokens = total_tokens.unwrap_or_else(|| {
                    input_tokens
                        .unwrap_or(0)
                        .saturating_add(output_tokens.unwrap_or(0))
                });
                usage.tokens = usage.tokens.saturating_add(tokens);
                if let Some(cost) = cost
                    && cost.amount.is_finite()
                    && cost.amount > 0.0
                {
                    let micros = (cost.amount * 1_000_000.0).ceil();
                    if micros >= u64::MAX as f64 {
                        usage.cost_micros = u64::MAX;
                    } else {
                        usage.cost_micros = usage.cost_micros.saturating_add(micros as u64);
                    }
                }
            }
            NormalizedEvent::ReasoningDelta { .. } => {}
        }
    }
    if cancelled() {
        return Err(Outcome::Cancelled.into());
    }
    let reason = terminal.ok_or(Outcome::InvalidStream)??;
    let turn = match (reason.as_str(), tool, text.is_empty()) {
        ("tool_use", Some((AcceptedTool::Report(target_project), call)), _) => {
            Turn::Tool(ToolCallTurn::Report(ToolTurn {
                target_project,
                call,
                text,
            }))
        }
        ("tool_use", Some((AcceptedTool::Repository, call)), _) => {
            Turn::Tool(ToolCallTurn::Repository { call, text })
        }
        ("tool_use", Some((AcceptedTool::Patch, call)), _) => {
            Turn::Tool(ToolCallTurn::Patch { call, text })
        }
        ("tool_use", Some((AcceptedTool::Cargo, call)), _) => {
            Turn::Tool(ToolCallTurn::Cargo { call, text })
        }
        ("stop", None, false) => Turn::Text(text),
        _ => return Err(Outcome::InvalidStream.into()),
    };
    Ok((turn, usage))
}

/// The instructions of the report loop. The model cannot guess the tool
/// argument or the citation format, so both are named here.
fn report_instructions(project_id: &str) -> Message {
    Message::new(
        Role::System,
        format!(
            "You answer one question about a saved test report. First call the {TOOL} tool \
             exactly once with the argument \"project\" set to \"{project_id}\". After the tool \
             result arrives, answer with only one JSON object with exactly the keys \"test\", \
             \"file\" and \"line\", copying the values of the tool result unchanged. Add no \
             other text and no code fence."
        ),
    )
}

/// Instructions of the fresh runner exchange with the additive
/// repository-confined read tool. Without the repository hook the report
/// instructions are returned unchanged.
fn tool_instructions(project_id: &str, repository_enabled: bool) -> Message {
    let mut message = report_instructions(project_id);
    if repository_enabled {
        message.content.push_str(&format!(
            " You may instead call the {READ_REPOSITORY_FILE_TOOL} tool exactly once with the \
             argument \"path\" set to a relative file path inside the project root; after its \
             result arrives, answer in plain text and call no tool."
        ));
    }
    message
}

/// Instructions of the multi-read runner exchange (FT-01b): several bounded
/// repository reads per attempt while the fixed turn cap is not reached.
fn multi_read_instructions(project_id: &str) -> Message {
    Message::new(
        Role::System,
        format!(
            "You answer questions about project \"{project_id}\". You may call the {TOOL} tool \
             once with the argument \"project\" set to \"{project_id}\" and then answer with only \
             one JSON object with exactly the keys \"test\", \"file\" and \"line\"; or you may \
             call the {READ_REPOSITORY_FILE_TOOL} tool up to {MAX_REPOSITORY_READ_CALLS} times, \
             one call per turn, with the argument \"path\" set to a relative file path inside the \
             project root and optional \"offset\" and \"length\" byte range arguments (length at \
             most {MAX_REPOSITORY_READ_BYTES}). After the final tool result arrives, answer in \
             plain text and call no tool."
        ),
    )
}

/// Instructions of the worktree patch runner exchange (FT-04a): the two read
/// tools plus one reversible multi-file patch tool per attempt.
fn worktree_patch_instructions(project_id: &str) -> Message {
    Message::new(
        Role::System,
        format!(
            "You answer questions about project \"{project_id}\". You may call the {TOOL} tool \
             once with the argument \"project\" set to \"{project_id}\" and answer with one JSON \
             object with keys \"test\", \"file\" and \"line\"; call the {READ_REPOSITORY_FILE_TOOL} \
             tool up to {MAX_REPOSITORY_READ_CALLS} times with a relative \"path\" and optional \
             \"offset\"/\"length\"; call the {APPLY_REPOSITORY_PATCH_TOOL} tool at most once \
             with {{\"changes\":[{{\"path\": relative path, \"operation\": \"create\"|\"replace\"|\
             \"delete\", \"content\": new text for create/replace}}]}} (at most {MAX_PATCH_FILES} \
             files); or call the {RUN_CARGO_COMMAND_TOOL} tool up to {MAX_CARGO_COMMANDS} times \
             with {{\"command\": \"build\"|\"test\"}} to build or test the task worktree offline \
             and read the bounded compiler/test diagnostics. The tool result of a patch contains \
             the bounded worktree diff. After the final tool result arrives, answer in plain text \
             and call no tool."
        ),
    )
}

/// Tool specification of the reversible multi-file repository patch tool.
fn patch_tool_spec() -> ToolSpec {
    ToolSpec {
        name: APPLY_REPOSITORY_PATCH_TOOL.into(),
        description: "Apply one reversible multi-file patch inside the isolated task worktree. Set \"changes\" to a non-empty list of at most 8 entries with a relative \"path\", \"operation\" (create, replace or delete) and \"content\" for create/replace; the result carries the bounded worktree diff.".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "changes": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_PATCH_FILES,
                    "items": {
                        "type": "object",
                        "properties": {
                            "path": {"type": "string", "description": "A relative path inside the task worktree"},
                            "operation": {"type": "string", "enum": ["create", "replace", "delete"]},
                            "content": {"type": "string", "maxLength": MAX_PATCH_FILE_BYTES}
                        },
                        "required": ["path", "operation"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["changes"],
            "additionalProperties": false
        }),
    }
}

/// Tool specification of the offline Cargo build/test tool (FT-04b).
fn cargo_tool_spec() -> ToolSpec {
    ToolSpec {
        name: RUN_CARGO_COMMAND_TOOL.into(),
        description: "Build or test the task worktree offline with the host Cargo toolchain and return bounded compiler/test diagnostics. Set \"command\" to \"build\" or \"test\".".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "command": {"type": "string", "enum": ["build", "test"]}
            },
            "required": ["command"],
            "additionalProperties": false
        }),
    }
}

/// Instructions of a resumed repository-read continuation turn.
fn repository_instructions(project_id: &str) -> Message {
    Message::new(
        Role::System,
        format!(
            "You answer one question about project \"{project_id}\". The {READ_REPOSITORY_FILE_TOOL} \
             tool result is the confined content of one project file. Answer in plain text using \
             only that result and call no tool."
        ),
    )
}

/// Tool specification of the unchanged fixed report tool.
fn report_tool_spec(project_id: &str) -> ToolSpec {
    ToolSpec {
        name: TOOL.into(),
        description: format!(
            "Read the saved test report of the current project. Set \"project\" to \"{project_id}\"."
        ),
        schema: json!({
            "type": "object",
            "properties": {"project": {
                "type": "string",
                "description": format!("The current project id: {project_id}")
            }},
            "required": ["project"], "additionalProperties": false
        }),
    }
}

/// Tool specification of the bounded repository-confined read tool.
fn repository_tool_spec() -> ToolSpec {
    ToolSpec {
        name: READ_REPOSITORY_FILE_TOOL.into(),
        description: "Read one bounded UTF-8 text file inside the project root, or one bounded byte range of it. Set \"path\" to a relative file path inside the project root and optionally byte \"offset\" (default 0) and \"length\" (default 4096, maximum 4096).".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "A relative file path inside the project root"
                },
                "offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "Byte offset of a bounded range read"
                },
                "length": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_REPOSITORY_READ_BYTES,
                    "description": "Byte length of a bounded range read"
                }
            },
            "required": ["path"], "additionalProperties": false
        }),
    }
}

/// Relative path grammar of the repository-confined read: non-empty,
/// `/`-separated ASCII segments of alphanumerics, `_`, `.` or `-`, no empty,
/// `.` or `..` segment, no leading/trailing slash, bounded length.
fn valid_repository_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_REPOSITORY_PATH_CHARS
        && !path.starts_with('/')
        && !path.ends_with('/')
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
}

/// One confined regular file with its metadata size.
struct ConfinedRepositoryFile {
    path: PathBuf,
    size: u64,
}

/// One bounded repository read plan: whether the request asked for a byte
/// range, and the validated `[offset, offset + length)` bounds.
struct RepositoryRange {
    offset: u64,
    length: u64,
    ranged: bool,
}

/// Resolves one requested relative path inside the canonical repository root
/// without opening or reading the file. Refusals are the fixed labels
/// `read_path_invalid`, `read_path_outside_root`, `read_file_missing`,
/// `read_file_unavailable` and `read_not_a_file`.
fn confined_repository_path(
    root: &Path,
    requested: &str,
) -> Result<ConfinedRepositoryFile, &'static str> {
    if !valid_repository_path(requested) {
        return Err(READ_PATH_INVALID);
    }
    let root = std::fs::canonicalize(root).map_err(|_| READ_PATH_INVALID)?;
    let canonical = match std::fs::canonicalize(root.join(requested)) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(READ_FILE_MISSING);
        }
        Err(_) => return Err(READ_FILE_UNAVAILABLE),
    };
    if !canonical.starts_with(&root) {
        return Err(READ_PATH_OUTSIDE_ROOT);
    }
    let metadata = std::fs::metadata(&canonical).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            READ_FILE_MISSING
        } else {
            READ_FILE_UNAVAILABLE
        }
    })?;
    if !metadata.is_file() {
        return Err(READ_NOT_A_FILE);
    }
    Ok(ConfinedRepositoryFile {
        path: canonical,
        size: metadata.len(),
    })
}

/// Validates the size and byte-range bounds of one confined file before the
/// dispatch gate without opening it. A plain full read keeps the FT-01 bound
/// `MAX_REPOSITORY_READ_BYTES` (`read_file_too_large`); a range read accepts
/// files up to `MAX_REPOSITORY_FILE_BYTES` and refuses an invalid range
/// `read_range_invalid`.
fn repository_range(target: &FileTarget, size: u64) -> Result<RepositoryRange, &'static str> {
    let ranged = target.offset.is_some() || target.length.is_some();
    if !ranged {
        if size > MAX_REPOSITORY_READ_BYTES as u64 {
            return Err(READ_FILE_TOO_LARGE);
        }
        return Ok(RepositoryRange {
            offset: 0,
            length: size,
            ranged: false,
        });
    }
    if size > MAX_REPOSITORY_FILE_BYTES {
        return Err(READ_FILE_TOO_LARGE);
    }
    let offset = target.offset.unwrap_or(0);
    let length = target.length.unwrap_or(MAX_REPOSITORY_READ_BYTES as u64);
    if length == 0
        || length > MAX_REPOSITORY_READ_BYTES as u64
        || offset >= size
        || offset.checked_add(length).is_none()
    {
        return Err(READ_RANGE_INVALID);
    }
    Ok(RepositoryRange {
        offset,
        length,
        ranged: true,
    })
}

/// Reads the already confined regular file or its bounded byte range and
/// reports honest `offset`/`truncated` flags; NUL, non-UTF-8 content or a
/// range splitting a UTF-8 character is refused `read_file_binary`.
fn read_confined_repository_file(
    canonical: &Path,
    requested: &str,
    range: &RepositoryRange,
) -> Result<RepositoryRead, &'static str> {
    let mut file = std::fs::File::open(canonical).map_err(|_| READ_FILE_UNAVAILABLE)?;
    let size = file.metadata().map_err(|_| READ_FILE_UNAVAILABLE)?.len();
    let mut bytes = Vec::new();
    if range.ranged {
        if range.offset >= size {
            return Err(READ_RANGE_INVALID);
        }
        file.seek(SeekFrom::Start(range.offset))
            .map_err(|_| READ_FILE_UNAVAILABLE)?;
        file.take(range.length)
            .read_to_end(&mut bytes)
            .map_err(|_| READ_FILE_UNAVAILABLE)?;
    } else {
        file.take((MAX_REPOSITORY_READ_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| READ_FILE_UNAVAILABLE)?;
        if bytes.len() > MAX_REPOSITORY_READ_BYTES {
            return Err(READ_FILE_TOO_LARGE);
        }
    }
    if bytes.contains(&0) {
        return Err(READ_FILE_BINARY);
    }
    let content = String::from_utf8(bytes).map_err(|_| READ_FILE_BINARY)?;
    let truncated = range.ranged
        && (range.offset > 0 || range.offset.saturating_add(content.len() as u64) < size);
    Ok(RepositoryRead {
        path: requested.to_string(),
        content,
        offset: if range.ranged { range.offset } else { 0 },
        truncated,
    })
}

/// Bounds the model-facing tool result text of one repository read to
/// `MAX_TOOL_RESULT_BYTES`: content that would exceed the bound is shortened
/// deterministically at a UTF-8 character boundary and marked `truncated`.
fn fit_tool_result(mut read: RepositoryRead) -> Result<RepositoryRead, &'static str> {
    let serialized_len = |candidate: &RepositoryRead| {
        serde_json::to_string(candidate)
            .map(|text| text.len())
            .unwrap_or(usize::MAX)
    };
    if serialized_len(&read) <= MAX_TOOL_RESULT_BYTES {
        return Ok(read);
    }
    read.truncated = true;
    let chars: Vec<char> = read.content.chars().collect();
    let mut empty = read.clone();
    empty.content.clear();
    if serialized_len(&empty) > MAX_TOOL_RESULT_BYTES {
        return Err(TOOL_RESULT_TOO_LARGE);
    }
    let mut good = 0usize;
    let mut bad = chars.len() + 1;
    while good + 1 < bad {
        let mid = good + (bad - good) / 2;
        let candidate = RepositoryRead {
            content: chars[..mid].iter().collect(),
            ..read.clone()
        };
        if serialized_len(&candidate) <= MAX_TOOL_RESULT_BYTES {
            good = mid;
        } else {
            bad = mid;
        }
    }
    read.content = chars[..good].iter().collect();
    Ok(read)
}

/// The assistant tool call and its `tool` result, in the order providers require.
fn push_report_exchange(
    request: &mut ProviderRequest,
    call: MessageToolCall,
    text: String,
    report: &Citation,
) -> Result<(), Failure> {
    let content = serde_json::to_string(report).map_err(|_| Outcome::ReportUnavailable)?;
    let id = call.id.clone();
    request.messages.push(Message {
        tool_calls: vec![call],
        ..Message::new(Role::Assistant, text)
    });
    request.messages.push(Message {
        tool_call_id: Some(id),
        ..Message::new(Role::Tool, content)
    });
    Ok(())
}

/// The assistant repository tool call and its bounded `tool` result payload.
fn push_repository_exchange(
    request: &mut ProviderRequest,
    call: MessageToolCall,
    text: String,
    read: &RepositoryRead,
) -> Result<(), Failure> {
    let content = serde_json::to_string(read).map_err(|_| Outcome::InvalidStream)?;
    let id = call.id.clone();
    request.messages.push(Message {
        tool_calls: vec![call],
        ..Message::new(Role::Assistant, text)
    });
    request.messages.push(Message {
        tool_call_id: Some(id),
        ..Message::new(Role::Tool, content)
    });
    Ok(())
}

/// The trusted caller owns the route and binds the single report reader to an
/// exact report before calling. The model never supplies a path or arguments to
/// that reader. Cancellation is cooperative via `ToolContext::wait_for_cancel`;
/// process-isolated preemption belongs to the worker boundary slice.
pub fn run_report<I: IntoIterator<Item = NormalizedEvent>>(
    request: ProviderRequest,
    policy: &PolicyEngine,
    controls: DispatchControls<'_>,
    provider: impl FnMut(&ProviderRequest) -> I,
    job: ToolJob,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    run_tool_loop(
        request,
        policy,
        controls,
        None,
        None,
        MAX_TOOL_TURNS,
        provider,
        job,
        cancelled,
    )
}

/// Bounded tool-turn loop of the runner with the additive repository-confined
/// read tool (FT-01): the unchanged `read_test_report` exchange plus at most
/// one dispatched read of a regular UTF-8 file inside `repository_root`. The
/// path confinement check runs immediately before the dispatch gate; a further
/// tool call after the one allowed dispatch refuses `tool_turn_limit` before
/// any path check or dispatch. `run_report` delegates here without a
/// repository hook and keeps its exact tool list, event order and behavior.
#[allow(clippy::too_many_arguments)]
pub fn run_tool_turn_loop<'a, I: IntoIterator<Item = NormalizedEvent>>(
    request: ProviderRequest,
    policy: &PolicyEngine,
    controls: DispatchControls<'a>,
    repository_root: &Path,
    repository_read: RepositoryReadHook<'a>,
    provider: impl FnMut(&ProviderRequest) -> I,
    job: ToolJob,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    run_tool_loop(
        request,
        policy,
        controls,
        Some((repository_root, repository_read)),
        None,
        MAX_TOOL_TURNS,
        provider,
        job,
        cancelled,
    )
}

/// Bounded multi-read tool-turn loop of the runner (FT-01b): the unchanged
/// `read_test_report` exchange plus up to `MAX_REPOSITORY_READ_CALLS` bounded
/// repository-confined reads inside `repository_root` under the fixed loop
/// token/cost budget. Each loop turn refuses `tool_loop_budget` before any
/// path check, gate, journal row or read once the accumulated reported usage
/// reaches the budget, and refuses `tool_turn_limit` at the fixed cap. A model
/// turn with two or more tool calls is refused whole `parallel_tool_calls`,
/// and a `read_test_report` call after a repository read of the same attempt
/// is refused `report_after_read`; both before any path check, gate, journal
/// row or read.
#[allow(clippy::too_many_arguments)]
pub fn run_repository_read_loop<'a, I: IntoIterator<Item = NormalizedEvent>>(
    request: ProviderRequest,
    policy: &PolicyEngine,
    controls: DispatchControls<'a>,
    repository_root: &Path,
    repository_read: RepositoryReadHook<'a>,
    provider: impl FnMut(&ProviderRequest) -> I,
    job: ToolJob,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    run_tool_loop(
        request,
        policy,
        controls,
        Some((repository_root, repository_read)),
        None,
        MAX_REPOSITORY_READ_CALLS,
        provider,
        job,
        cancelled,
    )
}

/// Bounded worktree tool-turn loop of the runner (FT-04a): the unchanged
/// `read_test_report` and `read_repository_file` tools plus at most one
/// reversible multi-file `apply_repository_patch` dispatch inside the isolated
/// task worktree. Patch arguments, confinement, preconditions, policy, the
/// one-time approval on the first dispatch, credential and cancellation gates,
/// and the read-only precheck all run before the patch dispatch gate, so every
/// pre-gate refusal leaves zero files, bytes, journal rows or impact entries.
#[allow(clippy::too_many_arguments)]
pub fn run_worktree_patch_loop<'a, I: IntoIterator<Item = NormalizedEvent>>(
    request: ProviderRequest,
    policy: &PolicyEngine,
    controls: DispatchControls<'a>,
    repository_root: &'a Path,
    repository_read: RepositoryReadHook<'a>,
    worktree: WorktreeTools<'a>,
    provider: impl FnMut(&ProviderRequest) -> I,
    job: ToolJob,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    run_tool_loop(
        request,
        policy,
        controls,
        Some((repository_root, repository_read)),
        Some(worktree),
        MAX_REPOSITORY_READ_CALLS + 1 + MAX_CARGO_COMMANDS,
        provider,
        job,
        cancelled,
    )
}

fn offered_tools(project_id: &str, repository_enabled: bool, patch_enabled: bool) -> Vec<ToolSpec> {
    let mut tools = vec![report_tool_spec(project_id)];
    if repository_enabled {
        tools.push(repository_tool_spec());
    }
    if patch_enabled {
        tools.push(patch_tool_spec());
        tools.push(cargo_tool_spec());
    }
    tools
}

#[allow(clippy::too_many_arguments)]
fn run_tool_loop<'a, I: IntoIterator<Item = NormalizedEvent>>(
    mut request: ProviderRequest,
    policy: &PolicyEngine,
    mut controls: DispatchControls<'a>,
    mut repository: Option<(&Path, RepositoryReadHook<'a>)>,
    mut worktree: Option<WorktreeTools<'a>>,
    max_turns: usize,
    mut provider: impl FnMut(&ProviderRequest) -> I,
    job: ToolJob,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    let repository_enabled = repository.is_some();
    let patch_enabled = worktree.is_some();
    // Only the multi-read loop (turn cap above the single-call cap) refuses a
    // model turn with two tool calls as a fixed `parallel_tool_calls` denial;
    // the single-call `run_report`/`run_tool_turn_loop` keep their
    // `InvalidStream` refusal of a second tool call.
    let parallel_refusal = max_turns > MAX_TOOL_TURNS;
    let mut events = Vec::new();
    let mut process_lifecycle: Option<(bool, bool)> = None;
    let work = (|| {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        request.tools = offered_tools(&request.project_id, repository_enabled, patch_enabled);
        let instructions = if patch_enabled {
            worktree_patch_instructions(&request.project_id)
        } else if repository_enabled && max_turns > 1 {
            multi_read_instructions(&request.project_id)
        } else {
            tool_instructions(&request.project_id, repository_enabled)
        };
        request.messages.insert(0, instructions);
        request
            .validate_bounds()
            .map_err(|_| Outcome::InvalidStream)?;
        events.push("provider_started");
        let (first_turn, mut used) = receive(
            provider(&request),
            &cancelled,
            repository_enabled,
            parallel_refusal,
            patch_enabled,
        )?;
        let mut turn = match first_turn {
            Turn::Tool(tool) => tool,
            Turn::Text(_) => return Err(Outcome::MissingEvidence.into()),
        };
        let mut dispatches = 0usize;
        let mut patch_dispatched = false;
        let mut cargo_commands = 0usize;
        loop {
            if used.exhausted() {
                return Err(Failure::deny(TOOL_LOOP_BUDGET));
            }
            if dispatches >= max_turns {
                return Err(Failure::deny(TOOL_TURN_LIMIT));
            }
            // Real remaining budget of this tool call: the fixed token/cost
            // loop budget plus the host-supplied remaining token budget minus
            // accumulated turn usage (FT-03). The policy receives the computed
            // value so an over-budget call refuses `budget_exhausted` before
            // any path check, precheck, gate, read, spawn or journal row.
            let budget_exhausted = used.exhausted()
                || controls
                    .budget_remaining
                    .is_some_and(|remaining| remaining <= used.tokens);
            match turn {
                ToolCallTurn::Report(ToolTurn {
                    target_project,
                    call,
                    text,
                }) => {
                    // The one-shot report read keeps slot 1 of the attempt: once
                    // a repository read of this multi-read attempt was
                    // dispatched, a report call is refused whole before policy,
                    // approval, gate, journal row or read.
                    if dispatches > 0 {
                        return Err(Failure::deny(REPORT_AFTER_READ));
                    }
                    let decision = policy.evaluate(&PolicyRequest {
                        profile: Profile::Observer,
                        risk: RiskTier::R0Observe,
                        operation: TOOL.into(),
                        caller_project: request.project_id.clone(),
                        target_project,
                        isolation_required: controls.isolation_required,
                        isolation_satisfied: controls.isolation_satisfied,
                        budget_exhausted,
                        untrusted_context: None,
                    });
                    match decision {
                        Decision::Allow { .. } => {}
                        Decision::Deny { reason } => {
                            return Err(Failure::deny(policy_denial_reason(&reason)));
                        }
                        Decision::Ask { .. } => return Err(Failure::deny("approval_required")),
                    }
                    if let Some(check) = controls.approval.as_ref() {
                        match check
                            .store
                            .revalidate(check.approval_id, check.presented_scope)
                        {
                            Ok(ApprovalOutcome::Approved { .. }) => {
                                events.push("approval_revalidated");
                            }
                            Ok(ApprovalOutcome::AwaitingDecision) => {
                                return Err(Failure::wait("approval"));
                            }
                            Err(ApprovalError::AlreadyConsumed) => {
                                return Err(Failure::deny("approval_consumed"));
                            }
                            // A stop landed after the request was bound (ADR 0160); the
                            // host turns this into its safe-point block, not a failure.
                            Err(ApprovalError::EmergencyStop) => {
                                return Err(Failure::deny("emergency_stop_authority"));
                            }
                            Err(_) => return Err(Failure::deny("approval_invalid")),
                        }
                    }
                    if let Some(check) = controls.credential.as_mut() {
                        match check() {
                            CredentialGate::Allowed => events.push("credential_allowed"),
                            CredentialGate::WaitingLocked => {
                                return Err(Failure::wait("credential"));
                            }
                            CredentialGate::Denied(reason) => {
                                return Err(Failure::deny(reason));
                            }
                        }
                    }
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    if let Some(gate) = controls.dispatch_gate.as_mut() {
                        match gate() {
                            Ok(()) => events.push("dispatch_gate_allowed"),
                            Err(label) => return Err(Failure::deny(label)),
                        }
                    }
                    let (run, lifecycle) = match job {
                        ToolJob::InProcess(job) => (
                            execute_tool(controls.deadline, controls.clock, &cancelled, job),
                            None,
                        ),
                        ToolJob::Process(spec) => {
                            let (run, started, stopped) = execute_process(
                                controls.deadline,
                                controls.clock,
                                &cancelled,
                                spec,
                                None,
                            );
                            (run, Some((started, stopped)))
                        }
                    };
                    if let Some((started, stopped)) = lifecycle {
                        process_lifecycle = Some((started, stopped));
                    }
                    let bytes = match run {
                        ToolRun::Ready(bytes) => bytes,
                        ToolRun::Cancelled => return Err(Outcome::Cancelled.into()),
                        ToolRun::TimedOut => return Err(Outcome::ToolTimeout.into()),
                        ToolRun::ResourceLimitExceeded => {
                            return Err(Failure::Runtime {
                                outcome: Outcome::ReportUnavailable,
                                reason: Some(RESOURCE_LIMIT_LABEL),
                            });
                        }
                        ToolRun::Unavailable => return Err(Outcome::ReportUnavailable.into()),
                    };
                    let report = Citation::parse(&bytes).ok_or(Outcome::ReportUnavailable)?;
                    events.push("report_read");
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    if let Some(hook) = controls.report_read.as_mut() {
                        match hook(&report) {
                            Ok(()) => events.push("report_recorded"),
                            Err(label) => {
                                return Err(Failure::Runtime {
                                    outcome: Outcome::HookFailed,
                                    reason: Some(label),
                                });
                            }
                        }
                    }
                    if let Some(gate) = controls.continuation_gate.as_mut() {
                        match gate() {
                            Ok(()) => events.push("continuation_gate_allowed"),
                            Err(label) => {
                                return Err(Failure::Runtime {
                                    outcome: Outcome::HookFailed,
                                    reason: Some(label),
                                });
                            }
                        }
                    }
                    request.tools.clear();
                    push_report_exchange(&mut request, call, text, &report)?;
                    return continue_after_report(
                        request,
                        &report,
                        &mut provider,
                        &cancelled,
                        &mut events,
                    );
                }
                ToolCallTurn::Repository { call, text } => {
                    let Some((root, hook)) = repository.as_mut() else {
                        return Err(Outcome::InvalidStream.into());
                    };
                    let target = serde_json::from_value::<FileTarget>(call.arguments.clone())
                        .map_err(|_| Failure::deny(READ_PATH_INVALID))?;
                    let decision = policy.evaluate(&PolicyRequest {
                        profile: Profile::Observer,
                        risk: RiskTier::R0Observe,
                        operation: READ_REPOSITORY_FILE_TOOL.into(),
                        caller_project: request.project_id.clone(),
                        target_project: request.project_id.clone(),
                        isolation_required: controls.isolation_required,
                        isolation_satisfied: controls.isolation_satisfied,
                        budget_exhausted,
                        untrusted_context: None,
                    });
                    match decision {
                        Decision::Allow { .. } => {}
                        Decision::Deny { reason } => {
                            return Err(Failure::deny(policy_denial_reason(&reason)));
                        }
                        Decision::Ask { .. } => return Err(Failure::deny("approval_required")),
                    }
                    // The one-time fresh read approval is revalidated and
                    // consumed on the first dispatch of the attempt; further
                    // calls of the same bounded attempt loop keep the policy,
                    // credential, cancellation and dispatch gates without
                    // re-presenting the consumed approval.
                    if dispatches == 0
                        && let Some(check) = controls.approval.as_ref()
                    {
                        match check
                            .store
                            .revalidate(check.approval_id, check.presented_scope)
                        {
                            Ok(ApprovalOutcome::Approved { .. }) => {
                                events.push("approval_revalidated");
                            }
                            Ok(ApprovalOutcome::AwaitingDecision) => {
                                return Err(Failure::wait("approval"));
                            }
                            Err(ApprovalError::AlreadyConsumed) => {
                                return Err(Failure::deny("approval_consumed"));
                            }
                            Err(ApprovalError::EmergencyStop) => {
                                return Err(Failure::deny("emergency_stop_authority"));
                            }
                            Err(_) => return Err(Failure::deny("approval_invalid")),
                        }
                    }
                    if let Some(check) = controls.credential.as_mut() {
                        match check() {
                            CredentialGate::Allowed => events.push("credential_allowed"),
                            CredentialGate::WaitingLocked => {
                                return Err(Failure::wait("credential"));
                            }
                            CredentialGate::Denied(reason) => {
                                return Err(Failure::deny(reason));
                            }
                        }
                    }
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    let confined =
                        confined_repository_path(root, &target.path).map_err(Failure::deny)?;
                    let range = repository_range(&target, confined.size).map_err(Failure::deny)?;
                    if let Some(gate) = controls.dispatch_gate.as_mut() {
                        match gate() {
                            Ok(()) => events.push("dispatch_gate_allowed"),
                            Err(label) => return Err(Failure::deny(label)),
                        }
                    }
                    let read = read_confined_repository_file(&confined.path, &target.path, &range)
                        .map_err(Failure::deny)?;
                    let read = fit_tool_result(read).map_err(Failure::deny)?;
                    events.push("repository_read");
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    match hook(&read) {
                        Ok(()) => events.push("repository_read_recorded"),
                        Err(label) => {
                            return Err(Failure::Runtime {
                                outcome: Outcome::HookFailed,
                                reason: Some(label),
                            });
                        }
                    }
                    if let Some(gate) = controls.continuation_gate.as_mut() {
                        match gate() {
                            Ok(()) => events.push("continuation_gate_allowed"),
                            Err(label) => {
                                return Err(Failure::Runtime {
                                    outcome: Outcome::HookFailed,
                                    reason: Some(label),
                                });
                            }
                        }
                    }
                    dispatches += 1;
                    request.tools = if dispatches < max_turns {
                        offered_tools(&request.project_id, repository_enabled, patch_enabled)
                    } else {
                        Vec::new()
                    };
                    push_repository_exchange(&mut request, call, text, &read)?;
                    events.push("provider_started");
                    let (next_turn, turn_usage) = receive(
                        provider(&request),
                        &cancelled,
                        repository_enabled,
                        parallel_refusal,
                        patch_enabled,
                    )?;
                    used.add(turn_usage);
                    match next_turn {
                        Turn::Text(answer) => return Ok(answer),
                        Turn::Tool(next) => turn = next,
                    }
                }
                ToolCallTurn::Patch { call, text } => {
                    let Some(worktree) = worktree.as_mut() else {
                        return Err(Outcome::InvalidStream.into());
                    };
                    if patch_dispatched {
                        return Err(Failure::deny(PATCH_LIMIT));
                    }
                    let files = parse_patch_request(&call.arguments).map_err(Failure::deny)?;
                    let decision = policy.evaluate(&PolicyRequest {
                        profile: Profile::Developer,
                        risk: RiskTier::R2Modify,
                        operation: APPLY_REPOSITORY_PATCH_TOOL.into(),
                        caller_project: request.project_id.clone(),
                        target_project: request.project_id.clone(),
                        isolation_required: controls.isolation_required,
                        isolation_satisfied: controls.isolation_satisfied,
                        budget_exhausted,
                        untrusted_context: None,
                    });
                    match decision {
                        Decision::Allow { .. } => {}
                        Decision::Deny { reason } => {
                            return Err(Failure::deny(policy_denial_reason(&reason)));
                        }
                        Decision::Ask { .. } => return Err(Failure::deny("approval_required")),
                    }
                    if dispatches == 0
                        && let Some(check) = controls.approval.as_ref()
                    {
                        match check
                            .store
                            .revalidate(check.approval_id, check.presented_scope)
                        {
                            Ok(ApprovalOutcome::Approved { .. }) => {
                                events.push("approval_revalidated");
                            }
                            Ok(ApprovalOutcome::AwaitingDecision) => {
                                return Err(Failure::wait("approval"));
                            }
                            Err(ApprovalError::AlreadyConsumed) => {
                                return Err(Failure::deny("approval_consumed"));
                            }
                            Err(ApprovalError::EmergencyStop) => {
                                return Err(Failure::deny("emergency_stop_authority"));
                            }
                            Err(_) => return Err(Failure::deny("approval_invalid")),
                        }
                    }
                    if let Some(check) = controls.credential.as_mut() {
                        match check() {
                            CredentialGate::Allowed => events.push("credential_allowed"),
                            CredentialGate::WaitingLocked => {
                                return Err(Failure::wait("credential"));
                            }
                            CredentialGate::Denied(reason) => {
                                return Err(Failure::deny(reason));
                            }
                        }
                    }
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    // Path confinement and preconditions run before the
                    // read-only precheck and before the dispatch gate, so a
                    // refusal leaves zero files, bytes or journal rows.
                    confine_worktree_patch(worktree.root, &files).map_err(Failure::deny)?;
                    (worktree.patch_precheck)(&files).map_err(Failure::deny)?;
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    match (worktree.patch_gate)() {
                        Ok(()) => events.push("dispatch_gate_allowed"),
                        Err(label) => return Err(Failure::deny(label)),
                    }
                    let outcome = match (worktree.patch_apply)(&files) {
                        Ok(outcome) => outcome,
                        Err(label) => return Err(Failure::deny(label)),
                    };
                    events.push("repository_patch");
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    if let Some(gate) = controls.continuation_gate.as_mut() {
                        match gate() {
                            Ok(()) => events.push("continuation_gate_allowed"),
                            Err(label) => {
                                return Err(Failure::Runtime {
                                    outcome: Outcome::HookFailed,
                                    reason: Some(label),
                                });
                            }
                        }
                    }
                    patch_dispatched = true;
                    dispatches += 1;
                    request.tools = if dispatches < max_turns {
                        offered_tools(&request.project_id, repository_enabled, patch_enabled)
                    } else {
                        Vec::new()
                    };
                    push_patch_exchange(&mut request, call, text, &outcome)?;
                    events.push("provider_started");
                    let (next_turn, turn_usage) = receive(
                        provider(&request),
                        &cancelled,
                        repository_enabled,
                        parallel_refusal,
                        patch_enabled,
                    )?;
                    used.add(turn_usage);
                    match next_turn {
                        Turn::Text(answer) => return Ok(answer),
                        Turn::Tool(next) => turn = next,
                    }
                }
                ToolCallTurn::Cargo { call, text } => {
                    let Some(worktree) = worktree.as_mut() else {
                        return Err(Outcome::InvalidStream.into());
                    };
                    if cargo_commands >= MAX_CARGO_COMMANDS {
                        return Err(Failure::deny(CARGO_LIMIT));
                    }
                    let mode = parse_cargo_command(&call.arguments).map_err(Failure::deny)?;
                    let decision = policy.evaluate(&PolicyRequest {
                        profile: Profile::Developer,
                        risk: RiskTier::R2Modify,
                        operation: RUN_CARGO_COMMAND_TOOL.into(),
                        caller_project: request.project_id.clone(),
                        target_project: request.project_id.clone(),
                        isolation_required: controls.isolation_required,
                        isolation_satisfied: controls.isolation_satisfied,
                        budget_exhausted,
                        untrusted_context: None,
                    });
                    match decision {
                        Decision::Allow { .. } => {}
                        Decision::Deny { reason } => {
                            return Err(Failure::deny(policy_denial_reason(&reason)));
                        }
                        Decision::Ask { .. } => return Err(Failure::deny("approval_required")),
                    }
                    if dispatches == 0
                        && let Some(check) = controls.approval.as_ref()
                    {
                        match check
                            .store
                            .revalidate(check.approval_id, check.presented_scope)
                        {
                            Ok(ApprovalOutcome::Approved { .. }) => {
                                events.push("approval_revalidated");
                            }
                            Ok(ApprovalOutcome::AwaitingDecision) => {
                                return Err(Failure::wait("approval"));
                            }
                            Err(ApprovalError::AlreadyConsumed) => {
                                return Err(Failure::deny("approval_consumed"));
                            }
                            Err(ApprovalError::EmergencyStop) => {
                                return Err(Failure::deny("emergency_stop_authority"));
                            }
                            Err(_) => return Err(Failure::deny("approval_invalid")),
                        }
                    }
                    if let Some(check) = controls.credential.as_mut() {
                        match check() {
                            CredentialGate::Allowed => events.push("credential_allowed"),
                            CredentialGate::WaitingLocked => {
                                return Err(Failure::wait("credential"));
                            }
                            CredentialGate::Denied(reason) => {
                                return Err(Failure::deny(reason));
                            }
                        }
                    }
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    // Confinement and precondition run before the dispatch
                    // gate, so a refusal leaves zero journal rows or spawns.
                    cargo_manifest_confined(worktree.root).map_err(Failure::deny)?;
                    let index = cargo_commands as u32 + 1;
                    let call_id = cargo_call_id(index);
                    match (worktree.cargo_gate)(mode, index, &call_id) {
                        Ok(()) => events.push("dispatch_gate_allowed"),
                        Err(label) => return Err(Failure::deny(label)),
                    }
                    let outcome = match (worktree.cargo_run)(mode, index, &call_id) {
                        Ok(outcome) => outcome,
                        Err(label) => return Err(Failure::deny(label)),
                    };
                    events.push("repository_cargo");
                    if cancelled() {
                        return Err(Outcome::Cancelled.into());
                    }
                    if let Some(gate) = controls.continuation_gate.as_mut() {
                        match gate() {
                            Ok(()) => events.push("continuation_gate_allowed"),
                            Err(label) => {
                                return Err(Failure::Runtime {
                                    outcome: Outcome::HookFailed,
                                    reason: Some(label),
                                });
                            }
                        }
                    }
                    cargo_commands += 1;
                    dispatches += 1;
                    request.tools = if dispatches < max_turns {
                        offered_tools(&request.project_id, repository_enabled, patch_enabled)
                    } else {
                        Vec::new()
                    };
                    push_cargo_exchange(&mut request, call, text, &outcome)?;
                    events.push("provider_started");
                    let (next_turn, turn_usage) = receive(
                        provider(&request),
                        &cancelled,
                        repository_enabled,
                        parallel_refusal,
                        patch_enabled,
                    )?;
                    used.add(turn_usage);
                    match next_turn {
                        Turn::Text(answer) => return Ok(answer),
                        Turn::Tool(next) => turn = next,
                    }
                }
            }
        }
    })();
    finish_result(work, events, process_lifecycle)
}

/// Parse the `{"command":"build"|"test"}` arguments of the Cargo command tool.
fn parse_cargo_command(arguments: &serde_json::Value) -> Result<&'static str, &'static str> {
    let parsed: CargoCommandArgument =
        serde_json::from_value(arguments.clone()).map_err(|_| CARGO_INVALID)?;
    match parsed.command.as_str() {
        "build" => Ok("build"),
        "test" => Ok("test"),
        _ => Err(CARGO_INVALID),
    }
}

/// The worktree `Cargo.toml` must be a regular file inside the canonical
/// worktree root before the Cargo dispatch gate.
fn cargo_manifest_confined(root: &Path) -> Result<(), &'static str> {
    let root = std::fs::canonicalize(root).map_err(|_| CARGO_MANIFEST_MISSING)?;
    let manifest =
        std::fs::canonicalize(root.join("Cargo.toml")).map_err(|_| CARGO_MANIFEST_MISSING)?;
    if !manifest.starts_with(&root) {
        return Err(CARGO_MANIFEST_MISSING);
    }
    let metadata = std::fs::metadata(&manifest).map_err(|_| CARGO_MANIFEST_MISSING)?;
    if !metadata.is_file() {
        return Err(CARGO_MANIFEST_MISSING);
    }
    Ok(())
}

/// The assistant Cargo command tool call and its bounded result payload.
fn push_cargo_exchange(
    request: &mut ProviderRequest,
    call: MessageToolCall,
    text: String,
    outcome: &CargoCommandOutcome,
) -> Result<(), Failure> {
    let content = serde_json::to_string(outcome).map_err(|_| Outcome::InvalidStream)?;
    if content.len() > MAX_TOOL_RESULT_BYTES {
        return Err(Failure::deny(TOOL_RESULT_TOO_LARGE));
    }
    let id = call.id.clone();
    request.messages.push(Message {
        tool_calls: vec![call],
        ..Message::new(Role::Assistant, text)
    });
    request.messages.push(Message {
        tool_call_id: Some(id),
        ..Message::new(Role::Tool, content)
    });
    Ok(())
}

/// The assistant repository tool call and its bounded `tool` result payload.
fn push_patch_exchange(
    request: &mut ProviderRequest,
    call: MessageToolCall,
    text: String,
    outcome: &RepositoryPatchOutcome,
) -> Result<(), Failure> {
    let content = serde_json::to_string(outcome).map_err(|_| Outcome::InvalidStream)?;
    let id = call.id.clone();
    request.messages.push(Message {
        tool_calls: vec![call],
        ..Message::new(Role::Assistant, text)
    });
    request.messages.push(Message {
        tool_call_id: Some(id),
        ..Message::new(Role::Tool, content)
    });
    Ok(())
}

/// Continuation provider turn of the read-only report loop. It resumes from a
/// retained, already verified report citation without dispatching any tool:
/// the caller supplies the provider request with the goal only; the runtime
/// adds the instructions and a tool exchange carrying the retained citation
/// under a fixed tool-call id. The answer must cite that exact citation.
pub fn run_report_continuation<I: IntoIterator<Item = NormalizedEvent>>(
    mut request: ProviderRequest,
    report: &Citation,
    mut provider: impl FnMut(&ProviderRequest) -> I,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    let mut events = Vec::new();
    let work = (|| {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        request.tools.clear();
        request
            .messages
            .insert(0, report_instructions(&request.project_id));
        let call = MessageToolCall {
            id: RESUMED_TOOL_CALL_ID.into(),
            name: TOOL.into(),
            arguments: json!({"project": request.project_id}),
        };
        push_report_exchange(&mut request, call, String::new(), report)?;
        request
            .validate_bounds()
            .map_err(|_| Outcome::InvalidStream)?;
        continue_after_report(request, report, &mut provider, &cancelled, &mut events)
    })();
    finish_result(work, events, None)
}

/// Continuation provider turn after one confirmed repository-confined read. It
/// resumes from the retained read result without dispatching or reading
/// anything: the caller supplies the provider request with the goal only; the
/// runtime adds the repository instructions and the tool exchange under the
/// fixed call id `synread01`. The answer must be one non-empty plain-text turn.
pub fn run_repository_read_continuation<I: IntoIterator<Item = NormalizedEvent>>(
    request: ProviderRequest,
    read: &RepositoryRead,
    provider: impl FnMut(&ProviderRequest) -> I,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    run_repository_reads_continuation(
        request,
        &[RetainedRepositoryRead {
            call_id: RESUMED_TOOL_CALL_ID.into(),
            read: read.clone(),
        }],
        provider,
        cancelled,
    )
}

/// Continuation provider turn after confirmed repository-confined reads
/// (FT-01b). It resumes from the retained reads without dispatching or reading
/// anything: each read is replayed under its durable call ID as an assistant
/// `read_repository_file` call and matching `tool_call_id` `Role::Tool`
/// result in call order, with no tools and a required non-empty plain-text
/// answer.
pub fn run_repository_reads_continuation<I: IntoIterator<Item = NormalizedEvent>>(
    mut request: ProviderRequest,
    reads: &[RetainedRepositoryRead],
    mut provider: impl FnMut(&ProviderRequest) -> I,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    let mut events = Vec::new();
    let work = (|| {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        if reads.is_empty() {
            return Err(Outcome::InvalidStream.into());
        }
        for retained in reads {
            if retained.call_id.is_empty()
                || retained.call_id.len() > 128
                || !retained.call_id.bytes().all(|b| b.is_ascii_alphanumeric())
                || !retained.read.is_valid()
            {
                return Err(Outcome::InvalidStream.into());
            }
        }
        request.tools.clear();
        request
            .messages
            .insert(0, repository_instructions(&request.project_id));
        for retained in reads {
            let mut arguments = json!({"path": retained.read.path});
            if retained.read.offset > 0 {
                arguments["offset"] = json!(retained.read.offset);
            }
            let call = MessageToolCall {
                id: retained.call_id.clone(),
                name: READ_REPOSITORY_FILE_TOOL.into(),
                arguments,
            };
            push_repository_exchange(&mut request, call, String::new(), &retained.read)?;
        }
        request
            .validate_bounds()
            .map_err(|_| Outcome::InvalidStream)?;
        events.push("provider_started");
        let (turn, _) = receive(provider(&request), &cancelled, false, false, false)?;
        let Turn::Text(text) = turn else {
            return Err(Outcome::InvalidStream.into());
        };
        Ok(text)
    })();
    finish_result(work, events, None)
}

/// Continuation provider turn after one confirmed reversible worktree patch
/// (FT-04a). It resumes from the retained bounded patch result without
/// dispatching, applying or writing anything: the caller supplies the provider
/// request with the goal only; the runtime adds the worktree instructions and
/// the tool exchange under the fixed call id `synpatch01`. The answer must be
/// one non-empty plain-text turn.
pub fn run_repository_patch_continuation<I: IntoIterator<Item = NormalizedEvent>>(
    mut request: ProviderRequest,
    outcome: &RepositoryPatchOutcome,
    mut provider: impl FnMut(&ProviderRequest) -> I,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    let mut events = Vec::new();
    let work = (|| {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        if !outcome.is_valid() {
            return Err(Outcome::InvalidStream.into());
        }
        request.tools.clear();
        request
            .messages
            .insert(0, worktree_patch_instructions(&request.project_id));
        let changes: Vec<serde_json::Value> = outcome
            .changes
            .iter()
            .map(|change| json!({"path": change.path, "operation": change.kind.as_str()}))
            .collect();
        let call = MessageToolCall {
            id: RESUMED_PATCH_TOOL_CALL_ID.into(),
            name: APPLY_REPOSITORY_PATCH_TOOL.into(),
            arguments: json!({"changes": changes}),
        };
        let content = serde_json::to_string(outcome).map_err(|_| Outcome::InvalidStream)?;
        let id = call.id.clone();
        request.messages.push(Message {
            tool_calls: vec![call],
            ..Message::new(Role::Assistant, String::new())
        });
        request.messages.push(Message {
            tool_call_id: Some(id),
            ..Message::new(Role::Tool, content)
        });
        request
            .validate_bounds()
            .map_err(|_| Outcome::InvalidStream)?;
        events.push("provider_started");
        let (turn, _) = receive(provider(&request), &cancelled, false, false, false)?;
        let Turn::Text(text) = turn else {
            return Err(Outcome::InvalidStream.into());
        };
        Ok(text)
    })();
    finish_result(work, events, None)
}

/// Continuation provider turn after confirmed offline Cargo commands (FT-04b).
/// It resumes from the retained bounded command outcomes without dispatching
/// or running anything: each confirmed exchange is replayed under its durable
/// call id `syntestNN` as an assistant `run_cargo_command` call and matching
/// `tool_call_id` `Role::Tool` result in call order, with no tools and a
/// required non-empty plain-text answer.
pub fn run_cargo_continuation<I: IntoIterator<Item = NormalizedEvent>>(
    mut request: ProviderRequest,
    commands: &[RetainedCargoCommand],
    mut provider: impl FnMut(&ProviderRequest) -> I,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    let mut events = Vec::new();
    let work = (|| {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        if commands.is_empty() {
            return Err(Outcome::InvalidStream.into());
        }
        for retained in commands {
            if retained.call_id.is_empty()
                || retained.call_id.len() > 128
                || !retained
                    .call_id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric())
                || !retained.outcome.is_valid()
            {
                return Err(Outcome::InvalidStream.into());
            }
        }
        request.tools.clear();
        request
            .messages
            .insert(0, worktree_patch_instructions(&request.project_id));
        for retained in commands {
            let call = MessageToolCall {
                id: retained.call_id.clone(),
                name: RUN_CARGO_COMMAND_TOOL.into(),
                arguments: json!({"command": retained.outcome.command}),
            };
            let content =
                serde_json::to_string(&retained.outcome).map_err(|_| Outcome::InvalidStream)?;
            if content.len() > MAX_TOOL_RESULT_BYTES {
                return Err(Outcome::InvalidStream.into());
            }
            let id = call.id.clone();
            request.messages.push(Message {
                tool_calls: vec![call],
                ..Message::new(Role::Assistant, String::new())
            });
            request.messages.push(Message {
                tool_call_id: Some(id),
                ..Message::new(Role::Tool, content)
            });
        }
        request
            .validate_bounds()
            .map_err(|_| Outcome::InvalidStream)?;
        events.push("provider_started");
        let (turn, _) = receive(provider(&request), &cancelled, false, false, false)?;
        let Turn::Text(text) = turn else {
            return Err(Outcome::InvalidStream.into());
        };
        Ok(text)
    })();
    finish_result(work, events, None)
}

fn continue_after_report<I: IntoIterator<Item = NormalizedEvent>>(
    mut request: ProviderRequest,
    report: &Citation,
    provider: &mut impl FnMut(&ProviderRequest) -> I,
    cancelled: &impl Fn() -> bool,
    events: &mut Vec<&'static str>,
) -> Result<String, Failure> {
    events.push("provider_started");
    // JSON output mode keeps the answer free of code fences and prose.
    request.response_format = ResponseFormat::JsonObject;
    let (turn, _) = receive(provider(&request), cancelled, false, false, false)?;
    let Turn::Text(text) = turn else {
        return Err(Outcome::InvalidStream.into());
    };
    if Citation::parse(text.as_bytes()).as_ref() != Some(report) {
        return Err(Outcome::CitationMismatch.into());
    }
    Ok(format!(
        "`{}` failed at `{}:{}`.",
        report.test, report.file, report.line
    ))
}

fn finish_result(
    work: Result<String, Failure>,
    mut events: Vec<&'static str>,
    process_lifecycle: Option<(bool, bool)>,
) -> RunResult {
    let (outcome, answer, provider_error, denial_reason, wait_reason, terminal) = match work {
        Ok(answer) => (
            Outcome::Completed,
            Some(answer),
            None,
            None,
            None,
            "completed",
        ),
        Err(Failure::Runtime { outcome, reason }) => {
            let terminal = match outcome {
                Outcome::ToolDenied => "tool_denied",
                Outcome::Cancelled => "cancelled",
                Outcome::Waiting => "waiting",
                _ => "failed",
            };
            let (denial, wait) = match outcome {
                Outcome::ToolDenied | Outcome::HookFailed | Outcome::ReportUnavailable => {
                    (reason, None)
                }
                Outcome::Waiting => (None, reason),
                _ => (None, None),
            };
            (outcome, None, None, denial, wait, terminal)
        }
        Err(Failure::Provider {
            kind,
            retry_after_s,
            reset_at,
        }) => {
            let (outcome, terminal) = match kind {
                ErrorKind::RateLimited
                | ErrorKind::QuotaExhausted
                | ErrorKind::AuthExpired
                | ErrorKind::AuthRevoked => (Outcome::Waiting, "waiting"),
                ErrorKind::Cancelled => (Outcome::Cancelled, "cancelled"),
                _ => (Outcome::ProviderFailed, "failed"),
            };
            (
                outcome,
                None,
                Some((kind, retry_after_s, reset_at)),
                None,
                None,
                terminal,
            )
        }
    };
    events.push(terminal);
    let (provider_error, retry_after_s, reset_at) = provider_error
        .map_or((None, None, None), |(kind, retry, reset)| {
            (Some(kind), retry, reset)
        });
    RunResult {
        outcome,
        answer,
        events,
        provider_error,
        retry_after_s,
        reset_at,
        denial_reason,
        wait_reason,
        worker_started: process_lifecycle.map(|(started, _)| started),
        worker_stopped: process_lifecycle.map(|(_, stopped)| stopped),
    }
}

#[cfg(test)]
mod citation_source_tests {
    use super::{Citation, citation_declared_in};

    fn citation(test: &str, line: u32) -> Citation {
        Citation {
            test: test.into(),
            file: "src/validation.rs".into(),
            line,
        }
    }

    const SOURCE: &str = "mod tests {\n    #[test]\n    fn rejects_empty_name() {\n    }\n    pub async fn other_case() {}\r\n    fn rejects_empty_name_too() {}\n}\n";

    #[test]
    fn accepts_the_declaration_on_the_cited_line() {
        assert!(citation_declared_in(
            SOURCE,
            &citation("rejects_empty_name", 3)
        ));
        assert!(citation_declared_in(
            SOURCE,
            &citation("validation::tests::rejects_empty_name", 3)
        ));
        assert!(citation_declared_in(SOURCE, &citation("other_case", 5)));
    }

    #[test]
    fn refuses_neighbouring_lines_prefixes_and_missing_lines() {
        assert!(!citation_declared_in(
            SOURCE,
            &citation("rejects_empty_name", 2)
        ));
        assert!(!citation_declared_in(
            SOURCE,
            &citation("rejects_empty_name", 4)
        ));
        assert!(!citation_declared_in(SOURCE, &citation("rejects_empty", 3)));
        assert!(!citation_declared_in(
            SOURCE,
            &citation("rejects_empty_name", 6)
        ));
        assert!(!citation_declared_in(
            SOURCE,
            &citation("rejects_empty_name", 99)
        ));
        assert!(!citation_declared_in(
            SOURCE,
            &citation("rejects_empty_name", 0)
        ));
        assert!(!citation_declared_in(SOURCE, &citation("tests::", 3)));
        assert!(!citation_declared_in(
            "// fn rejects_empty_name() is the cited test\n",
            &citation("rejects_empty_name", 1)
        ));
        assert!(!citation_declared_in(
            "",
            &citation("rejects_empty_name", 1)
        ));
    }
}

#[cfg(test)]
mod turn_bound_tests {
    use super::*;

    fn done(stop_reason: &str) -> NormalizedEvent {
        NormalizedEvent::Done {
            stop_reason: stop_reason.into(),
            provider_request_id: None,
        }
    }

    fn outcome(events: Vec<NormalizedEvent>) -> Option<Outcome> {
        match receive(events, &|| false, false, false, false) {
            Ok(_) => None,
            Err(Failure::Runtime { outcome, .. }) => Some(outcome),
            Err(Failure::Provider { .. }) => Some(Outcome::ProviderFailed),
        }
    }

    fn reasoning(count: usize, text: &str) -> Vec<NormalizedEvent> {
        let mut events = vec![NormalizedEvent::ReasoningDelta { text: text.into() }; count];
        events.push(NormalizedEvent::TextDelta { text: "ok".into() });
        events.push(done("stop"));
        events
    }

    #[test]
    fn fragments_are_bounded_by_bytes_not_by_count() {
        assert_eq!(outcome(reasoning(10_000, "x")), None);
        assert_eq!(
            outcome(reasoning(2, &"x".repeat(MAX_TEXT_BYTES / 2 + 1))),
            Some(Outcome::InvalidStream)
        );
        assert_eq!(
            outcome(reasoning(MAX_TEXT_BYTES + 1, "")),
            Some(Outcome::InvalidStream)
        );
    }

    #[test]
    fn structural_events_stay_bounded_by_count() {
        let usage = NormalizedEvent::Usage {
            input_tokens: None,
            output_tokens: None,
            total_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: None,
            source: impkeeper_providers::contract::UsageSource::Unknown,
            cost: None,
        };
        let mut events = vec![usage; MAX_EVENTS_PER_TURN];
        events.insert(0, NormalizedEvent::TextDelta { text: "ok".into() });
        events.push(done("stop"));
        assert_eq!(outcome(events), Some(Outcome::InvalidStream));
    }
}

#[cfg(test)]
mod resident_tests {
    use super::*;

    #[test]
    fn resident_sample_ignores_missing_and_exited_processes() {
        let mut child = Command::new("/bin/true").spawn().expect("child process");
        let pid = child.id();
        let _ = child.wait();
        // An exited and reaped process has no `/proc` sample: never over its
        // limit, even with a zero resident limit.
        assert_eq!(resident_kb(pid), None);
        assert!(!resident_exceeded(pid, 0));
        assert_eq!(resident_kb(0), None);
        assert!(!resident_exceeded(0, 0));

        // A live process has a readable sample above a zero limit and below a
        // generous one.
        let self_pid = std::process::id();
        assert!(resident_kb(self_pid).is_some_and(|kb| kb > 0));
        assert!(resident_exceeded(self_pid, 0));
        assert!(!resident_exceeded(
            self_pid,
            DEFAULT_WORKER_RESIDENT_MEMORY_MB
        ));

        // Zero fields normalize to the host defaults, never a zero limit.
        assert_eq!(
            WorkerLimits {
                address_space_mb: 0,
                cpu_seconds: 0,
                resident_memory_mb: 0,
            }
            .normalized(),
            WorkerLimits::host_default()
        );
        assert_eq!(
            WorkerLimits::host_default().resident_memory_mb,
            DEFAULT_WORKER_RESIDENT_MEMORY_MB
        );
        assert_eq!(
            WorkerLimits {
                address_space_mb: 128,
                cpu_seconds: 1,
                resident_memory_mb: 0,
            }
            .normalized()
            .resident_memory_mb,
            DEFAULT_WORKER_RESIDENT_MEMORY_MB
        );
    }
}

#[cfg(test)]
mod repository_tool_tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TempProject {
        root: PathBuf,
    }

    impl TempProject {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::SeqCst);
            let root =
                std::env::temp_dir().join(format!("impkeeper-ft01-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("temp project root");
            Self { root }
        }

        fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
            let path = self.root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("temp parent");
            }
            std::fs::write(&path, bytes).expect("temp file");
            path
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn request() -> ProviderRequest {
        ProviderRequest {
            project_id: "project-a".into(),
            task_id: "task-1".into(),
            model_id: "fixture-model".into(),
            model_version: "1".into(),
            messages: vec![Message::new(Role::User, "Read a repository file")],
            tools: Vec::new(),
            response_format: ResponseFormat::Text,
            modalities: Vec::new(),
            max_output_tokens: Some(64),
            stream: true,
            effort: None,
            metadata: Default::default(),
        }
    }

    fn done(reason: &str) -> NormalizedEvent {
        NormalizedEvent::Done {
            stop_reason: reason.into(),
            provider_request_id: None,
        }
    }

    fn repository_call(id: &str, path: &str) -> Vec<NormalizedEvent> {
        vec![
            NormalizedEvent::TextDelta {
                text: "Reading the file.".into(),
            },
            NormalizedEvent::ToolCall {
                id: id.into(),
                name: READ_REPOSITORY_FILE_TOOL.into(),
                arguments_json: json!({"path": path}),
            },
            done("tool_use"),
        ]
    }

    fn report_call() -> Vec<NormalizedEvent> {
        vec![
            NormalizedEvent::ToolCall {
                id: "report-1".into(),
                name: TOOL.into(),
                arguments_json: json!({"project": "project-a"}),
            },
            done("tool_use"),
        ]
    }

    fn text_turn(text: &str) -> Vec<NormalizedEvent> {
        vec![
            NormalizedEvent::TextDelta { text: text.into() },
            done("stop"),
        ]
    }

    fn citation_turn() -> Vec<NormalizedEvent> {
        text_turn(r#"{"test":"rejects_empty_name","file":"src/validation.rs","line":27}"#)
    }

    fn controls(
        gate: Option<Box<dyn FnMut() -> Result<(), &'static str>>>,
    ) -> DispatchControls<'static> {
        DispatchControls {
            isolation_required: false,
            isolation_satisfied: true,
            approval: None,
            credential: None,
            dispatch_gate: gate,
            report_read: None,
            continuation_gate: None,
            deadline: None,
            clock: None,
            budget_remaining: None,
        }
    }

    type ScriptedTurns = Arc<Mutex<VecDeque<Vec<NormalizedEvent>>>>;
    type SeenRequests = Arc<Mutex<Vec<ProviderRequest>>>;

    fn scripted(turns: Vec<Vec<NormalizedEvent>>) -> (ScriptedTurns, SeenRequests) {
        (
            Arc::new(Mutex::new(VecDeque::from(turns))),
            Arc::new(Mutex::new(Vec::new())),
        )
    }

    fn provider(
        turns: ScriptedTurns,
        seen: SeenRequests,
    ) -> impl FnMut(&ProviderRequest) -> Vec<NormalizedEvent> {
        move |request| {
            seen.lock().expect("seen").push(request.clone());
            turns.lock().expect("turns").pop_front().unwrap_or_default()
        }
    }

    #[test]
    fn repository_read_tool_turn_replays_result_and_completes() {
        let project = TempProject::new();
        project.write("src/validation.rs", b"fn rejects_empty_name() {\n}\n");
        let (turns, seen) = scripted(vec![
            repository_call("call-repo-1", "src/validation.rs"),
            text_turn("The file declares rejects_empty_name."),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let hook_read = Arc::new(Mutex::new(None::<RepositoryRead>));
        let hook_record = hook_read.clone();
        let result = run_tool_turn_loop(
            request(),
            &PolicyEngine::new(),
            controls(Some(Box::new(move || {
                gate_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }))),
            &project.root,
            Box::new(move |read: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                *hook_record.lock().expect("hook") = Some(read.clone());
                Ok(())
            }),
            provider(turns, seen.clone()),
            ToolJob::InProcess(Box::new(|ctx| {
                ctx.started();
                None
            })),
            || false,
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(
            result.answer.as_deref(),
            Some("The file declares rejects_empty_name.")
        );
        assert_eq!(
            result.events,
            vec![
                "provider_started",
                "dispatch_gate_allowed",
                "repository_read",
                "repository_read_recorded",
                "provider_started",
                "completed",
            ]
        );
        assert_eq!(gate_calls.load(Ordering::SeqCst), 1);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            *hook_read.lock().expect("hook"),
            Some(RepositoryRead {
                path: "src/validation.rs".into(),
                content: "fn rejects_empty_name() {\n}\n".into(),
                ..Default::default()
            })
        );
        let seen = seen.lock().expect("seen");
        assert_eq!(seen.len(), 2);
        let first_tools: Vec<&str> = seen[0].tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(first_tools, vec![TOOL, READ_REPOSITORY_FILE_TOOL]);
        assert!(seen[0].messages[0].content.contains(TOOL));
        assert!(
            seen[0].messages[0]
                .content
                .contains(READ_REPOSITORY_FILE_TOOL)
        );
        assert!(seen[0].messages[0].content.contains("plain text"));
        let second = &seen[1];
        assert!(second.tools.is_empty());
        assert_eq!(second.response_format, ResponseFormat::Text);
        let roles: Vec<Role> = second.messages.iter().map(|m| m.role).collect();
        assert_eq!(
            roles,
            vec![Role::System, Role::User, Role::Assistant, Role::Tool]
        );
        let assistant = &second.messages[2];
        assert_eq!(assistant.tool_calls.len(), 1);
        assert_eq!(assistant.tool_calls[0].id, "call-repo-1");
        assert_eq!(assistant.tool_calls[0].name, READ_REPOSITORY_FILE_TOOL);
        assert_eq!(assistant.content, "Reading the file.");
        let tool = &second.messages[3];
        assert_eq!(tool.tool_call_id.as_deref(), Some("call-repo-1"));
        let payload: RepositoryRead =
            serde_json::from_str(&tool.content).expect("tool result payload");
        assert_eq!(payload.path, "src/validation.rs");
        assert_eq!(payload.content, "fn rejects_empty_name() {\n}\n");
    }

    #[test]
    fn report_tool_exchange_unchanged_when_repository_tool_is_offered() {
        let project = TempProject::new();
        let (turns, seen) = scripted(vec![report_call(), citation_turn()]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let repo_hook_calls = Arc::new(AtomicU32::new(0));
        let repo_hook_counter = repo_hook_calls.clone();
        let report_hooks = Arc::new(AtomicU32::new(0));
        let report_counter = report_hooks.clone();
        let mut controls = controls(Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })));
        controls.report_read = Some(Box::new(move |_: &Citation| {
            report_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        let result = run_tool_turn_loop(
            request(),
            &PolicyEngine::new(),
            controls,
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                repo_hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            ToolJob::InProcess(Box::new(|ctx| {
                ctx.started();
                Some(
                    br#"{"test":"rejects_empty_name","file":"src/validation.rs","line":27}"#
                        .to_vec(),
                )
            })),
            || false,
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(
            result.answer.as_deref(),
            Some("`rejects_empty_name` failed at `src/validation.rs:27`.")
        );
        assert_eq!(
            result.events,
            vec![
                "provider_started",
                "dispatch_gate_allowed",
                "report_read",
                "report_recorded",
                "provider_started",
                "completed",
            ]
        );
        assert_eq!(gate_calls.load(Ordering::SeqCst), 1);
        assert_eq!(report_hooks.load(Ordering::SeqCst), 1);
        assert_eq!(repo_hook_calls.load(Ordering::SeqCst), 0);
        let seen = seen.lock().expect("seen");
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].response_format, ResponseFormat::JsonObject);
        assert_eq!(
            seen[1].messages[3].tool_call_id.as_deref(),
            Some("report-1")
        );
    }

    #[test]
    fn repository_path_refusals_run_before_the_dispatch_gate() {
        let project = TempProject::new();
        project.write("src/validation.rs", b"fn rejects_empty_name() {}\n");
        std::fs::create_dir_all(project.root.join("src")).expect("src dir");
        project.write("oversize.txt", &vec![b'a'; MAX_REPOSITORY_READ_BYTES + 1]);
        let outside = TempProject::new();
        let secret = outside.write("secret.txt", b"OUTSIDE_SECRET_CANARY");
        std::os::unix::fs::symlink(&secret, project.root.join("escape.txt")).expect("symlink");
        let long_path = format!("{}.rs", "a".repeat(MAX_REPOSITORY_PATH_CHARS));
        for (path, label) in [
            ("/etc/passwd", READ_PATH_INVALID),
            ("../secret.txt", READ_PATH_INVALID),
            ("src/./validation.rs", READ_PATH_INVALID),
            ("escape.txt", READ_PATH_OUTSIDE_ROOT),
            ("src/missing.rs", READ_FILE_MISSING),
            ("src", READ_NOT_A_FILE),
            ("oversize.txt", READ_FILE_TOO_LARGE),
            (long_path.as_str(), READ_PATH_INVALID),
        ] {
            let (turns, seen) = scripted(vec![
                repository_call("call-repo-1", path),
                text_turn("should not be reached"),
            ]);
            let gate_calls = Arc::new(AtomicU32::new(0));
            let gate_counter = gate_calls.clone();
            let hook_calls = Arc::new(AtomicU32::new(0));
            let hook_counter = hook_calls.clone();
            let result = run_tool_turn_loop(
                request(),
                &PolicyEngine::new(),
                controls(Some(Box::new(move || {
                    gate_counter.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }))),
                &project.root,
                Box::new(move |_: &RepositoryRead| {
                    hook_counter.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }),
                provider(turns, seen.clone()),
                ToolJob::InProcess(Box::new(|ctx| {
                    ctx.started();
                    None
                })),
                || false,
            );
            assert_eq!(result.outcome, Outcome::ToolDenied, "path {path}");
            assert_eq!(result.denial_reason, Some(label), "path {path}");
            assert_eq!(result.events, vec!["provider_started", "tool_denied"]);
            assert_eq!(gate_calls.load(Ordering::SeqCst), 0, "path {path}");
            assert_eq!(hook_calls.load(Ordering::SeqCst), 0, "path {path}");
            assert_eq!(seen.lock().expect("seen").len(), 1, "path {path}");
            assert!(result.answer.is_none());
            let rendered = serde_json::to_string(&result).expect("result json");
            assert!(!rendered.contains("OUTSIDE_SECRET_CANARY"));
        }
    }

    #[test]
    fn repository_invalid_argument_is_refused_before_the_dispatch_gate() {
        let project = TempProject::new();
        for arguments in [
            json!({}),
            json!({"path": 7}),
            json!({"path": "a", "extra": 1}),
        ] {
            let (turns_events, seen) = {
                let turn = vec![
                    NormalizedEvent::ToolCall {
                        id: "call-repo-1".into(),
                        name: READ_REPOSITORY_FILE_TOOL.into(),
                        arguments_json: arguments.clone(),
                    },
                    done("tool_use"),
                ];
                let (turns, seen) = scripted(vec![turn, text_turn("unused")]);
                (turns, seen)
            };
            let gate_calls = Arc::new(AtomicU32::new(0));
            let gate_counter = gate_calls.clone();
            let result = run_tool_turn_loop(
                request(),
                &PolicyEngine::new(),
                controls(Some(Box::new(move || {
                    gate_counter.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }))),
                &project.root,
                Box::new(|_: &RepositoryRead| Ok(())),
                provider(turns_events, seen.clone()),
                ToolJob::InProcess(Box::new(|ctx| {
                    ctx.started();
                    None
                })),
                || false,
            );
            assert_eq!(result.outcome, Outcome::ToolDenied, "{arguments}");
            assert_eq!(result.denial_reason, Some(READ_PATH_INVALID), "{arguments}");
            assert_eq!(gate_calls.load(Ordering::SeqCst), 0, "{arguments}");
            assert_eq!(seen.lock().expect("seen").len(), 1, "{arguments}");
        }
    }

    #[test]
    fn repository_binary_content_is_refused_after_dispatch_without_continuation() {
        let project = TempProject::new();
        project.write("binary.txt", b"text\0with nul");
        let (turns, seen) = scripted(vec![
            repository_call("call-repo-1", "binary.txt"),
            text_turn("should not be reached"),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let result = run_tool_turn_loop(
            request(),
            &PolicyEngine::new(),
            controls(Some(Box::new(move || {
                gate_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }))),
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            ToolJob::InProcess(Box::new(|ctx| {
                ctx.started();
                None
            })),
            || false,
        );
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some(READ_FILE_BINARY));
        assert_eq!(
            result.events,
            vec!["provider_started", "dispatch_gate_allowed", "tool_denied"]
        );
        assert_eq!(gate_calls.load(Ordering::SeqCst), 1);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 0);
        assert_eq!(seen.lock().expect("seen").len(), 1);
        assert!(result.answer.is_none());
    }

    #[test]
    fn repository_dispatch_gate_denial_blocks_before_read_and_continuation() {
        let project = TempProject::new();
        project.write("src/validation.rs", b"PROJECT_CANARY_CONTENT");
        let (turns, seen) = scripted(vec![
            repository_call("call-repo-1", "src/validation.rs"),
            text_turn("should not be reached"),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let result = run_tool_turn_loop(
            request(),
            &PolicyEngine::new(),
            controls(Some(Box::new(move || {
                gate_counter.fetch_add(1, Ordering::SeqCst);
                Err("emergency_stop_active")
            }))),
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            ToolJob::InProcess(Box::new(|ctx| {
                ctx.started();
                None
            })),
            || false,
        );
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some("emergency_stop_active"));
        assert_eq!(result.events, vec!["provider_started", "tool_denied"]);
        assert_eq!(gate_calls.load(Ordering::SeqCst), 1);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 0);
        assert_eq!(seen.lock().expect("seen").len(), 1);
        assert!(result.answer.is_none());
        let rendered = serde_json::to_string(&result).expect("result json");
        assert!(!rendered.contains("PROJECT_CANARY_CONTENT"));
    }

    #[test]
    fn second_tool_call_after_one_dispatch_refuses_tool_turn_limit() {
        let project = TempProject::new();
        project.write("src/validation.rs", b"fn rejects_empty_name() {}\n");
        let (turns, seen) = scripted(vec![
            repository_call("call-repo-1", "src/validation.rs"),
            repository_call("call-repo-2", "src/validation.rs"),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let result = run_tool_turn_loop(
            request(),
            &PolicyEngine::new(),
            controls(Some(Box::new(move || {
                gate_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }))),
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            ToolJob::InProcess(Box::new(|ctx| {
                ctx.started();
                None
            })),
            || false,
        );
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some(TOOL_TURN_LIMIT));
        assert_eq!(
            result.events,
            vec![
                "provider_started",
                "dispatch_gate_allowed",
                "repository_read",
                "repository_read_recorded",
                "provider_started",
                "tool_denied",
            ]
        );
        assert_eq!(gate_calls.load(Ordering::SeqCst), 1);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
        assert_eq!(seen.lock().expect("seen").len(), 2);
    }

    #[test]
    fn repository_continuation_replays_retained_read_without_dispatch() {
        let read = RepositoryRead {
            path: "src/validation.rs".into(),
            content: "fn rejects_empty_name() {}\n".into(),
            ..Default::default()
        };
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_ref = seen.clone();
        let result = run_repository_read_continuation(
            request(),
            &read,
            move |provider_request| {
                seen_ref
                    .lock()
                    .expect("seen")
                    .push(provider_request.clone());
                text_turn("The file declares rejects_empty_name.")
            },
            || false,
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(
            result.answer.as_deref(),
            Some("The file declares rejects_empty_name.")
        );
        assert_eq!(result.events, vec!["provider_started", "completed"]);
        let seen = seen.lock().expect("seen");
        assert_eq!(seen.len(), 1);
        let continued = &seen[0];
        assert!(continued.tools.is_empty());
        assert_eq!(continued.response_format, ResponseFormat::Text);
        let roles: Vec<Role> = continued.messages.iter().map(|m| m.role).collect();
        assert_eq!(
            roles,
            vec![Role::System, Role::User, Role::Assistant, Role::Tool]
        );
        let assistant = &continued.messages[2];
        assert_eq!(assistant.tool_calls[0].id, RESUMED_TOOL_CALL_ID);
        assert_eq!(assistant.tool_calls[0].name, READ_REPOSITORY_FILE_TOOL);
        assert_eq!(
            assistant.tool_calls[0].arguments,
            json!({"path": read.path})
        );
        assert_eq!(
            continued.messages[3].tool_call_id.as_deref(),
            Some(RESUMED_TOOL_CALL_ID)
        );
        assert_eq!(
            continued.messages[3].content,
            serde_json::to_string(&read).expect("read json")
        );
        let tool_turn_result = run_repository_read_continuation(
            request(),
            &read,
            |_| repository_call("call-repo-1", "src/validation.rs"),
            || false,
        );
        assert_eq!(tool_turn_result.outcome, Outcome::InvalidStream);
        assert!(tool_turn_result.answer.is_none());
    }
}

#[cfg(test)]
mod multi_read_tool_tests {
    use super::*;
    use serde_json::Value;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

    struct TempProject {
        root: PathBuf,
    }

    impl TempProject {
        fn new() -> Self {
            let id = NEXT_DIR.fetch_add(1, Ordering::SeqCst);
            let root =
                std::env::temp_dir().join(format!("impkeeper-ft01b-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).expect("temp project root");
            Self { root }
        }

        fn write(&self, relative: &str, bytes: &[u8]) -> PathBuf {
            let path = self.root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("temp parent");
            }
            std::fs::write(&path, bytes).expect("temp file");
            path
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn request() -> ProviderRequest {
        ProviderRequest {
            project_id: "project-a".into(),
            task_id: "task-1".into(),
            model_id: "fixture-model".into(),
            model_version: "1".into(),
            messages: vec![Message::new(Role::User, "Read repository files")],
            tools: Vec::new(),
            response_format: ResponseFormat::Text,
            modalities: Vec::new(),
            max_output_tokens: Some(64),
            stream: true,
            effort: None,
            metadata: Default::default(),
        }
    }

    fn done(reason: &str) -> NormalizedEvent {
        NormalizedEvent::Done {
            stop_reason: reason.into(),
            provider_request_id: None,
        }
    }

    fn usage_event(total: Option<u64>, cost: Option<f64>) -> NormalizedEvent {
        NormalizedEvent::Usage {
            input_tokens: None,
            output_tokens: None,
            total_tokens: total,
            cache_read_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: None,
            source: impkeeper_providers::contract::UsageSource::Reported,
            cost: cost.map(|amount| impkeeper_providers::contract::CostEstimate {
                amount,
                currency: "USD".into(),
                source: impkeeper_providers::contract::UsageSource::Reported,
            }),
        }
    }

    fn tool_turn(
        id: &str,
        arguments: Value,
        usage: Option<NormalizedEvent>,
    ) -> Vec<NormalizedEvent> {
        let mut events = vec![
            NormalizedEvent::TextDelta {
                text: "Reading.".into(),
            },
            NormalizedEvent::ToolCall {
                id: id.into(),
                name: READ_REPOSITORY_FILE_TOOL.into(),
                arguments_json: arguments,
            },
        ];
        if let Some(usage) = usage {
            events.push(usage);
        }
        events.push(done("tool_use"));
        events
    }

    fn text_turn(text: &str) -> Vec<NormalizedEvent> {
        vec![
            NormalizedEvent::TextDelta { text: text.into() },
            done("stop"),
        ]
    }

    fn controls() -> DispatchControls<'static> {
        DispatchControls {
            isolation_required: false,
            isolation_satisfied: true,
            approval: None,
            credential: None,
            dispatch_gate: None,
            report_read: None,
            continuation_gate: None,
            deadline: None,
            clock: None,
            budget_remaining: None,
        }
    }

    type ScriptedTurns = Arc<Mutex<VecDeque<Vec<NormalizedEvent>>>>;
    type SeenRequests = Arc<Mutex<Vec<ProviderRequest>>>;

    fn scripted(turns: Vec<Vec<NormalizedEvent>>) -> (ScriptedTurns, SeenRequests) {
        (
            Arc::new(Mutex::new(VecDeque::from(turns))),
            Arc::new(Mutex::new(Vec::new())),
        )
    }

    fn provider(
        turns: ScriptedTurns,
        seen: SeenRequests,
    ) -> impl FnMut(&ProviderRequest) -> Vec<NormalizedEvent> {
        move |request| {
            seen.lock().expect("seen").push(request.clone());
            turns.lock().expect("turns").pop_front().unwrap_or_default()
        }
    }

    fn empty_job() -> ToolJob {
        ToolJob::InProcess(Box::new(|ctx| {
            ctx.started();
            None
        }))
    }

    #[test]
    fn multi_read_loop_replays_several_reads_with_matching_call_ids() {
        let project = TempProject::new();
        project.write("a.txt", b"alpha\n");
        project.write("b.txt", b"beta-content\n");
        let (turns, seen) = scripted(vec![
            tool_turn("c1", json!({"path": "a.txt"}), None),
            tool_turn("c2", json!({"path": "b.txt"}), None),
            text_turn("Both files were read."),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let reads = Arc::new(Mutex::new(Vec::new()));
        let read_record = reads.clone();
        let mut controls = controls();
        controls.dispatch_gate = Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        let result = run_repository_read_loop(
            request(),
            &PolicyEngine::new(),
            controls,
            &project.root,
            Box::new(move |read: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                read_record.lock().expect("reads").push(read.clone());
                Ok(())
            }),
            provider(turns, seen.clone()),
            empty_job(),
            || false,
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(result.answer.as_deref(), Some("Both files were read."));
        assert_eq!(gate_calls.load(Ordering::SeqCst), 2);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 2);
        let reads = reads.lock().expect("reads");
        assert_eq!(reads.len(), 2);
        assert_eq!(reads[0].path, "a.txt");
        assert_eq!(reads[0].content, "alpha\n");
        assert_eq!(reads[1].path, "b.txt");
        assert_eq!(reads[1].content, "beta-content\n");
        let seen = seen.lock().expect("seen");
        assert_eq!(seen.len(), 3);
        for request in seen.iter() {
            let names: Vec<&str> = request.tools.iter().map(|t| t.name.as_str()).collect();
            assert_eq!(names, vec![TOOL, READ_REPOSITORY_FILE_TOOL]);
        }
        let second = &seen[1];
        let roles: Vec<Role> = second.messages.iter().map(|m| m.role).collect();
        assert_eq!(
            roles,
            vec![Role::System, Role::User, Role::Assistant, Role::Tool]
        );
        assert_eq!(second.messages[2].tool_calls[0].id, "c1");
        assert_eq!(second.messages[3].tool_call_id.as_deref(), Some("c1"));
        let third = &seen[2];
        let roles: Vec<Role> = third.messages.iter().map(|m| m.role).collect();
        assert_eq!(
            roles,
            vec![
                Role::System,
                Role::User,
                Role::Assistant,
                Role::Tool,
                Role::Assistant,
                Role::Tool
            ]
        );
        assert_eq!(third.messages[2].tool_calls[0].id, "c1");
        assert_eq!(third.messages[3].tool_call_id.as_deref(), Some("c1"));
        assert_eq!(third.messages[4].tool_calls[0].id, "c2");
        assert_eq!(third.messages[5].tool_call_id.as_deref(), Some("c2"));
        let payload: RepositoryRead =
            serde_json::from_str(&third.messages[5].content).expect("second read payload");
        assert_eq!(payload.content, "beta-content\n");
        assert!(!payload.truncated);
    }

    #[test]
    fn multi_read_loop_turn_cap_refuses_fifth_call_before_dispatch() {
        let project = TempProject::new();
        project.write("a.txt", b"alpha\n");
        let (turns, seen) = scripted(vec![
            tool_turn("c1", json!({"path": "a.txt"}), None),
            tool_turn("c2", json!({"path": "a.txt"}), None),
            tool_turn("c3", json!({"path": "a.txt"}), None),
            tool_turn("c4", json!({"path": "a.txt"}), None),
            tool_turn("c5", json!({"path": "/etc/passwd"}), None),
            text_turn("unused"),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let mut controls = controls();
        controls.dispatch_gate = Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        let result = run_repository_read_loop(
            request(),
            &PolicyEngine::new(),
            controls,
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            empty_job(),
            || false,
        );
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some(TOOL_TURN_LIMIT));
        assert_eq!(gate_calls.load(Ordering::SeqCst), 4);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 4);
        assert_eq!(seen.lock().expect("seen").len(), 5);
        let rendered = serde_json::to_string(&result).expect("result json");
        assert!(!rendered.contains("alpha"));
    }

    #[test]
    fn multi_read_loop_budget_exhaustion_refuses_before_read_with_positive_control() {
        let project = TempProject::new();
        project.write("a.txt", b"BUDGET_CANARY_CONTENT");
        for (label, first_usage) in [
            ("tokens", usage_event(Some(MAX_TOOL_LOOP_TOKENS), None)),
            (
                "cost",
                usage_event(None, Some(MAX_TOOL_LOOP_COST_MICROS as f64 / 1_000_000.0)),
            ),
        ] {
            let (turns, seen) = scripted(vec![
                tool_turn("c1", json!({"path": "a.txt"}), Some(first_usage)),
                tool_turn("c2", json!({"path": "a.txt"}), None),
                text_turn("unused"),
            ]);
            let gate_calls = Arc::new(AtomicU32::new(0));
            let gate_counter = gate_calls.clone();
            let hook_calls = Arc::new(AtomicU32::new(0));
            let hook_counter = hook_calls.clone();
            let mut controls = controls();
            controls.dispatch_gate = Some(Box::new(move || {
                gate_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }));
            let result = run_repository_read_loop(
                request(),
                &PolicyEngine::new(),
                controls,
                &project.root,
                Box::new(move |_: &RepositoryRead| {
                    hook_counter.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }),
                provider(turns, seen.clone()),
                empty_job(),
                || false,
            );
            assert_eq!(result.outcome, Outcome::ToolDenied, "{label}");
            assert_eq!(result.denial_reason, Some(TOOL_LOOP_BUDGET), "{label}");
            assert_eq!(gate_calls.load(Ordering::SeqCst), 0, "{label}");
            assert_eq!(hook_calls.load(Ordering::SeqCst), 0, "{label}");
            assert_eq!(seen.lock().expect("seen").len(), 1, "{label}");
            assert!(result.answer.is_none(), "{label}");
            let rendered = serde_json::to_string(&result).expect("result json");
            assert!(!rendered.contains("BUDGET_CANARY_CONTENT"), "{label}");
        }
        // Positive control: usage strictly below both budgets dispatches.
        let (turns, seen) = scripted(vec![
            tool_turn(
                "c1",
                json!({"path": "a.txt"}),
                Some(usage_event(Some(MAX_TOOL_LOOP_TOKENS - 1), Some(0.04))),
            ),
            text_turn("Read under budget."),
        ]);
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let result = run_repository_read_loop(
            request(),
            &PolicyEngine::new(),
            controls(),
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            empty_job(),
            || false,
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(result.answer.as_deref(), Some("Read under budget."));
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
        assert_eq!(seen.lock().expect("seen").len(), 2);
    }

    #[test]
    fn tool_loop_budget_remaining_refuses_via_policy_before_gate_with_positive_control() {
        let project = TempProject::new();
        project.write("a.txt", b"BUDGET_REMAINING_CANARY");
        let (turns, seen) = scripted(vec![
            tool_turn("c1", json!({"path": "a.txt"}), None),
            text_turn("unused"),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let mut exhausted = controls();
        exhausted.budget_remaining = Some(0);
        exhausted.dispatch_gate = Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        let result = run_repository_read_loop(
            request(),
            &PolicyEngine::new(),
            exhausted,
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            empty_job(),
            || false,
        );
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some("budget_exhausted"));
        assert_eq!(gate_calls.load(Ordering::SeqCst), 0);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 0);
        assert_eq!(seen.lock().expect("seen").len(), 1);
        let rendered = serde_json::to_string(&result).expect("result json");
        assert!(!rendered.contains("BUDGET_REMAINING_CANARY"));

        // Positive control: remaining budget above usage dispatches once.
        let (turns, seen) = scripted(vec![
            tool_turn("c1", json!({"path": "a.txt"}), None),
            text_turn("Read under remaining budget."),
        ]);
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let mut within = controls();
        within.budget_remaining = Some(1);
        let result = run_repository_read_loop(
            request(),
            &PolicyEngine::new(),
            within,
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            empty_job(),
            || false,
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(
            result.answer.as_deref(),
            Some("Read under remaining budget.")
        );
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn parallel_tool_calls_refuse_whole_turn_with_zero_effects() {
        let project = TempProject::new();
        project.write("a.txt", b"PARALLEL_CANARY_CONTENT");
        let (turns, seen) = scripted(vec![
            vec![
                NormalizedEvent::ToolCall {
                    id: "c1".into(),
                    name: READ_REPOSITORY_FILE_TOOL.into(),
                    arguments_json: json!({"path": "a.txt"}),
                },
                NormalizedEvent::ToolCall {
                    id: "c2".into(),
                    name: READ_REPOSITORY_FILE_TOOL.into(),
                    arguments_json: json!({"path": "a.txt"}),
                },
                done("tool_use"),
            ],
            text_turn("unused"),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let mut controls = controls();
        controls.dispatch_gate = Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        let result = run_repository_read_loop(
            request(),
            &PolicyEngine::new(),
            controls,
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            empty_job(),
            || false,
        );
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some(PARALLEL_TOOL_CALLS));
        assert_eq!(result.events, vec!["provider_started", "tool_denied"]);
        assert_eq!(gate_calls.load(Ordering::SeqCst), 0);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 0);
        assert_eq!(seen.lock().expect("seen").len(), 1);
        let rendered = serde_json::to_string(&result).expect("result json");
        assert!(!rendered.contains("PARALLEL_CANARY_CONTENT"));
    }

    fn run_one_read(
        project: &TempProject,
        arguments: Value,
    ) -> (
        RunResult,
        u32,
        u32,
        Option<RepositoryRead>,
        Vec<ProviderRequest>,
    ) {
        let (turns, seen) = scripted(vec![
            tool_turn("c1", arguments, None),
            text_turn("should not be reached"),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let read_slot = Arc::new(Mutex::new(None::<RepositoryRead>));
        let read_record = read_slot.clone();
        let mut controls = controls();
        controls.dispatch_gate = Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        let result = run_repository_read_loop(
            request(),
            &PolicyEngine::new(),
            controls,
            &project.root,
            Box::new(move |read: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                *read_record.lock().expect("read") = Some(read.clone());
                Ok(())
            }),
            provider(turns, seen.clone()),
            empty_job(),
            || false,
        );
        let seen = seen.lock().expect("seen").clone();
        (
            result,
            gate_calls.load(Ordering::SeqCst),
            hook_calls.load(Ordering::SeqCst),
            read_slot.lock().expect("read").clone(),
            seen,
        )
    }

    #[test]
    fn bounded_range_reads_respect_bounds_and_honest_flags() {
        let project = TempProject::new();
        project.write("big.txt", &vec![b'a'; 5002]);
        project.write("tiny.txt", b"hello");
        project.write("multi.txt", "éé".as_bytes());
        project.write(
            "huge.txt",
            &vec![b'a'; (MAX_REPOSITORY_FILE_BYTES + 1) as usize],
        );
        // Full read of a file over 4096 bytes stays refused.
        let (result, gate, hook, _, seen) = run_one_read(&project, json!({"path": "big.txt"}));
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some(READ_FILE_TOO_LARGE));
        assert_eq!(gate, 0);
        assert_eq!(hook, 0);
        assert_eq!(seen.len(), 1);
        // Range of exactly MAX bytes from the start of a 5002-byte file.
        let (result, gate, hook, read, _) = run_one_read(
            &project,
            json!({"path": "big.txt", "offset": 0, "length": MAX_REPOSITORY_READ_BYTES}),
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(gate, 1);
        assert_eq!(hook, 1);
        let read = read.expect("read");
        assert_eq!(read.content.len(), MAX_REPOSITORY_READ_BYTES);
        assert_eq!(read.offset, 0);
        assert!(read.truncated);
        // Tail range from offset 4096 clipped at end of file (5002 bytes).
        let (_, _, _, read, _) = run_one_read(
            &project,
            json!({"path": "big.txt", "offset": 4096, "length": 4096}),
        );
        let read = read.expect("tail read");
        assert_eq!(read.content.len(), 906);
        assert_eq!(read.offset, 4096);
        assert!(read.truncated);
        let payload: Value = serde_json::to_value(&read).expect("payload");
        assert_eq!(payload["offset"], json!(4096));
        assert_eq!(payload["truncated"], json!(true));
        // A range covering the whole small file has no offset or truncation.
        let (_, _, _, read, _) = run_one_read(
            &project,
            json!({"path": "tiny.txt", "offset": 0, "length": 5}),
        );
        let read = read.expect("whole range");
        assert_eq!(read.content, "hello");
        assert!(!read.truncated);
        assert_eq!(read.offset, 0);
        assert_eq!(
            serde_json::to_string(&read).expect("payload"),
            r#"{"path":"tiny.txt","content":"hello"}"#
        );
        // Invalid ranges refuse before the gate with fixed labels.
        for (arguments, label) in [
            (
                json!({"path": "big.txt", "offset": 0, "length": 0}),
                READ_RANGE_INVALID,
            ),
            (
                json!({"path": "big.txt", "offset": 0, "length": MAX_REPOSITORY_READ_BYTES + 1}),
                READ_RANGE_INVALID,
            ),
            (
                json!({"path": "big.txt", "offset": 5002, "length": 1}),
                READ_RANGE_INVALID,
            ),
            (
                json!({"path": "big.txt", "offset": u64::MAX, "length": 1}),
                READ_RANGE_INVALID,
            ),
            (
                json!({"path": "huge.txt", "offset": 0, "length": 10}),
                READ_FILE_TOO_LARGE,
            ),
        ] {
            let (result, gate, hook, _, seen) = run_one_read(&project, arguments.clone());
            assert_eq!(result.outcome, Outcome::ToolDenied, "{arguments}");
            assert_eq!(result.denial_reason, Some(label), "{arguments}");
            assert_eq!(gate, 0, "{arguments}");
            assert_eq!(hook, 0, "{arguments}");
            assert_eq!(seen.len(), 1, "{arguments}");
        }
        // A range splitting a multi-byte character is refused after the gate.
        let (result, gate, hook, _, _) = run_one_read(
            &project,
            json!({"path": "multi.txt", "offset": 1, "length": 2}),
        );
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some(READ_FILE_BINARY));
        assert_eq!(gate, 1);
        assert_eq!(hook, 0);
    }

    #[test]
    fn tool_result_bound_truncates_at_character_boundary() {
        let project = TempProject::new();
        let overhead = serde_json::to_string(&RepositoryRead {
            path: "n.txt".into(),
            ..Default::default()
        })
        .expect("overhead")
        .len();
        let target = MAX_TOOL_RESULT_BYTES - overhead;
        let mut content = "\n".repeat(target / 2);
        content.push_str(&"a".repeat(target % 2));
        assert!(content.len() <= MAX_REPOSITORY_READ_BYTES);
        let built = RepositoryRead {
            path: "n.txt".into(),
            content: content.clone(),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&built).expect("built").len(),
            MAX_TOOL_RESULT_BYTES
        );
        project.write("n.txt", content.as_bytes());
        let (result, gate, hook, read, seen) = run_one_read(&project, json!({"path": "n.txt"}));
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(gate, 1);
        assert_eq!(hook, 1);
        let read = read.expect("read at bound");
        assert_eq!(read.content, content);
        assert!(!read.truncated);
        let second = &seen[1];
        let tool_content = &second.messages[3].content;
        assert_eq!(tool_content.len(), MAX_TOOL_RESULT_BYTES);
        // One byte over the bound truncates at a character boundary with the
        // honest flag, never sending over-bound text to the model.
        let mut over_content = content.clone();
        over_content.push('b');
        project.write("n.txt", over_content.as_bytes());
        let (result, _, hook, read, seen) = run_one_read(&project, json!({"path": "n.txt"}));
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(hook, 1);
        let read = read.expect("truncated read");
        assert!(read.truncated);
        assert!(read.content.len() < over_content.len());
        assert!(!read.content.ends_with('b'));
        let second = &seen[1];
        let tool_content = &second.messages[3].content;
        assert!(tool_content.len() <= MAX_TOOL_RESULT_BYTES);
        let payload: RepositoryRead = serde_json::from_str(tool_content).expect("payload");
        assert!(payload.truncated);
        assert_eq!(payload.content, read.content);
    }

    #[test]
    fn model_text_bound_accepts_the_bound_and_refuses_bound_plus_one() {
        let bound = MAX_MODEL_TEXT_BYTES;
        let ok = vec![
            NormalizedEvent::TextDelta {
                text: "a".repeat(bound),
            },
            done("stop"),
        ];
        match receive(ok, &|| false, false, false, false) {
            Ok((Turn::Text(text), _)) => assert_eq!(text.len(), bound),
            _ => panic!("bound must be accepted"),
        }
        let over = vec![
            NormalizedEvent::TextDelta {
                text: "a".repeat(bound + 1),
            },
            done("stop"),
        ];
        match receive(over, &|| false, false, false, false) {
            Err(Failure::Runtime {
                outcome: Outcome::InvalidStream,
                ..
            }) => {}
            _ => panic!("bound+1 must be refused"),
        }
    }

    #[test]
    fn report_call_after_repository_read_refuses_before_policy_or_dispatch() {
        let project = TempProject::new();
        project.write("a.txt", b"REPORT_AFTER_READ_CANARY");
        let (turns, seen) = scripted(vec![
            tool_turn("c1", json!({"path": "a.txt"}), None),
            vec![
                NormalizedEvent::ToolCall {
                    id: "report-1".into(),
                    name: TOOL.into(),
                    arguments_json: json!({"project": "project-a"}),
                },
                done("tool_use"),
            ],
            text_turn("unused"),
        ]);
        let gate_calls = Arc::new(AtomicU32::new(0));
        let gate_counter = gate_calls.clone();
        let hook_calls = Arc::new(AtomicU32::new(0));
        let hook_counter = hook_calls.clone();
        let report_hook_calls = Arc::new(AtomicU32::new(0));
        let report_hook_counter = report_hook_calls.clone();
        let mut controls = controls();
        controls.dispatch_gate = Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        controls.report_read = Some(Box::new(move |_: &Citation| {
            report_hook_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }));
        let result = run_repository_read_loop(
            request(),
            &PolicyEngine::new(),
            controls,
            &project.root,
            Box::new(move |_: &RepositoryRead| {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            provider(turns, seen.clone()),
            empty_job(),
            || false,
        );
        assert_eq!(result.outcome, Outcome::ToolDenied);
        assert_eq!(result.denial_reason, Some(REPORT_AFTER_READ));
        assert_eq!(
            result.events,
            vec![
                "provider_started",
                "dispatch_gate_allowed",
                "repository_read",
                "repository_read_recorded",
                "provider_started",
                "tool_denied",
            ]
        );
        assert_eq!(gate_calls.load(Ordering::SeqCst), 1);
        assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
        assert_eq!(report_hook_calls.load(Ordering::SeqCst), 0);
        assert_eq!(seen.lock().expect("seen").len(), 2);
        let rendered = serde_json::to_string(&result).expect("result json");
        assert!(!rendered.contains("REPORT_AFTER_READ_CANARY"));
    }

    #[test]
    fn single_call_run_report_keeps_invalid_stream_for_two_tool_calls() {
        let (turns, seen) = scripted(vec![vec![
            NormalizedEvent::ToolCall {
                id: "report-1".into(),
                name: TOOL.into(),
                arguments_json: json!({"project": "project-a"}),
            },
            NormalizedEvent::ToolCall {
                id: "report-2".into(),
                name: TOOL.into(),
                arguments_json: json!({"project": "project-a"}),
            },
            done("tool_use"),
        ]]);
        let job_calls = Arc::new(AtomicU32::new(0));
        let job_counter = job_calls.clone();
        let result = run_report(
            request(),
            &PolicyEngine::new(),
            controls(),
            provider(turns, seen.clone()),
            ToolJob::InProcess(Box::new(move |ctx| {
                ctx.started();
                job_counter.fetch_add(1, Ordering::SeqCst);
                Some(
                    br#"{"test":"rejects_empty_name","file":"src/validation.rs","line":27}"#
                        .to_vec(),
                )
            })),
            || false,
        );
        assert_eq!(result.outcome, Outcome::InvalidStream);
        assert!(result.denial_reason.is_none());
        assert_eq!(result.events, vec!["provider_started", "failed"]);
        assert_eq!(job_calls.load(Ordering::SeqCst), 0);
        assert_eq!(seen.lock().expect("seen").len(), 1);
    }
}

#[cfg(test)]
mod worktree_patch_tests {
    use super::*;
    use serde_json::Value;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    fn request() -> ProviderRequest {
        ProviderRequest {
            project_id: "project-a".into(),
            task_id: "task-1".into(),
            model_id: "fixture-model".into(),
            model_version: "1".into(),
            messages: vec![Message::new(Role::User, "Apply a bounded patch")],
            tools: Vec::new(),
            response_format: ResponseFormat::Text,
            modalities: Vec::new(),
            max_output_tokens: Some(64),
            stream: true,
            effort: None,
            metadata: Default::default(),
        }
    }

    fn done(reason: &str) -> NormalizedEvent {
        NormalizedEvent::Done {
            stop_reason: reason.into(),
            provider_request_id: None,
        }
    }

    fn patch_call(id: &str, arguments: Value) -> Vec<NormalizedEvent> {
        vec![
            NormalizedEvent::ToolCall {
                id: id.into(),
                name: APPLY_REPOSITORY_PATCH_TOOL.into(),
                arguments_json: arguments,
            },
            done("tool_use"),
        ]
    }

    fn text_turn(text: &str) -> Vec<NormalizedEvent> {
        vec![
            NormalizedEvent::TextDelta { text: text.into() },
            done("stop"),
        ]
    }

    type ScriptedTurns = Arc<Mutex<VecDeque<Vec<NormalizedEvent>>>>;
    type SeenRequests = Arc<Mutex<Vec<ProviderRequest>>>;

    fn scripted(turns: Vec<Vec<NormalizedEvent>>) -> (ScriptedTurns, SeenRequests) {
        (
            Arc::new(Mutex::new(VecDeque::from(turns))),
            Arc::new(Mutex::new(Vec::new())),
        )
    }

    fn provider(
        turns: ScriptedTurns,
        seen: SeenRequests,
    ) -> impl FnMut(&ProviderRequest) -> Vec<NormalizedEvent> {
        move |request| {
            seen.lock().expect("seen").push(request.clone());
            turns.lock().expect("turns").pop_front().unwrap_or_default()
        }
    }

    struct TempRoot {
        root: std::path::PathBuf,
    }

    impl TempRoot {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let id = NEXT.fetch_add(1, Ordering::SeqCst);
            let root =
                std::env::temp_dir().join(format!("impkeeper-ft04a-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("src")).expect("src");
            std::fs::write(root.join("src/a.txt"), "old\n").expect("a");
            std::fs::write(root.join("src/remove.txt"), "gone\n").expect("remove");
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn project() -> TempRoot {
        TempRoot::new()
    }

    fn outcome(changes: Vec<RepositoryPatchChange>) -> RepositoryPatchOutcome {
        RepositoryPatchOutcome {
            changes,
            diff: "diff --git a/src/a.txt b/src/a.txt\n+new".into(),
            truncated: false,
        }
    }

    #[test]
    fn parse_patch_request_refuses_malformed_duplicate_and_oversize() {
        assert_eq!(parse_patch_request(&json!({})), Err(PATCH_INVALID));
        assert_eq!(
            parse_patch_request(&json!({"changes": []})),
            Err(PATCH_INVALID)
        );
        assert_eq!(
            parse_patch_request(&json!({"changes": [
                {"path": "src/a.txt", "operation": "create", "content": ""},
                {"path": "src/a.txt", "operation": "delete"}
            ]})),
            Err(PATCH_INVALID)
        );
        assert_eq!(
            parse_patch_request(&json!({"changes": [
                {"path": "../outside", "operation": "create", "content": "x"}
            ]})),
            Err(PATCH_PATH_INVALID)
        );
        assert_eq!(
            parse_patch_request(&json!({"changes": [
                {"path": "src/a.txt", "operation": "delete", "content": "x"}
            ]})),
            Err(PATCH_INVALID)
        );
        assert_eq!(
            parse_patch_request(&json!({"changes": [
                {"path": "src/a.txt", "operation": "replace"}
            ]})),
            Err(PATCH_INVALID)
        );
        assert_eq!(
            parse_patch_request(&json!({"changes": [
                {"path": "src/a.txt", "operation": "create", "content": "x".repeat(MAX_PATCH_FILE_BYTES + 1)}
            ]})),
            Err(PATCH_TOO_LARGE)
        );
        let nine: Vec<Value> = (0..=MAX_PATCH_FILES)
            .map(
                |index| json!({"path": format!("f{index}"), "operation": "create", "content": "x"}),
            )
            .collect();
        assert_eq!(
            parse_patch_request(&json!({"changes": nine})),
            Err(PATCH_INVALID)
        );
        let files = parse_patch_request(&json!({"changes": [
            {"path": "src/a.txt", "operation": "replace", "content": "new"},
            {"path": "src/remove.txt", "operation": "delete"}
        ]}))
        .expect("valid");
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].kind, WorkspacePatchKind::Replace);
        assert_eq!(files[1].kind, WorkspacePatchKind::Delete);
    }

    #[test]
    fn confinement_refuses_escape_missing_and_precondition_before_any_hook() {
        let dir = project();
        let outside = std::env::temp_dir().join(format!(
            "impkeeper-ft04a-outside-{}.txt",
            std::process::id()
        ));
        std::fs::write(&outside, "outside").expect("outside");
        std::os::unix::fs::symlink(&outside, dir.path().join("src/escape.txt")).expect("symlink");
        let ok_create = WorkspacePatchFile {
            path: "src/new.txt".into(),
            kind: WorkspacePatchKind::Create,
            content: Some("new".into()),
        };
        confine_worktree_patch(dir.path(), std::slice::from_ref(&ok_create))
            .expect("confined create");
        let escape = WorkspacePatchFile {
            path: "src/escape.txt".into(),
            kind: WorkspacePatchKind::Replace,
            content: Some("overwrite".into()),
        };
        assert_eq!(
            confine_worktree_patch(dir.path(), &[escape]),
            Err(PATCH_PATH_OUTSIDE_ROOT)
        );
        assert_eq!(
            confine_worktree_patch(
                dir.path(),
                &[WorkspacePatchFile {
                    path: "src/missing.txt".into(),
                    kind: WorkspacePatchKind::Replace,
                    content: Some("x".into()),
                }]
            ),
            Err(PATCH_FILE_MISSING)
        );
        assert_eq!(
            confine_worktree_patch(
                dir.path(),
                &[WorkspacePatchFile {
                    path: "src/a.txt".into(),
                    kind: WorkspacePatchKind::Create,
                    content: Some("x".into()),
                }]
            ),
            Err(PATCH_PRECONDITION)
        );
        // The file-change gate cannot create directories: a create below a
        // not-yet-existing directory refuses `patch_file_missing` fail-closed.
        assert_eq!(
            confine_worktree_patch(
                dir.path(),
                &[WorkspacePatchFile {
                    path: "src/newdir/new.txt".into(),
                    kind: WorkspacePatchKind::Create,
                    content: Some("x".into()),
                }]
            ),
            Err(PATCH_FILE_MISSING)
        );
        assert!(!dir.path().join("src/newdir").exists());
        assert_eq!(
            std::fs::read_to_string(&outside).expect("outside"),
            "outside"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("src/a.txt")).expect("a"),
            "old\n"
        );
        let _ = std::fs::remove_file(&outside);
    }

    fn worktree_loop(
        root: &Path,
        turns: Vec<Vec<NormalizedEvent>>,
        precheck_error: Option<&'static str>,
    ) -> (RunResult, SeenRequests, u32, u32, u32, u32) {
        let (turns, seen) = scripted(turns);
        let prechecks = Arc::new(AtomicU32::new(0));
        let gates = Arc::new(AtomicU32::new(0));
        let applies = Arc::new(AtomicU32::new(0));
        let hooks = Arc::new(AtomicU32::new(0));
        let precheck_counter = prechecks.clone();
        let gate_counter = gates.clone();
        let apply_counter = applies.clone();
        let hook_counter = hooks.clone();
        let controls = DispatchControls {
            isolation_required: false,
            isolation_satisfied: true,
            approval: None,
            credential: None,
            dispatch_gate: None,
            report_read: None,
            continuation_gate: Some(Box::new(move || {
                hook_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })),
            deadline: None,
            clock: None,
            budget_remaining: None,
        };
        let tools = WorktreeTools {
            root,
            patch_precheck: Box::new(move |_files| {
                precheck_counter.fetch_add(1, Ordering::SeqCst);
                match precheck_error {
                    Some(label) => Err(label),
                    None => Ok(()),
                }
            }),
            patch_gate: Box::new(move || {
                gate_counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
            patch_apply: Box::new(move |files| {
                apply_counter.fetch_add(1, Ordering::SeqCst);
                let changes = files
                    .iter()
                    .map(|file| RepositoryPatchChange {
                        path: file.path.clone(),
                        kind: file.kind,
                        change_id: format!(
                            "rp{}",
                            file.path
                                .chars()
                                .filter(|c| c.is_ascii_alphanumeric())
                                .collect::<String>()
                        ),
                    })
                    .collect();
                Ok(outcome(changes))
            }),
            cargo_gate: Box::new(|_mode, _index, _call_id| Ok(())),
            cargo_run: Box::new(|mode, _index, _call_id| {
                Ok(CargoCommandOutcome {
                    command: mode.to_string(),
                    status: "passed".into(),
                    compiled: true,
                    passed: true,
                    exit_code: 0,
                    diagnostics: String::new(),
                    diagnostics_bytes: 0,
                    diagnostics_truncated: false,
                })
            }),
        };
        let result = run_worktree_patch_loop(
            request(),
            &PolicyEngine::new(),
            controls,
            root,
            Box::new(|_read: &RepositoryRead| Ok(())),
            tools,
            provider(turns, seen.clone()),
            ToolJob::InProcess(Box::new(|ctx| {
                ctx.started();
                None
            })),
            || false,
        );
        let prechecks = prechecks.load(Ordering::SeqCst);
        let gates = gates.load(Ordering::SeqCst);
        let applies = applies.load(Ordering::SeqCst);
        let hooks = hooks.load(Ordering::SeqCst);
        (result, seen, prechecks, gates, applies, hooks)
    }

    #[test]
    fn patch_loop_applies_once_replays_result_and_limits_a_second_patch() {
        let dir = project();
        let arguments = json!({"changes": [
            {"path": "src/a.txt", "operation": "replace", "content": "new\n"}
        ]});
        let (result, seen, prechecks, gates, applies, hooks) = worktree_loop(
            dir.path(),
            vec![
                patch_call("call-patch", arguments.clone()),
                text_turn("Patched once."),
            ],
            None,
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(result.answer.as_deref(), Some("Patched once."));
        assert_eq!(
            result.events,
            vec![
                "provider_started",
                "dispatch_gate_allowed",
                "repository_patch",
                "continuation_gate_allowed",
                "provider_started",
                "completed",
            ]
        );
        assert_eq!((prechecks, gates, applies, hooks), (1, 1, 1, 1));
        let seen = seen.lock().expect("seen");
        assert_eq!(seen.len(), 2);
        let first_tools: Vec<&str> = seen[0]
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect();
        assert_eq!(
            first_tools,
            vec![
                TOOL,
                READ_REPOSITORY_FILE_TOOL,
                APPLY_REPOSITORY_PATCH_TOOL,
                RUN_CARGO_COMMAND_TOOL
            ]
        );
        let second = &seen[1];
        let roles: Vec<Role> = second.messages.iter().map(|message| message.role).collect();
        assert_eq!(
            roles,
            vec![Role::System, Role::User, Role::Assistant, Role::Tool]
        );
        assert_eq!(
            second.messages[2].tool_calls[0].name,
            APPLY_REPOSITORY_PATCH_TOOL
        );
        assert_eq!(second.messages[2].tool_calls[0].id, "call-patch");
        assert_eq!(
            second.messages[3].tool_call_id.as_deref(),
            Some("call-patch")
        );
        let payload: RepositoryPatchOutcome =
            serde_json::from_str(&second.messages[3].content).expect("result");
        assert_eq!(payload.changes.len(), 1);
        assert_eq!(payload.diff, "diff --git a/src/a.txt b/src/a.txt\n+new");

        // A second patch call in one attempt refuses patch_limit before any
        // validation, precheck, gate or apply; the continuation turn a
        // regression would consume is left untouched.
        let (refused, seen, prechecks, gates, applies, hooks) = worktree_loop(
            dir.path(),
            vec![
                patch_call("call-1", arguments.clone()),
                patch_call("call-2", json!({"changes": []})),
                text_turn("must not be consumed"),
            ],
            None,
        );
        assert_eq!(refused.outcome, Outcome::ToolDenied);
        assert_eq!(refused.denial_reason, Some(PATCH_LIMIT));
        assert_eq!((prechecks, gates, applies, hooks), (1, 1, 1, 1));
        assert_eq!(seen.lock().expect("seen").len(), 2);
    }

    #[test]
    fn precheck_refusal_and_escape_refusal_leave_zero_effects_and_unconsumed_turns() {
        let dir = project();
        let (refused, seen, prechecks, gates, applies, hooks) = worktree_loop(
            dir.path(),
            vec![
                patch_call(
                    "call-1",
                    json!({"changes": [
                        {"path": "src/a.txt", "operation": "replace", "content": "new\n"}
                    ]}),
                ),
                text_turn("must not be consumed"),
            ],
            Some("steering_invalidated"),
        );
        assert_eq!(refused.outcome, Outcome::ToolDenied);
        assert_eq!(refused.denial_reason, Some("steering_invalidated"));
        assert_eq!((prechecks, gates, applies, hooks), (1, 0, 0, 0));
        assert_eq!(seen.lock().expect("seen").len(), 1);

        let (refused, seen, prechecks, gates, applies, hooks) = worktree_loop(
            dir.path(),
            vec![
                patch_call(
                    "call-1",
                    json!({"changes": [
                        {"path": "../outside.txt", "operation": "create", "content": "x"}
                    ]}),
                ),
                text_turn("must not be consumed"),
            ],
            None,
        );
        assert_eq!(refused.outcome, Outcome::ToolDenied);
        assert_eq!(refused.denial_reason, Some(PATCH_PATH_INVALID));
        assert_eq!((prechecks, gates, applies, hooks), (0, 0, 0, 0));
        assert_eq!(seen.lock().expect("seen").len(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("src/a.txt")).expect("a"),
            "old\n"
        );
    }

    #[test]
    fn patch_continuation_replays_synpatch01_with_no_tools_and_invalid_receipt_refused() {
        let retained = outcome(vec![RepositoryPatchChange {
            path: "src/a.txt".into(),
            kind: WorkspacePatchKind::Replace,
            change_id: "rpabc".into(),
        }]);
        let (turns, seen) = scripted(vec![text_turn("Replayed.")]);
        let result = run_repository_patch_continuation(
            request(),
            &retained,
            provider(turns, seen.clone()),
            || false,
        );
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(result.answer.as_deref(), Some("Replayed."));
        let seen = seen.lock().expect("seen");
        assert_eq!(seen.len(), 1);
        assert!(seen[0].tools.is_empty());
        let roles: Vec<Role> = seen[0]
            .messages
            .iter()
            .map(|message| message.role)
            .collect();
        assert_eq!(
            roles,
            vec![Role::System, Role::User, Role::Assistant, Role::Tool]
        );
        assert_eq!(
            seen[0].messages[2].tool_calls[0].id,
            RESUMED_PATCH_TOOL_CALL_ID
        );
        assert_eq!(
            seen[0].messages[2].tool_calls[0].name,
            APPLY_REPOSITORY_PATCH_TOOL
        );
        assert_eq!(
            seen[0].messages[3].tool_call_id.as_deref(),
            Some(RESUMED_PATCH_TOOL_CALL_ID)
        );
        let invalid = RepositoryPatchOutcome {
            changes: Vec::new(),
            diff: String::new(),
            truncated: false,
        };
        let (turns, seen) = scripted(vec![text_turn("unused")]);
        let refused = run_repository_patch_continuation(
            request(),
            &invalid,
            provider(turns, seen.clone()),
            || false,
        );
        assert_eq!(refused.outcome, Outcome::InvalidStream);
        assert!(seen.lock().expect("seen").is_empty());
    }

    fn cargo_call(id: &str, arguments: Value) -> Vec<NormalizedEvent> {
        vec![
            NormalizedEvent::ToolCall {
                id: id.into(),
                name: RUN_CARGO_COMMAND_TOOL.into(),
                arguments_json: arguments,
            },
            done("tool_use"),
        ]
    }

    fn cargo_outcome(mode: &str, status: &str, diagnostics: &str) -> CargoCommandOutcome {
        match status {
            "passed" => CargoCommandOutcome {
                command: mode.into(),
                status: "passed".into(),
                compiled: true,
                passed: true,
                exit_code: 0,
                diagnostics: diagnostics.into(),
                diagnostics_bytes: diagnostics.len() as u64,
                diagnostics_truncated: false,
            },
            "test_failed" => CargoCommandOutcome {
                command: mode.into(),
                status: "test_failed".into(),
                compiled: true,
                passed: false,
                exit_code: 101,
                diagnostics: diagnostics.into(),
                diagnostics_bytes: diagnostics.len() as u64,
                diagnostics_truncated: false,
            },
            _ => CargoCommandOutcome {
                command: mode.into(),
                status: "compile_failed".into(),
                compiled: false,
                passed: false,
                exit_code: 101,
                diagnostics: diagnostics.into(),
                diagnostics_bytes: diagnostics.len() as u64,
                diagnostics_truncated: false,
            },
        }
    }

    fn cargo_loop(
        root: &Path,
        turns: Vec<Vec<NormalizedEvent>>,
        outcomes: Vec<CargoCommandOutcome>,
    ) -> (
        RunResult,
        SeenRequests,
        Vec<(&'static str, u32, String)>,
        u32,
    ) {
        let (turns, seen) = scripted(turns);
        let outcomes = Arc::new(Mutex::new(VecDeque::from(outcomes)));
        let gate_calls = Arc::new(AtomicU32::new(0));
        let run_calls = Arc::new(AtomicU32::new(0));
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let gate_counter = gate_calls.clone();
        let run_counter = run_calls.clone();
        let recorded_ref = recorded.clone();
        let outcomes_ref = outcomes.clone();
        let tools = WorktreeTools {
            root,
            patch_precheck: Box::new(|_files| Ok(())),
            patch_gate: Box::new(|| Ok(())),
            patch_apply: Box::new(|_files| Err("patch_apply_unused")),
            cargo_gate: Box::new(move |mode, index, call_id| {
                gate_counter.fetch_add(1, Ordering::SeqCst);
                recorded_ref
                    .lock()
                    .expect("recorded")
                    .push((mode, index, call_id.to_string()));
                Ok(())
            }),
            cargo_run: Box::new(move |_mode, _index, _call_id| {
                run_counter.fetch_add(1, Ordering::SeqCst);
                outcomes_ref
                    .lock()
                    .expect("outcomes")
                    .pop_front()
                    .ok_or("cargo_outcome_missing")
            }),
        };
        let controls = DispatchControls {
            isolation_required: false,
            isolation_satisfied: true,
            approval: None,
            credential: None,
            dispatch_gate: None,
            report_read: None,
            continuation_gate: None,
            deadline: None,
            clock: None,
            budget_remaining: None,
        };
        let result = run_worktree_patch_loop(
            request(),
            &PolicyEngine::new(),
            controls,
            root,
            Box::new(|_read: &RepositoryRead| Ok(())),
            tools,
            provider(turns, seen.clone()),
            ToolJob::InProcess(Box::new(|ctx| {
                ctx.started();
                None
            })),
            || false,
        );
        let recorded = recorded.lock().expect("recorded").clone();
        (result, seen, recorded, run_calls.load(Ordering::SeqCst))
    }

    #[test]
    fn cargo_tool_loop_runs_bounded_commands_with_diagnostics_and_refusals() {
        let dir = project();
        // Missing Cargo.toml refuses cargo_manifest_missing before the gate.
        let (refused, seen, recorded, runs) = cargo_loop(
            dir.path(),
            vec![
                cargo_call("call-cargo", json!({"command": "test"})),
                text_turn("must not be consumed"),
            ],
            vec![],
        );
        assert_eq!(refused.outcome, Outcome::ToolDenied);
        assert_eq!(refused.denial_reason, Some(CARGO_MANIFEST_MISSING));
        assert!(recorded.is_empty());
        assert_eq!(runs, 0);
        assert_eq!(seen.lock().expect("seen").len(), 1);

        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .expect("manifest");
        let failed = cargo_outcome(
            "test",
            "compile_failed",
            "error[E0599]: no method named `missing`\n --> src/util.rs:2:11\n",
        );
        assert!(failed.is_valid());
        let passed = cargo_outcome("test", "passed", "test result: ok. 1 passed\n");
        assert!(passed.is_valid());

        let (result, seen, recorded, runs) = cargo_loop(
            dir.path(),
            vec![
                cargo_call("call-1", json!({"command": "test"})),
                cargo_call("call-2", json!({"command": "test"})),
                text_turn("Corrected."),
            ],
            vec![failed.clone(), passed.clone()],
        );
        assert_eq!(result.outcome, Outcome::Completed, "{result:?}");
        assert_eq!(result.answer.as_deref(), Some("Corrected."));
        assert_eq!(runs, 2);
        assert_eq!(
            recorded,
            vec![
                ("test", 1, "syntest01".to_string()),
                ("test", 2, "syntest02".to_string()),
            ]
        );
        let seen = seen.lock().expect("seen");
        assert_eq!(seen.len(), 3);
        let first_tools: Vec<&str> = seen[0]
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect();
        assert_eq!(
            first_tools,
            vec![
                TOOL,
                READ_REPOSITORY_FILE_TOOL,
                APPLY_REPOSITORY_PATCH_TOOL,
                RUN_CARGO_COMMAND_TOOL
            ]
        );
        let second = &seen[1];
        assert_eq!(second.messages[2].tool_calls[0].id, "call-1");
        assert_eq!(
            second.messages[2].tool_calls[0].name,
            RUN_CARGO_COMMAND_TOOL
        );
        assert_eq!(second.messages[3].tool_call_id.as_deref(), Some("call-1"));
        let model_failed: CargoCommandOutcome =
            serde_json::from_str(&second.messages[3].content).expect("failed tool result");
        assert_eq!(model_failed, failed);
        assert_eq!(model_failed.status, "compile_failed");
        assert!(
            model_failed
                .diagnostics
                .contains("no method named `missing`")
        );
        let third = &seen[2];
        let third_content: CargoCommandOutcome =
            serde_json::from_str(&third.messages[5].content).expect("passed tool result");
        assert_eq!(third_content, passed);

        // A fourth cargo call beyond MAX_CARGO_COMMANDS refuses cargo_limit
        // before gate, run or the unconsumed continuation turn.
        let outcomes = (1..=MAX_CARGO_COMMANDS).map(|_| passed.clone()).collect();
        let (refused, seen, recorded, runs) = cargo_loop(
            dir.path(),
            vec![
                cargo_call("call-1", json!({"command": "build"})),
                cargo_call("call-2", json!({"command": "build"})),
                cargo_call("call-3", json!({"command": "build"})),
                cargo_call("call-4", json!({"command": "build"})),
                text_turn("must not be consumed"),
            ],
            outcomes,
        );
        assert_eq!(refused.outcome, Outcome::ToolDenied);
        assert_eq!(refused.denial_reason, Some(CARGO_LIMIT));
        assert_eq!(recorded.len(), MAX_CARGO_COMMANDS);
        assert_eq!(runs, MAX_CARGO_COMMANDS as u32);
        assert_eq!(seen.lock().expect("seen").len(), 4);

        // Malformed arguments refuse cargo_invalid before the gate.
        let (refused, seen, recorded, runs) = cargo_loop(
            dir.path(),
            vec![
                cargo_call("call-bad", json!({"command": "fetch"})),
                text_turn("must not be consumed"),
            ],
            vec![],
        );
        assert_eq!(refused.outcome, Outcome::ToolDenied);
        assert_eq!(refused.denial_reason, Some(CARGO_INVALID));
        assert!(recorded.is_empty());
        assert_eq!(runs, 0);
        assert_eq!(seen.lock().expect("seen").len(), 1);
    }

    #[test]
    fn cargo_continuation_replays_retained_outcomes_without_running_commands() {
        let failed = cargo_outcome("test", "test_failed", "test failed: expected 42\n");
        let passed = cargo_outcome("test", "passed", "test result: ok\n");
        let retained = vec![
            RetainedCargoCommand {
                call_id: cargo_call_id(1),
                outcome: failed.clone(),
            },
            RetainedCargoCommand {
                call_id: cargo_call_id(2),
                outcome: passed.clone(),
            },
        ];
        let (turns, seen) = scripted(vec![text_turn("Replayed.")]);
        let result =
            run_cargo_continuation(request(), &retained, provider(turns, seen.clone()), || {
                false
            });
        assert_eq!(result.outcome, Outcome::Completed);
        assert_eq!(result.answer.as_deref(), Some("Replayed."));
        let seen = seen.lock().expect("seen");
        assert_eq!(seen.len(), 1);
        assert!(seen[0].tools.is_empty());
        let roles: Vec<Role> = seen[0]
            .messages
            .iter()
            .map(|message| message.role)
            .collect();
        assert_eq!(
            roles,
            vec![
                Role::System,
                Role::User,
                Role::Assistant,
                Role::Tool,
                Role::Assistant,
                Role::Tool
            ]
        );
        assert_eq!(seen[0].messages[2].tool_calls[0].id, "syntest01");
        assert_eq!(
            seen[0].messages[2].tool_calls[0].name,
            RUN_CARGO_COMMAND_TOOL
        );
        let replayed_failed: CargoCommandOutcome =
            serde_json::from_str(&seen[0].messages[3].content).expect("failed replay");
        assert_eq!(replayed_failed, failed);
        assert_eq!(seen[0].messages[4].tool_calls[0].id, "syntest02");
        let replayed_passed: CargoCommandOutcome =
            serde_json::from_str(&seen[0].messages[5].content).expect("passed replay");
        assert_eq!(replayed_passed, passed);

        // An invalid retained outcome and an empty command list are refused
        // without a provider turn.
        let mut invalid = failed.clone();
        invalid.passed = true;
        let (turns, seen) = scripted(vec![text_turn("unused")]);
        let refused = run_cargo_continuation(
            request(),
            &[RetainedCargoCommand {
                call_id: cargo_call_id(1),
                outcome: invalid,
            }],
            provider(turns, seen.clone()),
            || false,
        );
        assert_eq!(refused.outcome, Outcome::InvalidStream);
        assert!(seen.lock().expect("seen").is_empty());
        let (turns, seen) = scripted(vec![text_turn("unused")]);
        let empty = run_cargo_continuation(request(), &[], provider(turns, seen.clone()), || false);
        assert_eq!(empty.outcome, Outcome::InvalidStream);
        assert!(seen.lock().expect("seen").is_empty());
    }
}
