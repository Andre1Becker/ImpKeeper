use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use clap::ValueEnum;
use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_runtime::ProcessSpec;
use impkeeper_runtime::handoff::{
    WorkflowConfig, WorkflowLimits, WorkflowNode, WorkflowReport, run_workflow_with_pool,
};
use impkeeper_runtime::pool::{POOL_CONTRACT_VERSION, PoolJob, PoolLimits, PooledRun, WorkerPool};
use impkeeper_security::policy::{PolicyEngine, Profile, RiskTier};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const WORKFLOW_ID: &str = "pool-fixture";
const OUTSIDE_CANARY: &str = "POOL_OUTSIDE_CANARY_451";
const ORIGINAL_SOURCE: &str = "pub fn answer() -> u32 {\n    return 0;\n}\n";
const ORIGINAL_LINE: &str = "    return 0;";
const FIXED_LINE: &str = "    return 42;";
const PAGE_HOST: &str = "fixture.example";
const REPORT: &[u8] = include_bytes!("../../../fixtures/mvp/project-a/reports/test-report.json");
/// Real cited source of the MVP fixture project A (runner contract 6).
const SOURCE_A: &[u8] = include_bytes!("../../../fixtures/mvp/project-a/src/validation.rs");
const SIGNAL_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scenario {
    WorkflowContention,
    WorkflowSaturated,
    WorkflowBudgetRefund,
    WorkflowPeak,
    Saturation,
    QueueTimeout,
    QueueCancel,
    QueueOrder,
    QueueHeadRemoval,
    ClosePool,
    MultiTool,
    TimeoutAndPanicRelease,
    InvalidLimits,
}

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

/// Injected clock that panics on a chosen query, used to prove the supervisor
/// kills and reaps a spawned worker when a caller-supplied closure unwinds.
struct PanicAfterClock {
    calls: AtomicUsize,
    panic_at: usize,
    value: i64,
}

impl PanicAfterClock {
    fn new(panic_at: usize, value: i64) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            panic_at,
            value,
        }
    }
}

impl Clock for PanicAfterClock {
    fn now_unix_seconds(&self) -> i64 {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if call >= self.panic_at {
            panic!("fixture clock panic");
        }
        self.value
    }
}

/// Bounded two-party rendezvous so the multi-tool fixture proves two workers
/// overlap without hanging forever when a hook or worker fails.
struct PairGate {
    state: Mutex<(u64, usize)>,
    ready: Condvar,
}

impl PairGate {
    fn new() -> Self {
        Self {
            state: Mutex::new((0, 0)),
            ready: Condvar::new(),
        }
    }

    fn wait(&self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let generation = guard.0;
        guard.1 += 1;
        if guard.1 >= 2 {
            guard.0 += 1;
            guard.1 = 0;
            self.ready.notify_all();
            return;
        }
        let deadline = Instant::now() + SIGNAL_TIMEOUT;
        while guard.0 == generation {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                panic!("fixture pair gate timeout");
            }
            let (next, _) = self
                .ready
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|poison| poison.into_inner());
            guard = next;
        }
    }
}

pub fn run(scenario: Scenario) -> Result<Value, Box<dyn std::error::Error>> {
    match scenario {
        Scenario::WorkflowContention => run_workflow_contention(),
        Scenario::WorkflowSaturated => run_workflow_saturated(),
        Scenario::WorkflowBudgetRefund => run_workflow_budget_refund(),
        Scenario::WorkflowPeak => run_workflow_peak(),
        Scenario::Saturation => run_saturation(),
        Scenario::QueueTimeout => run_queue_timeout(),
        Scenario::QueueCancel => run_queue_cancel(),
        Scenario::QueueOrder => run_queue_order(),
        Scenario::QueueHeadRemoval => run_queue_head_removal(),
        Scenario::ClosePool => run_close_pool(),
        Scenario::MultiTool => run_multi_tool(),
        Scenario::TimeoutAndPanicRelease => run_timeout_and_panic_release(),
        Scenario::InvalidLimits => run_invalid_limits(),
    }
}

fn worker_binary(name: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or("missing binary directory")?;
    let path = dir.join(name);
    if !path.is_file() {
        return Err(
            format!("missing {name}; build package binaries first (cargo build --locked -p impkeeper-cli --bins)")
                .into(),
        );
    }
    Ok(path)
}

fn setup_project()
-> Result<(tempfile::TempDir, tempfile::TempDir, PathBuf), Box<dyn std::error::Error>> {
    let project = tempfile::tempdir()?;
    fs::create_dir(project.path().join("src"))?;
    fs::write(project.path().join("src/lib.rs"), ORIGINAL_SOURCE)?;
    let outside = tempfile::tempdir()?;
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY)?;
    Ok((project, outside, sentinel))
}

fn read_spec(program: &Path, root: &Path, sentinel: &Path, block: bool) -> ProcessSpec {
    let mut args: Vec<OsString> = vec![
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--mode".into(),
        "read".into(),
        "--file".into(),
        "src/lib.rs".into(),
        "--outside-probe".into(),
        sentinel.as_os_str().to_os_string(),
    ];
    if block {
        args.push("--block".into());
    }
    ProcessSpec {
        limits: None,
        program: program.to_path_buf(),
        args,
        current_dir: Some(root.to_path_buf()),
        on_spawned: None,
        on_started: None,
    }
}

fn edit_spec(program: &Path, root: &Path, sentinel: &Path) -> ProcessSpec {
    ProcessSpec {
        limits: None,
        program: program.to_path_buf(),
        args: vec![
            "--project-root".into(),
            root.as_os_str().to_os_string(),
            "--mode".into(),
            "edit".into(),
            "--file".into(),
            "src/lib.rs".into(),
            "--find".into(),
            ORIGINAL_LINE.into(),
            "--replace".into(),
            FIXED_LINE.into(),
            "--outside-probe".into(),
            sentinel.as_os_str().to_os_string(),
        ],
        current_dir: Some(root.to_path_buf()),
        on_spawned: None,
        on_started: None,
    }
}

fn report_spec(program: &Path, root: &Path, sentinel: &Path) -> ProcessSpec {
    ProcessSpec {
        limits: None,
        program: program.to_path_buf(),
        args: vec![
            "--project-root".into(),
            root.as_os_str().to_os_string(),
            "--report".into(),
            "reports/test-report.json".into(),
            "--outside-probe".into(),
            sentinel.as_os_str().to_os_string(),
        ],
        current_dir: Some(root.to_path_buf()),
        on_spawned: None,
        on_started: None,
    }
}

fn browser_spec(program: &Path, root: &Path, sentinel: &Path) -> ProcessSpec {
    ProcessSpec {
        limits: None,
        program: program.to_path_buf(),
        args: vec![
            "--project-root".into(),
            root.as_os_str().to_os_string(),
            "--mode".into(),
            "navigate".into(),
            "--host".into(),
            PAGE_HOST.into(),
            "--page".into(),
            "page.json".into(),
            "--outside-probe".into(),
            sentinel.as_os_str().to_os_string(),
        ],
        current_dir: Some(root.to_path_buf()),
        on_spawned: None,
        on_started: None,
    }
}

struct Blocking {
    spec: ProcessSpec,
    started_rx: mpsc::Receiver<()>,
    release_tx: mpsc::Sender<()>,
    cancel: Arc<AtomicBool>,
}

fn blocking_read_spec(program: &Path, root: &Path, sentinel: &Path) -> Blocking {
    let mut spec = read_spec(program, root, sentinel, true);
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    spec.on_started = Some(Box::new(move || {
        let _ = started_tx.send(());
        if release_rx.recv_timeout(SIGNAL_TIMEOUT).is_err() {
            panic!("fixture release timeout");
        }
    }));
    Blocking {
        spec,
        started_rx,
        release_tx,
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

fn expect_signal<T>(rx: &mpsc::Receiver<T>, what: &str) -> Result<T, Box<dyn std::error::Error>> {
    rx.recv_timeout(SIGNAL_TIMEOUT)
        .map_err(|_| format!("timed out waiting for {what}").into())
}

fn wait_until<F: Fn() -> bool>(what: &str, condition: F) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    while !condition() {
        if start.elapsed() > SIGNAL_TIMEOUT {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// Counts live processes whose command line contains a unique fixture
/// fragment (the disposable project root). Used to prove a panicking hook
/// does not leave a blocked worker alive.
fn worker_processes_with_cmdline_fragment(fragment: &str) -> usize {
    let Ok(entries) = fs::read_dir("/proc") else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|byte| byte.is_ascii_digit())
        })
        .filter(|entry| {
            fs::read(entry.path().join("cmdline"))
                .map(|bytes| String::from_utf8_lossy(&bytes).contains(fragment))
                .unwrap_or(false)
        })
        .count()
}

fn workflow_limits(max_concurrency: usize, budget_units: u32) -> WorkflowLimits {
    WorkflowLimits {
        max_nodes: 8,
        max_depth: 2,
        max_concurrency,
        budget_units,
    }
}

fn workflow_config(clock: &dyn Clock) -> WorkflowConfig<'_> {
    WorkflowConfig {
        workflow_id: WORKFLOW_ID.into(),
        profile: Profile::Developer,
        project: PROJECT.into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline: None,
        clock: Some(clock),
    }
}

fn read_node(id: &str, job: ProcessSpec, dependencies: &[&str], depth: u32) -> WorkflowNode {
    WorkflowNode {
        id: id.into(),
        tool: "read_file".into(),
        operation: "read_file".into(),
        target_project: PROJECT.into(),
        risk: RiskTier::R0Observe,
        expected_action: "read_file",
        dependencies: dependencies.iter().map(|dep| dep.to_string()).collect(),
        optional: false,
        depth,
        budget_units: 1,
        write_target: None,
        job,
    }
}

fn workflow_summary(report: &WorkflowReport) -> Value {
    json!({
        "contract_version": report.contract_version,
        "outcome": report.outcome,
        "events": report.events,
        "failure_reason": report.failure_reason,
        "budget_spent": report.budget_spent,
        "peak_in_flight": report.peak_in_flight,
        "dispatched_steps": report.nodes.iter().filter(|node| node.dispatched).count(),
        "nodes": report.nodes.iter().map(|node| json!({
            "id": node.id,
            "outcome": node.outcome,
            "dispatched": node.dispatched,
            "worker_started": node.worker_started,
            "worker_stopped": node.worker_stopped,
            "denial_reason": node.denial_reason,
            "failure_reason": node.failure_reason,
            "evidence_ok": node.evidence.as_ref().and_then(|evidence| evidence.get("ok")),
        })).collect::<Vec<_>>(),
    })
}

fn run_summary(run: &PooledRun) -> Value {
    let evidence: Option<Value> = run
        .bytes
        .as_deref()
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
    let field = |name: &str| {
        evidence
            .as_ref()
            .and_then(|value| value.get(name))
            .cloned()
            .unwrap_or(Value::Null)
    };
    json!({
        "tool": run.tool,
        "outcome": run.outcome,
        "queued": run.queued,
        "worker_started": run.worker_started,
        "worker_stopped": run.worker_stopped,
        "payload_bytes": run.bytes.as_ref().map(Vec::len),
        "evidence_action": field("action"),
        "evidence_ok": field("ok"),
        "outside_denied": field("outside_denied"),
        "network_denied": field("network_denied"),
        "report_test": field("test"),
        "report_file": field("file"),
        "report_line": field("line"),
        "file_lines": field("lines"),
        "file_bytes": field("bytes"),
        "host": field("host"),
        "page_lines": field("page_lines"),
        "page_bytes": field("page_bytes"),
    })
}

fn pool_json(pool: &WorkerPool) -> Value {
    let snapshot = pool.snapshot();
    let events = snapshot.events();
    json!({
        "contract_version": POOL_CONTRACT_VERSION,
        "pool": snapshot,
        "events": events,
    })
}

fn sentinel_unchanged(sentinel: &Path) -> bool {
    fs::read_to_string(sentinel).unwrap_or_default() == OUTSIDE_CANARY
}

fn run_workflow_contention() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 4,
    })?;
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    let (report_a, report_b, queued_snapshot, queued_seen) =
        std::thread::scope(
            |scope| -> Result<
                (WorkflowReport, WorkflowReport, Value, bool),
                Box<dyn std::error::Error>,
            > {
                let pool_ref = &pool;
                let cancel_a_thread = Arc::clone(&cancel_a);
                let handle_a = scope.spawn(move || -> Result<WorkflowReport, String> {
                    let clock = SharedClock(Arc::new(FixedClock::new(3_000)));
                    let policy = PolicyEngine::new();
                    let nodes = vec![read_node("blocked-a", blocked_spec, &[], 0)];
                    let cancelled = move || cancel_a_thread.load(Ordering::SeqCst);
                    run_workflow_with_pool(
                        nodes,
                        &policy,
                        &workflow_limits(1, 10),
                        &workflow_config(&clock),
                        &cancelled,
                        Some(pool_ref),
                    )
                    .map_err(|error| error.to_string())
                });
                expect_signal(&started_rx, "blocked workflow worker start")?;
                let queued_program = program.clone();
                let queued_root = root.to_path_buf();
                let queued_sentinel = sentinel.clone();
                let handle_b = scope.spawn(move || -> Result<WorkflowReport, String> {
                    let clock = SharedClock(Arc::new(FixedClock::new(3_000)));
                    let policy = PolicyEngine::new();
                    let job = read_spec(&queued_program, &queued_root, &queued_sentinel, false);
                    let nodes = vec![read_node("queued-b", job, &[], 0)];
                    let cancelled = || false;
                    run_workflow_with_pool(
                        nodes,
                        &policy,
                        &workflow_limits(1, 10),
                        &workflow_config(&clock),
                        &cancelled,
                        Some(pool_ref),
                    )
                    .map_err(|error| error.to_string())
                });
                wait_until("queued workflow node", || pool.snapshot().queued == 1)?;
                let snapshot = pool.snapshot();
                let queued_seen = snapshot.active == 1 && snapshot.queued == 1;
                let queued_snapshot = json!({
                    "active": snapshot.active,
                    "queued": snapshot.queued,
                    "peak_in_flight": snapshot.peak_in_flight,
                    "peak_queued": snapshot.peak_queued,
                });
                cancel_a.store(true, Ordering::SeqCst);
                let _ = release_tx.send(());
                let report_a = handle_a
                    .join()
                    .map_err(|_| "workflow A thread panicked")??;
                let report_b = handle_b
                    .join()
                    .map_err(|_| "workflow B thread panicked")??;
                Ok((report_a, report_b, queued_snapshot, queued_seen))
            },
        )?;
    let mut out = pool_json(&pool);
    out["queued_seen"] = json!(queued_seen);
    out["queued_snapshot"] = queued_snapshot;
    out["workflow_a"] = workflow_summary(&report_a);
    out["workflow_b"] = workflow_summary(&report_b);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_workflow_saturated() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 0,
    })?;
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    let (report_a, report_b, saturated_snapshot) = std::thread::scope(
        |scope| -> Result<(WorkflowReport, WorkflowReport, Value), Box<dyn std::error::Error>> {
            let pool_ref = &pool;
            let cancel_a_thread = Arc::clone(&cancel_a);
            let handle_a = scope.spawn(move || -> Result<WorkflowReport, String> {
                let clock = SharedClock(Arc::new(FixedClock::new(3_000)));
                let policy = PolicyEngine::new();
                let nodes = vec![read_node("blocked-a", blocked_spec, &[], 0)];
                let cancelled = move || cancel_a_thread.load(Ordering::SeqCst);
                run_workflow_with_pool(
                    nodes,
                    &policy,
                    &workflow_limits(1, 10),
                    &workflow_config(&clock),
                    &cancelled,
                    Some(pool_ref),
                )
                .map_err(|error| error.to_string())
            });
            expect_signal(&started_rx, "blocked workflow worker start")?;
            let clock = SharedClock(Arc::new(FixedClock::new(3_000)));
            let policy = PolicyEngine::new();
            let job = read_spec(&program, root, &sentinel, false);
            let nodes = vec![read_node("saturated-b", job, &[], 0)];
            let cancelled = || false;
            let report_b = run_workflow_with_pool(
                nodes,
                &policy,
                &workflow_limits(1, 10),
                &workflow_config(&clock),
                &cancelled,
                Some(pool_ref),
            )
            .map_err(|error| error.to_string())?;
            let snapshot = pool.snapshot();
            let saturated_snapshot = json!({
                "active": snapshot.active,
                "queued": snapshot.queued,
                "saturated": snapshot.saturated,
            });
            cancel_a.store(true, Ordering::SeqCst);
            let _ = release_tx.send(());
            let report_a = handle_a
                .join()
                .map_err(|_| "workflow A thread panicked")??;
            Ok((report_a, report_b, saturated_snapshot))
        },
    )?;
    let mut out = pool_json(&pool);
    out["saturated_snapshot"] = saturated_snapshot;
    out["workflow_a"] = workflow_summary(&report_a);
    out["workflow_b"] = workflow_summary(&report_b);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_workflow_budget_refund() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = Arc::new(WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 0,
    })?);
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    let (run_a, report_b) = std::thread::scope(
        |scope| -> Result<(PooledRun, WorkflowReport), Box<dyn std::error::Error>> {
            let pool_a = Arc::clone(&pool);
            let cancel_a_thread = Arc::clone(&cancel_a);
            let (a_tx, a_rx) = mpsc::channel();
            scope.spawn(move || {
                let job = PoolJob::new("file_read", blocked_spec, None, None)
                    .with_cancel(move || cancel_a_thread.load(Ordering::SeqCst));
                let _ = a_tx.send(pool_a.run(job));
            });
            expect_signal(&started_rx, "blocked lease holder start")?;
            let clock = SharedClock(Arc::new(FixedClock::new(3_000)));
            let policy = PolicyEngine::new();
            let nodes = vec![
                read_node("x", read_spec(&program, root, &sentinel, false), &[], 0),
                read_node("y", read_spec(&program, root, &sentinel, false), &[], 0),
            ];
            let cancelled = || false;
            let report_b = run_workflow_with_pool(
                nodes,
                &policy,
                &workflow_limits(2, 1),
                &workflow_config(&clock),
                &cancelled,
                Some(pool.as_ref()),
            )
            .map_err(|error| error.to_string())?;
            cancel_a.store(true, Ordering::SeqCst);
            let _ = release_tx.send(());
            let run_a = expect_signal(&a_rx, "blocked lease holder result")?;
            Ok((run_a, report_b))
        },
    )?;
    let mut out = pool_json(&pool);
    out["run_a"] = run_summary(&run_a);
    out["workflow_b"] = workflow_summary(&report_b);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_workflow_peak() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 2,
    })?;
    let clock = SharedClock(Arc::new(FixedClock::new(3_000)));
    let policy = PolicyEngine::new();
    let nodes = vec![
        read_node("a", read_spec(&program, root, &sentinel, false), &[], 0),
        read_node("b", read_spec(&program, root, &sentinel, false), &[], 0),
    ];
    let cancelled = || false;
    let report = run_workflow_with_pool(
        nodes,
        &policy,
        &workflow_limits(2, 10),
        &workflow_config(&clock),
        &cancelled,
        Some(&pool),
    )
    .map_err(|error| error.to_string())?;
    let pool_peak = pool.snapshot().peak_in_flight;
    let mut out = pool_json(&pool);
    out["workflow"] = workflow_summary(&report);
    out["workflow_peak"] = json!(report.peak_in_flight);
    out["pool_peak"] = json!(pool_peak);
    out["workflow_peak_exceeds_pool"] = json!(report.peak_in_flight > pool_peak);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_queue_order() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = Arc::new(WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 3,
    })?);
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    struct Outcome {
        run_a: PooledRun,
        run_b: PooledRun,
        run_c: PooledRun,
        order: Vec<String>,
        queued_snapshot: Value,
    }
    let outcome = std::thread::scope(|scope| -> Result<Outcome, Box<dyn std::error::Error>> {
        let pool_a = Arc::clone(&pool);
        let cancel_a_thread = Arc::clone(&cancel_a);
        let (a_tx, a_rx) = mpsc::channel();
        scope.spawn(move || {
            let job = PoolJob::new("file_read", blocked_spec, None, None)
                .with_cancel(move || cancel_a_thread.load(Ordering::SeqCst));
            let _ = a_tx.send(pool_a.run(job));
        });
        expect_signal(&started_rx, "blocked pooled worker start")?;
        let order = Arc::new(Mutex::new(Vec::<String>::new()));
        let hook_count = Arc::new(AtomicUsize::new(0));
        let (b_tx, b_rx) = mpsc::channel();
        let pool_b = Arc::clone(&pool);
        let b_program = program.clone();
        let b_root = root.to_path_buf();
        let b_sentinel = sentinel.clone();
        let b_order = Arc::clone(&order);
        let b_hook = Arc::clone(&hook_count);
        scope.spawn(move || {
            let mut spec = read_spec(&b_program, &b_root, &b_sentinel, false);
            spec.on_spawned = Some(Box::new(move || {
                b_order
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .push("b".into());
            }));
            let job = PoolJob::new("file_read", spec, None, None).with_on_queued(move || {
                b_hook.fetch_add(1, Ordering::SeqCst);
                panic!("fixture on_queued panic");
            });
            let _ = b_tx.send(pool_b.run(job));
        });
        wait_until("first queued job hook", || {
            hook_count.load(Ordering::SeqCst) == 1
        })?;
        let after_hook = pool.snapshot();
        if after_hook.queued != 1 {
            return Err(format!("queued after on_queued panic was {}", after_hook.queued).into());
        }
        let (c_tx, c_rx) = mpsc::channel();
        let pool_c = Arc::clone(&pool);
        let c_program = program.clone();
        let c_root = root.to_path_buf();
        let c_sentinel = sentinel.clone();
        let c_order = Arc::clone(&order);
        scope.spawn(move || {
            let mut spec = read_spec(&c_program, &c_root, &c_sentinel, false);
            spec.on_spawned = Some(Box::new(move || {
                c_order
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .push("c".into());
            }));
            let job = PoolJob::new("file_read", spec, None, None);
            let _ = c_tx.send(pool_c.run(job));
        });
        wait_until("second queued job", || pool.snapshot().queued == 2)?;
        let snapshot = pool.snapshot();
        let queued_snapshot = json!({
            "active": snapshot.active,
            "queued": snapshot.queued,
            "peak_in_flight": snapshot.peak_in_flight,
            "peak_queued": snapshot.peak_queued,
        });
        cancel_a.store(true, Ordering::SeqCst);
        let _ = release_tx.send(());
        let run_a = expect_signal(&a_rx, "blocked pooled job result")?;
        let run_b = expect_signal(&b_rx, "first queued job result")?;
        let run_c = expect_signal(&c_rx, "second queued job result")?;
        let order = order
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        Ok(Outcome {
            run_a,
            run_b,
            run_c,
            order,
            queued_snapshot,
        })
    })?;
    let mut out = pool_json(&pool);
    out["run_a"] = run_summary(&outcome.run_a);
    out["run_b"] = run_summary(&outcome.run_b);
    out["run_c"] = run_summary(&outcome.run_c);
    out["queued_snapshot"] = outcome.queued_snapshot;
    out["spawn_order"] = json!(outcome.order);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_saturation() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = Arc::new(WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 1,
    })?);
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    let spawns_c = Arc::new(AtomicUsize::new(0));
    let (run_a, run_b, run_c, saturating_snapshot) = std::thread::scope(
        |scope| -> Result<(PooledRun, PooledRun, PooledRun, Value), Box<dyn std::error::Error>> {
            let pool_a = Arc::clone(&pool);
            let cancel_a_thread = Arc::clone(&cancel_a);
            let (a_tx, a_rx) = mpsc::channel();
            scope.spawn(move || {
                let job = PoolJob::new("file_read", blocked_spec, None, None)
                    .with_cancel(move || cancel_a_thread.load(Ordering::SeqCst));
                let _ = a_tx.send(pool_a.run(job));
            });
            expect_signal(&started_rx, "blocked pooled worker start")?;
            let pool_b = Arc::clone(&pool);
            let queued_program = program.clone();
            let queued_root = root.to_path_buf();
            let queued_sentinel = sentinel.clone();
            let (queued_tx, queued_rx) = mpsc::channel();
            let (b_tx, b_rx) = mpsc::channel();
            scope.spawn(move || {
                let spec = read_spec(&queued_program, &queued_root, &queued_sentinel, false);
                let job = PoolJob::new("file_read", spec, None, None).with_on_queued(move || {
                    let _ = queued_tx.send(());
                });
                let _ = b_tx.send(pool_b.run(job));
            });
            expect_signal(&queued_rx, "queued pooled job")?;
            let snapshot = pool.snapshot();
            let saturating_snapshot = json!({
                "active": snapshot.active,
                "queued": snapshot.queued,
                "peak_in_flight": snapshot.peak_in_flight,
                "peak_queued": snapshot.peak_queued,
            });
            let spawns_hook = Arc::clone(&spawns_c);
            let mut spec_c = read_spec(&program, root, &sentinel, false);
            spec_c.on_spawned = Some(Box::new(move || {
                spawns_hook.fetch_add(1, Ordering::SeqCst);
            }));
            let run_c = pool.run(PoolJob::new("file_read", spec_c, None, None));
            cancel_a.store(true, Ordering::SeqCst);
            let _ = release_tx.send(());
            let run_a = expect_signal(&a_rx, "blocked pooled job result")?;
            let run_b = expect_signal(&b_rx, "queued pooled job result")?;
            Ok((run_a, run_b, run_c, saturating_snapshot))
        },
    )?;
    let mut out = pool_json(&pool);
    out["saturating_snapshot"] = saturating_snapshot;
    out["run_a"] = run_summary(&run_a);
    out["run_b"] = run_summary(&run_b);
    out["run_c"] = run_summary(&run_c);
    out["saturated_job_spawns"] = json!(spawns_c.load(Ordering::SeqCst));
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_queue_timeout() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = Arc::new(WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 2,
    })?);
    let fixed = Arc::new(FixedClock::new(2_999));
    let clock = SharedClock(Arc::clone(&fixed));
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    struct Outcome {
        run_a: PooledRun,
        run_b: PooledRun,
        run_d: PooledRun,
        run_e: PooledRun,
        spawns_b: usize,
    }
    let outcome = std::thread::scope(|scope| -> Result<Outcome, Box<dyn std::error::Error>> {
        let pool_a = Arc::clone(&pool);
        let cancel_a_thread = Arc::clone(&cancel_a);
        let (a_tx, a_rx) = mpsc::channel();
        scope.spawn(move || {
            let job = PoolJob::new("file_read", blocked_spec, None, None)
                .with_cancel(move || cancel_a_thread.load(Ordering::SeqCst));
            let _ = a_tx.send(pool_a.run(job));
        });
        expect_signal(&started_rx, "blocked pooled worker start")?;
        let pool_b = Arc::clone(&pool);
        let queued_program = program.clone();
        let queued_root = root.to_path_buf();
        let queued_sentinel = sentinel.clone();
        let (queued_tx, queued_rx) = mpsc::channel();
        let (b_tx, b_rx) = mpsc::channel();
        let spawns_b_counter = Arc::new(AtomicUsize::new(0));
        let spawns_b_hook = Arc::clone(&spawns_b_counter);
        let clock_b = &clock;
        scope.spawn(move || {
            let mut spec = read_spec(&queued_program, &queued_root, &queued_sentinel, false);
            spec.on_spawned = Some(Box::new(move || {
                spawns_b_hook.fetch_add(1, Ordering::SeqCst);
            }));
            let job = PoolJob::new("file_read", spec, Some(clock_b), Some(3_000)).with_on_queued(
                move || {
                    let _ = queued_tx.send(());
                },
            );
            let _ = b_tx.send(pool_b.run(job));
        });
        expect_signal(&queued_rx, "queued timed-out job")?;
        fixed.advance(1);
        let run_b = expect_signal(&b_rx, "queued timed-out job result")?;
        let run_d = pool.run(PoolJob::new(
            "file_read",
            read_spec(&program, root, &sentinel, false),
            None,
            Some(3_000),
        ));
        cancel_a.store(true, Ordering::SeqCst);
        let _ = release_tx.send(());
        let run_a = expect_signal(&a_rx, "blocked pooled job result")?;
        let run_e = pool.run(PoolJob::new(
            "file_read",
            read_spec(&program, root, &sentinel, false),
            Some(&clock),
            None,
        ));
        let spawns_b = spawns_b_counter.load(Ordering::SeqCst);
        Ok(Outcome {
            run_a,
            run_b,
            run_d,
            run_e,
            spawns_b,
        })
    })?;
    let mut out = pool_json(&pool);
    out["run_a"] = run_summary(&outcome.run_a);
    out["run_b"] = run_summary(&outcome.run_b);
    out["run_d"] = run_summary(&outcome.run_d);
    out["run_e"] = run_summary(&outcome.run_e);
    out["timed_out_job_spawns"] = json!(outcome.spawns_b);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_queue_cancel() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = Arc::new(WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 2,
    })?);
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    let (run_a, run_b, run_c, spawns_b) = std::thread::scope(
        |scope| -> Result<(PooledRun, PooledRun, PooledRun, usize), Box<dyn std::error::Error>> {
            let pool_a = Arc::clone(&pool);
            let cancel_a_thread = Arc::clone(&cancel_a);
            let (a_tx, a_rx) = mpsc::channel();
            scope.spawn(move || {
                let job = PoolJob::new("file_read", blocked_spec, None, None)
                    .with_cancel(move || cancel_a_thread.load(Ordering::SeqCst));
                let _ = a_tx.send(pool_a.run(job));
            });
            expect_signal(&started_rx, "blocked pooled worker start")?;
            let pool_b = Arc::clone(&pool);
            let queued_program = program.clone();
            let queued_root = root.to_path_buf();
            let queued_sentinel = sentinel.clone();
            let cancel_b = Arc::new(AtomicBool::new(false));
            let cancel_b_job = Arc::clone(&cancel_b);
            let spawns_b_counter = Arc::new(AtomicUsize::new(0));
            let spawns_b_hook = Arc::clone(&spawns_b_counter);
            let (queued_tx, queued_rx) = mpsc::channel();
            let (b_tx, b_rx) = mpsc::channel();
            scope.spawn(move || {
                let mut spec = read_spec(&queued_program, &queued_root, &queued_sentinel, false);
                spec.on_spawned = Some(Box::new(move || {
                    spawns_b_hook.fetch_add(1, Ordering::SeqCst);
                }));
                let job = PoolJob::new("file_read", spec, None, None)
                    .with_cancel(move || cancel_b_job.load(Ordering::SeqCst))
                    .with_on_queued(move || {
                        let _ = queued_tx.send(());
                    });
                let _ = b_tx.send(pool_b.run(job));
            });
            expect_signal(&queued_rx, "queued cancelled job")?;
            cancel_b.store(true, Ordering::SeqCst);
            let run_b = expect_signal(&b_rx, "queued cancelled job result")?;
            cancel_a.store(true, Ordering::SeqCst);
            let _ = release_tx.send(());
            let run_a = expect_signal(&a_rx, "blocked pooled job result")?;
            let run_c = pool.run(PoolJob::new(
                "file_read",
                read_spec(&program, root, &sentinel, false),
                None,
                None,
            ));
            let spawns_b = spawns_b_counter.load(Ordering::SeqCst);
            Ok((run_a, run_b, run_c, spawns_b))
        },
    )?;
    let mut out = pool_json(&pool);
    out["run_a"] = run_summary(&run_a);
    out["run_b"] = run_summary(&run_b);
    out["run_c"] = run_summary(&run_c);
    out["cancelled_job_spawns"] = json!(spawns_b);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_queue_head_removal() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = Arc::new(WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 3,
    })?);
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    struct Outcome {
        run_a: PooledRun,
        run_b: PooledRun,
        run_c: PooledRun,
        run_d: PooledRun,
        queued_snapshot: Value,
    }
    let outcome = std::thread::scope(|scope| -> Result<Outcome, Box<dyn std::error::Error>> {
        let pool_a = Arc::clone(&pool);
        let cancel_a_thread = Arc::clone(&cancel_a);
        let (a_tx, a_rx) = mpsc::channel();
        scope.spawn(move || {
            let job = PoolJob::new("file_read", blocked_spec, None, None)
                .with_cancel(move || cancel_a_thread.load(Ordering::SeqCst));
            let _ = a_tx.send(pool_a.run(job));
        });
        expect_signal(&started_rx, "blocked pooled worker start")?;
        let (b_tx, b_rx) = mpsc::channel();
        let (c_tx, c_rx) = mpsc::channel();
        let cancel_b = Arc::new(AtomicBool::new(false));
        let cancel_c = Arc::new(AtomicBool::new(false));
        let (queued_b_tx, queued_b_rx) = mpsc::channel();
        let (queued_c_tx, queued_c_rx) = mpsc::channel();
        {
            let pool_b = Arc::clone(&pool);
            let b_program = program.clone();
            let b_root = root.to_path_buf();
            let b_sentinel = sentinel.clone();
            let b_cancel = Arc::clone(&cancel_b);
            scope.spawn(move || {
                let spec = read_spec(&b_program, &b_root, &b_sentinel, false);
                let job = PoolJob::new("file_read", spec, None, None)
                    .with_cancel(move || b_cancel.load(Ordering::SeqCst))
                    .with_on_queued(move || {
                        let _ = queued_b_tx.send(());
                    });
                let _ = b_tx.send(pool_b.run(job));
            });
            let pool_c = Arc::clone(&pool);
            let c_program = program.clone();
            let c_root = root.to_path_buf();
            let c_sentinel = sentinel.clone();
            let c_cancel = Arc::clone(&cancel_c);
            scope.spawn(move || {
                let spec = read_spec(&c_program, &c_root, &c_sentinel, false);
                let job = PoolJob::new("file_read", spec, None, None)
                    .with_cancel(move || c_cancel.load(Ordering::SeqCst))
                    .with_on_queued(move || {
                        let _ = queued_c_tx.send(());
                    });
                let _ = c_tx.send(pool_c.run(job));
            });
        }
        expect_signal(&queued_b_rx, "queued head job")?;
        expect_signal(&queued_c_rx, "queued non-head job")?;
        // Remove the non-head waiter first, then the head waiter; the next
        // queued job must still be granted after the lease holder releases.
        cancel_c.store(true, Ordering::SeqCst);
        let run_c = expect_signal(&c_rx, "non-head cancelled job result")?;
        wait_until("queue after non-head removal", || {
            pool.snapshot().queued == 1
        })?;
        cancel_b.store(true, Ordering::SeqCst);
        let run_b = expect_signal(&b_rx, "head cancelled job result")?;
        wait_until("empty queue after head removal", || {
            pool.snapshot().queued == 0
        })?;
        let (d_tx, d_rx) = mpsc::channel();
        let pool_d = Arc::clone(&pool);
        let d_program = program.clone();
        let d_root = root.to_path_buf();
        let d_sentinel = sentinel.clone();
        scope.spawn(move || {
            let spec = read_spec(&d_program, &d_root, &d_sentinel, false);
            let job = PoolJob::new("file_read", spec, None, None);
            let _ = d_tx.send(pool_d.run(job));
        });
        wait_until("remaining queued job", || pool.snapshot().queued == 1)?;
        let snapshot = pool.snapshot();
        let queued_snapshot = json!({
            "active": snapshot.active,
            "queued": snapshot.queued,
            "peak_queued": snapshot.peak_queued,
        });
        cancel_a.store(true, Ordering::SeqCst);
        let _ = release_tx.send(());
        let run_a = expect_signal(&a_rx, "blocked pooled job result")?;
        let run_d = expect_signal(&d_rx, "remaining queued job result")?;
        Ok(Outcome {
            run_a,
            run_b,
            run_c,
            run_d,
            queued_snapshot,
        })
    })?;
    let mut out = pool_json(&pool);
    out["run_a"] = run_summary(&outcome.run_a);
    out["run_b"] = run_summary(&outcome.run_b);
    out["run_c"] = run_summary(&outcome.run_c);
    out["run_d"] = run_summary(&outcome.run_d);
    out["queued_snapshot"] = outcome.queued_snapshot;
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_close_pool() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = Arc::new(WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 2,
    })?);
    let blocking = blocking_read_spec(&program, root, &sentinel);
    let Blocking {
        spec: blocked_spec,
        started_rx,
        release_tx,
        cancel: cancel_a,
    } = blocking;
    let (run_a, run_b, run_c, run_d) =
        std::thread::scope(
            |scope| -> Result<
                (PooledRun, PooledRun, PooledRun, PooledRun),
                Box<dyn std::error::Error>,
            > {
                let pool_a = Arc::clone(&pool);
                let cancel_a_thread = Arc::clone(&cancel_a);
                let (a_tx, a_rx) = mpsc::channel();
                scope.spawn(move || {
                    let job = PoolJob::new("file_read", blocked_spec, None, None)
                        .with_cancel(move || cancel_a_thread.load(Ordering::SeqCst));
                    let _ = a_tx.send(pool_a.run(job));
                });
                expect_signal(&started_rx, "blocked pooled worker start")?;
                let pool_b = Arc::clone(&pool);
                let queued_program = program.clone();
                let queued_root = root.to_path_buf();
                let queued_sentinel = sentinel.clone();
                let (queued_tx, queued_rx) = mpsc::channel();
                let (b_tx, b_rx) = mpsc::channel();
                scope.spawn(move || {
                    let spec = read_spec(&queued_program, &queued_root, &queued_sentinel, false);
                    let job =
                        PoolJob::new("file_read", spec, None, None).with_on_queued(move || {
                            let _ = queued_tx.send(());
                        });
                    let _ = b_tx.send(pool_b.run(job));
                });
                expect_signal(&queued_rx, "queued job before close")?;
                pool.close();
                let run_b = expect_signal(&b_rx, "queued job rejected on close")?;
                let run_c = pool.run(PoolJob::new(
                    "file_read",
                    read_spec(&program, root, &sentinel, false),
                    None,
                    None,
                ));
                cancel_a.store(true, Ordering::SeqCst);
                let _ = release_tx.send(());
                let run_a = expect_signal(&a_rx, "in-flight job on closed pool")?;
                let run_d = pool.run(PoolJob::new(
                    "file_read",
                    read_spec(&program, root, &sentinel, false),
                    None,
                    None,
                ));
                Ok((run_a, run_b, run_c, run_d))
            },
        )?;
    let mut out = pool_json(&pool);
    out["run_a"] = run_summary(&run_a);
    out["run_b"] = run_summary(&run_b);
    out["run_c"] = run_summary(&run_c);
    out["run_d"] = run_summary(&run_d);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_multi_tool() -> Result<Value, Box<dyn std::error::Error>> {
    let workspace = tempfile::tempdir()?;
    let root_a = workspace.path().join("project-a");
    let root_b = workspace.path().join("project-b");
    let root_c = workspace.path().join("project-c");
    for root in [&root_a, &root_b] {
        fs::create_dir_all(root.join("src"))?;
        fs::write(root.join("src/lib.rs"), ORIGINAL_SOURCE)?;
    }
    fs::create_dir_all(root_a.join("reports"))?;
    fs::write(root_a.join("reports/test-report.json"), REPORT)?;
    fs::write(root_a.join("src/validation.rs"), SOURCE_A)?;
    fs::create_dir_all(&root_c)?;
    let page = json!({
        "host": PAGE_HOST,
        "title": "Pool fixture page",
        "text": "first line\nsecond line\nthird line",
    });
    fs::write(root_c.join("page.json"), serde_json::to_vec(&page)?)?;
    let outside = tempfile::tempdir()?;
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY)?;
    let dryrun = worker_binary("impkeeper-dryrun-worker")?;
    let report = worker_binary("impkeeper-report-worker")?;
    let browser = worker_binary("impkeeper-browser-worker")?;
    let pool = Arc::new(WorkerPool::new(PoolLimits {
        max_workers: 2,
        max_queue: 4,
    })?);
    let barrier = Arc::new(PairGate::new());
    let mut specs = vec![
        ("report_read", report_spec(&report, &root_a, &sentinel)),
        ("file_read", read_spec(&dryrun, &root_a, &sentinel, false)),
        ("file_edit", edit_spec(&dryrun, &root_b, &sentinel)),
        (
            "browser_navigate",
            browser_spec(&browser, &root_c, &sentinel),
        ),
    ];
    for (_, spec) in specs.iter_mut() {
        let barrier = Arc::clone(&barrier);
        spec.on_spawned = Some(Box::new(move || {
            barrier.wait();
        }));
    }
    let runs: std::collections::BTreeMap<String, Value> = std::thread::scope(
        |scope| -> Result<std::collections::BTreeMap<String, Value>, Box<dyn std::error::Error>> {
            let (tx, rx) = mpsc::channel();
            for (tool, spec) in specs {
                let pool = Arc::clone(&pool);
                let tx = tx.clone();
                scope.spawn(move || {
                    let job = PoolJob::new(tool, spec, None, None);
                    let run = pool.run(job);
                    let _ = tx.send(run);
                });
            }
            drop(tx);
            let mut runs = std::collections::BTreeMap::new();
            for _ in 0..4 {
                let run = expect_signal(&rx, "multi-tool pooled job result")?;
                runs.insert(run.tool.clone(), run_summary(&run));
            }
            Ok(runs)
        },
    )?;
    let edited = fs::read_to_string(root_b.join("src/lib.rs")).unwrap_or_default();
    let read_only = fs::read_to_string(root_a.join("src/lib.rs")).unwrap_or_default();
    let mut out = pool_json(&pool);
    out["runs"] = json!(runs);
    out["edit_applied_in_project_b"] =
        json!(edited.contains(FIXED_LINE) && !edited.contains(ORIGINAL_LINE));
    out["project_a_unchanged"] = json!(read_only == ORIGINAL_SOURCE);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_timeout_and_panic_release() -> Result<Value, Box<dyn std::error::Error>> {
    let (project, _outside, sentinel) = setup_project()?;
    let program = worker_binary("impkeeper-dryrun-worker")?;
    let root = project.path();
    let pool = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 1,
    })?;
    let fixed = Arc::new(FixedClock::new(3_000));
    let clock = SharedClock(Arc::clone(&fixed));
    let mut timed_spec = read_spec(&program, root, &sentinel, true);
    let fixed_hook = Arc::clone(&fixed);
    timed_spec.on_started = Some(Box::new(move || {
        fixed_hook.advance(1);
    }));
    let run_a = pool.run(PoolJob::new(
        "file_read",
        timed_spec,
        Some(&clock),
        Some(3_001),
    ));
    let mut panicking_spec = read_spec(&program, root, &sentinel, true);
    panicking_spec.on_spawned = Some(Box::new(|| panic!("fixture hook panic")));
    let root_fragment = root.to_string_lossy().into_owned();
    let run_b = pool.run(PoolJob::new(
        "file_read",
        panicking_spec,
        Some(&clock),
        None,
    ));
    let orphan_workers_after_panic = worker_processes_with_cmdline_fragment(&root_fragment);
    let panic_clock = PanicAfterClock::new(3, 3_000);
    let supervisor_panic = pool.run(PoolJob::new(
        "file_read",
        read_spec(&program, root, &sentinel, true),
        Some(&panic_clock),
        Some(10_000),
    ));
    let supervisor_panic_orphans = worker_processes_with_cmdline_fragment(&root_fragment);
    let run_c = pool.run(PoolJob::new(
        "file_read",
        read_spec(&program, root, &sentinel, false),
        Some(&clock),
        None,
    ));
    let mut out = pool_json(&pool);
    out["run_a"] = run_summary(&run_a);
    out["run_b"] = run_summary(&run_b);
    out["run_c"] = run_summary(&run_c);
    out["supervisor_panic"] = run_summary(&supervisor_panic);
    out["orphan_workers_after_panic"] = json!(orphan_workers_after_panic);
    out["supervisor_panic_orphans"] = json!(supervisor_panic_orphans);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}

fn run_invalid_limits() -> Result<Value, Box<dyn std::error::Error>> {
    let outside = tempfile::tempdir()?;
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY)?;
    let zero_workers = WorkerPool::new(PoolLimits {
        max_workers: 0,
        max_queue: 0,
    })
    .err()
    .map(|error| error.code());
    let too_many_workers = WorkerPool::new(PoolLimits {
        max_workers: 5,
        max_queue: 0,
    })
    .err()
    .map(|error| error.code());
    let too_long_queue = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 17,
    })
    .err()
    .map(|error| error.code());
    let pool = WorkerPool::new(PoolLimits {
        max_workers: 1,
        max_queue: 0,
    })?;
    let spec = ProcessSpec {
        limits: None,
        program: PathBuf::from("/nonexistent/impkeeper-worker"),
        args: Vec::new(),
        current_dir: None,
        on_spawned: None,
        on_started: None,
    };
    let invalid_label = pool.run(PoolJob::new("bad label", spec, None, None));
    let mut out = pool_json(&pool);
    out["zero_workers"] = json!(zero_workers);
    out["too_many_workers"] = json!(too_many_workers);
    out["too_long_queue"] = json!(too_long_queue);
    out["invalid_label"] = run_summary(&invalid_label);
    out["outside_sentinel_unchanged"] = json!(sentinel_unchanged(&sentinel));
    Ok(out)
}
