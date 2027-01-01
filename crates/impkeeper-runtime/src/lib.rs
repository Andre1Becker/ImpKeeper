//! Bounded, read-only report runs over WP03 normalized provider events.
//! No transport, filesystem path selection or credential access is granted here.

pub mod browser;
pub mod dryrun;
pub mod handoff;
pub mod mcp;
pub mod pool;
pub mod shell;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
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
    Tool(ToolTurn),
    Text(String),
}

/// The accepted tool call of one turn and the text the model sent with it.
#[derive(Debug)]
struct ToolTurn {
    target_project: String,
    call: MessageToolCall,
    text: String,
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

fn receive(
    stream: impl IntoIterator<Item = NormalizedEvent>,
    cancelled: &impl Fn() -> bool,
) -> Result<Turn, Failure> {
    let mut text = String::new();
    let mut tool = None;
    let mut terminal = None;
    let mut fragment_bytes = 0usize;
    let mut structural_events = 0usize;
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
                if part.len() > MAX_REPORT_BYTES - text.len() {
                    return Err(Outcome::InvalidStream.into());
                }
                text.push_str(&part);
            }
            NormalizedEvent::ToolCall {
                id,
                name,
                arguments_json,
            } => {
                if id.is_empty() || id.len() > 128 || tool.is_some() || name != TOOL {
                    return Err(Outcome::InvalidStream.into());
                }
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
                    project,
                    MessageToolCall {
                        id,
                        name,
                        arguments: arguments_json,
                    },
                ));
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
            NormalizedEvent::ReasoningDelta { .. } | NormalizedEvent::Usage { .. } => {}
        }
    }
    if cancelled() {
        return Err(Outcome::Cancelled.into());
    }
    let reason = terminal.ok_or(Outcome::InvalidStream)??;
    match (reason.as_str(), tool, text.is_empty()) {
        ("tool_use", Some((target_project, call)), _) => Ok(Turn::Tool(ToolTurn {
            target_project,
            call,
            text,
        })),
        ("stop", None, false) => Ok(Turn::Text(text)),
        _ => Err(Outcome::InvalidStream.into()),
    }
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

/// The trusted caller owns the route and binds the single report reader to an
/// exact report before calling. The model never supplies a path or arguments to
/// that reader. Cancellation is cooperative via `ToolContext::wait_for_cancel`;
/// process-isolated preemption belongs to the worker boundary slice.
pub fn run_report<I: IntoIterator<Item = NormalizedEvent>>(
    mut request: ProviderRequest,
    policy: &PolicyEngine,
    mut controls: DispatchControls<'_>,
    mut provider: impl FnMut(&ProviderRequest) -> I,
    job: ToolJob,
    cancelled: impl Fn() -> bool,
) -> RunResult {
    let mut events = Vec::new();
    let mut process_lifecycle: Option<(bool, bool)> = None;
    let work = (|| {
        if cancelled() {
            return Err(Outcome::Cancelled.into());
        }
        request.tools = vec![ToolSpec {
            name: TOOL.into(),
            description: format!(
                "Read the saved test report of the current project. Set \"project\" to \"{}\".",
                request.project_id
            ),
            schema: json!({
                "type": "object",
                "properties": {"project": {
                    "type": "string",
                    "description": format!("The current project id: {}", request.project_id)
                }},
                "required": ["project"], "additionalProperties": false
            }),
        }];
        request
            .messages
            .insert(0, report_instructions(&request.project_id));
        request
            .validate_bounds()
            .map_err(|_| Outcome::InvalidStream)?;
        events.push("provider_started");
        let Turn::Tool(ToolTurn {
            target_project,
            call,
            text,
        }) = receive(provider(&request), &cancelled)?
        else {
            return Err(Outcome::MissingEvidence.into());
        };
        let decision = policy.evaluate(&PolicyRequest {
            profile: Profile::Observer,
            risk: RiskTier::R0Observe,
            operation: TOOL.into(),
            caller_project: request.project_id.clone(),
            target_project,
            isolation_required: controls.isolation_required,
            isolation_satisfied: controls.isolation_satisfied,
            budget_exhausted: false,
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
                Ok(ApprovalOutcome::Approved { .. }) => events.push("approval_revalidated"),
                Ok(ApprovalOutcome::AwaitingDecision) => return Err(Failure::wait("approval")),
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
                CredentialGate::WaitingLocked => return Err(Failure::wait("credential")),
                CredentialGate::Denied(reason) => return Err(Failure::deny(reason)),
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
                let (run, started, stopped) =
                    execute_process(controls.deadline, controls.clock, &cancelled, spec, None);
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
        continue_after_report(request, &report, &mut provider, &cancelled, &mut events)
    })();
    finish_result(work, events, process_lifecycle)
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
    let Turn::Text(text) = receive(provider(&request), cancelled)? else {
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
        match receive(events, &|| false) {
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
