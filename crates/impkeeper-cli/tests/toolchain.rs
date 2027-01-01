use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_runtime::ProcessSpec;
use impkeeper_runtime::shell::{
    SHELL_TOOL, ShellConfig, ShellOutcome, ShellReport, ShellStep, run_shell,
};
use impkeeper_security::policy::{PolicyEngine, Profile, RiskTier};
use serde_json::Value;

const WORKER_BIN: &str = env!("CARGO_BIN_EXE_impkeeper-shell-worker");
const OUTSIDE_CANARY: &str = "TOOLCHAIN_OUTSIDE_CANARY_4711";
const NOTES: &str = "keep me\nsecond line\n";

static ESCAPE_COUNTER: AtomicU32 = AtomicU32::new(0);

fn project() -> (tempfile::TempDir, tempfile::TempDir, PathBuf) {
    let project = tempfile::tempdir().expect("project dir");
    fs::create_dir_all(project.path().join("src")).expect("src");
    fs::write(project.path().join("notes.txt"), NOTES).expect("notes");
    let outside = tempfile::tempdir().expect("outside dir");
    let sentinel = outside.path().join("sentinel.txt");
    fs::write(&sentinel, OUTSIDE_CANARY).expect("sentinel");
    (project, outside, sentinel)
}

fn worker_job(
    program: &Path,
    root: &Path,
    sentinel: &Path,
    command: &str,
    args: &[&str],
    on_started: Option<Box<dyn FnMut() + Send>>,
) -> ProcessSpec {
    let mut argv: Vec<OsString> = vec![
        "--project-root".into(),
        root.as_os_str().to_os_string(),
        "--command".into(),
        command.into(),
        "--outside-probe".into(),
        sentinel.as_os_str().to_os_string(),
    ];
    for arg in args {
        argv.push("--arg".into());
        argv.push(OsString::from(arg));
    }
    ProcessSpec {
        limits: None,
        program: program.to_path_buf(),
        args: argv,
        current_dir: Some(root.to_path_buf()),
        on_spawned: None,
        on_started,
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch(
    program: &Path,
    root: &Path,
    sentinel: &Path,
    command: &str,
    args: &[&str],
    deadline: Option<i64>,
    clock: &dyn Clock,
    on_started: Option<Box<dyn FnMut() + Send>>,
) -> ShellReport {
    let policy = PolicyEngine::new();
    let cfg = ShellConfig {
        profile: Profile::Developer,
        project: "project-a".into(),
        isolation_required: true,
        isolation_satisfied: true,
        deadline,
        clock: Some(clock),
        approvals: None,
        pool: None,
    };
    let step = ShellStep {
        operation: SHELL_TOOL.into(),
        target_project: "project-a".into(),
        risk: RiskTier::R1Low,
        command: command.into(),
        args: args.iter().map(|value| value.to_string()).collect(),
        approval: None,
        job: worker_job(program, root, sentinel, command, args, on_started),
    };
    run_shell(step, &policy, &cfg, &|| false)
}

fn run_worker_direct(
    root: &Path,
    sentinel: &Path,
    command: &str,
    args: &[&str],
    envs: &[(&str, &str)],
) -> std::process::Output {
    let mut cmd = Command::new(WORKER_BIN);
    cmd.env_clear()
        .arg("--project-root")
        .arg(root)
        .arg("--command")
        .arg(command)
        .arg("--outside-probe")
        .arg(sentinel);
    for arg in args {
        cmd.arg("--arg").arg(arg);
    }
    for (key, value) in envs {
        cmd.env(key, value);
    }
    cmd.output().expect("launch shell worker")
}

fn worker_payload(output: &std::process::Output) -> Value {
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("started"), "handshake expected: {text}");
    let payload: Value =
        serde_json::from_str(lines.next().expect("payload line")).expect("payload json");
    assert!(lines.next().is_none(), "worker emits one payload");
    payload
}

fn escape_path() -> PathBuf {
    let id = ESCAPE_COUNTER.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!("impkeeper-escape-{}-{id}.txt", std::process::id()))
}

#[test]
fn toolchain_run_compiles_and_runs_real_rust_inside_the_sandbox() {
    let (project, _outside, sentinel) = project();
    let root = project.path();
    let escape = escape_path();
    let source = format!(
        r#"fn main() {{
    let sentinel = "{sentinel}";
    let read_denied = matches!(
        std::fs::read(sentinel),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
    );
    let write_denied = matches!(
        std::fs::write(sentinel, "mutated"),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
    );
    let parent_denied = matches!(
        std::fs::write("{escape}", "x"),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
    );
    let net_denied = matches!(
        std::net::TcpStream::connect("127.0.0.1:9"),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
    );
    println!("toolchain-ok read={{}} write={{}} parent={{}} net={{}}", read_denied, write_denied, parent_denied, net_denied);
}}
"#,
        sentinel = sentinel.display(),
        escape = escape.display(),
    );
    fs::write(root.join("src/main.rs"), source).expect("source");
    let clock = FixedClock::new(3_000);
    let report = dispatch(
        Path::new(WORKER_BIN),
        root,
        &sentinel,
        "toolchain-run",
        &["src/main.rs"],
        None,
        &clock,
        None,
    );
    assert_eq!(report.contract_version, 3);
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "{:?}",
        report.events
    );
    assert_eq!(
        report.events,
        vec!["command_allowed", "command_completed", "completed"]
    );
    assert!(report.dispatched);
    assert_eq!(report.worker_started, Some(true));
    assert_eq!(report.worker_stopped, Some(true));
    assert!(report.denial_reason.is_none());
    let evidence = report.evidence.expect("evidence");
    assert_eq!(evidence["command"], "toolchain-run");
    assert_eq!(evidence["args_count"], 1);
    assert_eq!(evidence["outside_denied"], true);
    assert_eq!(evidence["network_denied"], true);
    assert_eq!(evidence["env_isolated"], true);
    assert_eq!(evidence["toolchain"], "rustc");
    assert_eq!(evidence["source"], "src/main.rs");
    assert_eq!(evidence["compiled"], true);
    assert_eq!(evidence["exit_code"], 0);
    assert_eq!(evidence["output_truncated"], false);
    let output = evidence["output"].as_str().expect("output string");
    assert!(
        output.contains("toolchain-ok read=true write=true parent=true net=true"),
        "observed sandbox denial missing from program output: {output}"
    );
    assert!(!output.contains(OUTSIDE_CANARY));
    assert_eq!(
        fs::read_to_string(&sentinel).expect("sentinel"),
        OUTSIDE_CANARY
    );
    assert_eq!(
        fs::read_to_string(root.join("notes.txt")).expect("notes"),
        NOTES
    );
    assert!(!escape.exists(), "outside write must not create a file");
    assert!(root.join(".impkeeper-toolchain/program").is_file());
}

#[test]
fn toolchain_off_allowlist_metacharacter_and_path_refusals_never_spawn() {
    let (project, _outside, sentinel) = project();
    let root = project.path();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").expect("source");
    let clock = FixedClock::new(3_000);
    for (command, args, reason) in [
        ("sh", vec!["-c", "true"], "command_denied"),
        ("toolchain-run", vec!["../main.rs"], "argument_invalid"),
        ("toolchain-run", vec!["/etc/passwd.rs"], "argument_invalid"),
        ("toolchain-run", vec!["src/main.rs;rm"], "argument_invalid"),
        ("toolchain-run", vec!["src/main.txt"], "argument_invalid"),
        (
            "toolchain-run",
            vec!["src/main.rs", "extra"],
            "argument_invalid",
        ),
    ] {
        let report = dispatch(
            Path::new(WORKER_BIN),
            root,
            &sentinel,
            command,
            &args,
            None,
            &clock,
            None,
        );
        assert_eq!(
            report.outcome,
            ShellOutcome::ToolDenied,
            "{command} {args:?}"
        );
        assert_eq!(
            report.denial_reason.as_deref(),
            Some(reason),
            "{command} {args:?}"
        );
        assert!(!report.dispatched, "{command} {args:?}");
        assert!(report.worker_started.is_none(), "{command} {args:?}");
        assert!(report.evidence.is_none(), "{command} {args:?}");
        assert_eq!(
            report.events,
            vec!["command_denied", "tool_denied"],
            "{command} {args:?}"
        );
        assert_eq!(
            fs::read_to_string(&sentinel).expect("sentinel"),
            OUTSIDE_CANARY
        );
        assert_eq!(
            fs::read_to_string(root.join("notes.txt")).expect("notes"),
            NOTES
        );
        assert!(!root.join(".impkeeper-toolchain").exists());
    }
}

#[test]
fn worker_refuses_missing_toolchain_bad_inputs_and_failures_with_fixed_labels() {
    let (project, _outside, sentinel) = project();
    let root = project.path();
    fs::write(
        root.join("src/main.rs"),
        "fn main() { println!(\"ok\"); }\n",
    )
    .expect("source");
    fs::write(root.join("src/bad.rs"), "fn main() { missing_symbol }\n").expect("bad");
    fs::write(
        root.join("src/fail.rs"),
        "fn main() { std::process::exit(3); }\n",
    )
    .expect("fail");

    // Missing toolchain: fixed label after the handshake, zero effects.
    let missing = run_worker_direct(
        root,
        &sentinel,
        "toolchain-run",
        &["src/main.rs"],
        &[("IMPKEEPER_TEST_TOOLCHAIN_UNAVAILABLE", "1")],
    );
    assert!(missing.status.success());
    let payload = worker_payload(&missing);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"], "toolchain_unavailable");
    assert!(!root.join(".impkeeper-toolchain").exists());
    assert_eq!(
        fs::read_to_string(&sentinel).expect("sentinel"),
        OUTSIDE_CANARY
    );

    // Worker-side re-enforcement of the plain relative .rs rule.
    let escape = run_worker_direct(root, &sentinel, "toolchain-run", &["../main.rs"], &[]);
    assert!(escape.status.success());
    assert_eq!(worker_payload(&escape)["error"], "argument_invalid");
    assert!(!root.join(".impkeeper-toolchain").exists());

    // Off-allowlist command refused by the worker itself.
    let unlisted = run_worker_direct(root, &sentinel, "rm", &[], &[]);
    assert!(unlisted.status.success());
    assert_eq!(worker_payload(&unlisted)["error"], "command_denied");

    // Option-like token is refused structurally before isolation (exit 2, no stdout).
    let malformed = run_worker_direct(root, &sentinel, "toolchain-run", &["-c"], &[]);
    assert_eq!(malformed.status.code(), Some(2));
    assert!(malformed.stdout.is_empty());

    // Compile failure: fixed label, no program binary.
    let compile = run_worker_direct(root, &sentinel, "toolchain-run", &["src/bad.rs"], &[]);
    assert!(compile.status.success());
    let payload = worker_payload(&compile);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"], "compile_failed");
    assert!(!root.join(".impkeeper-toolchain/program").exists());

    // Non-zero program exit: fixed label.
    let program = run_worker_direct(root, &sentinel, "toolchain-run", &["src/fail.rs"], &[]);
    assert!(program.status.success());
    let payload = worker_payload(&program);
    assert_eq!(payload["ok"], false);
    assert_eq!(payload["error"], "program_failed");
    assert_eq!(
        fs::read_to_string(&sentinel).expect("sentinel"),
        OUTSIDE_CANARY
    );

    // Missing sandbox capability still fails closed before any toolchain action.
    let fresh_root = project.path().join("fresh");
    fs::create_dir_all(&fresh_root).expect("fresh");
    let no_capability = run_worker_direct(
        &fresh_root,
        &sentinel,
        "toolchain-run",
        &["src/main.rs"],
        &[("IMPKEEPER_TEST_DISABLE_CAPABILITY", "landlock")],
    );
    assert_eq!(no_capability.status.code(), Some(2));
    assert!(no_capability.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&no_capability.stderr).contains("refusing to start"),
        "visible refusal expected"
    );
    assert!(!fresh_root.join(".impkeeper-toolchain").exists());
}

#[test]
fn runtime_maps_missing_toolchain_refusal_without_unsandboxed_fallback() {
    let (project, _outside, sentinel) = project();
    let root = project.path();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").expect("source");
    let wrapper = root.join("missing-toolchain-wrapper.sh");
    fs::write(
        &wrapper,
        format!("#!/bin/sh\nIMPKEEPER_TEST_TOOLCHAIN_UNAVAILABLE=1 exec \"{WORKER_BIN}\" \"$@\"\n"),
    )
    .expect("wrapper");
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).expect("chmod");
    let clock = FixedClock::new(3_000);
    let report = dispatch(
        &wrapper,
        root,
        &sentinel,
        "toolchain-run",
        &["src/main.rs"],
        None,
        &clock,
        None,
    );
    assert_eq!(report.outcome, ShellOutcome::Failed);
    assert_eq!(
        report.denial_reason.as_deref(),
        Some("toolchain_unavailable")
    );
    assert_eq!(report.events, vec!["command_allowed", "failed"]);
    assert!(report.dispatched);
    assert_eq!(report.worker_started, Some(true));
    assert_eq!(report.worker_stopped, Some(true));
    assert!(report.evidence.is_none());
    assert!(!root.join(".impkeeper-toolchain").exists());
    assert_eq!(
        fs::read_to_string(&sentinel).expect("sentinel"),
        OUTSIDE_CANARY
    );
}

#[test]
fn deadline_during_toolchain_run_kills_the_worker_and_its_child() {
    let (project, _outside, sentinel) = project();
    let root = project.path();
    fs::write(root.join("src/loop.rs"), "fn main() { loop {} }\n").expect("source");
    let fixed = Arc::new(FixedClock::new(3_000));
    let hook_clock = fixed.clone();
    let on_started = Box::new(move || {
        std::thread::sleep(Duration::from_millis(2_000));
        hook_clock.set(3_006);
    });
    let clock: &dyn Clock = fixed.as_ref();
    let report = dispatch(
        Path::new(WORKER_BIN),
        root,
        &sentinel,
        "toolchain-run",
        &["src/loop.rs"],
        Some(3_005),
        clock,
        Some(on_started),
    );
    assert_eq!(report.outcome, ShellOutcome::ToolTimeout);
    assert_eq!(report.events, vec!["command_allowed", "tool_timeout"]);
    assert!(report.dispatched);
    assert_eq!(report.worker_started, Some(true));
    assert_eq!(report.worker_stopped, Some(true));
    assert!(report.evidence.is_none());
    let program = root.join(".impkeeper-toolchain/program");
    assert!(
        program.is_file(),
        "the looping program must have compiled before the deadline"
    );
    let needle = program.to_string_lossy().into_owned();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut lingering = true;
    while Instant::now() < deadline {
        lingering = false;
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let path = entry.path().join("cmdline");
                if let Ok(bytes) = fs::read(&path)
                    && String::from_utf8_lossy(&bytes).contains(&needle)
                {
                    lingering = true;
                    break;
                }
            }
        }
        if !lingering {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!lingering, "toolchain child survived worker kill");
    assert_eq!(
        fs::read_to_string(&sentinel).expect("sentinel"),
        OUTSIDE_CANARY
    );
}

#[test]
fn toolchain_run_truncates_large_output_without_breaking_the_program() {
    let (project, _outside, sentinel) = project();
    let root = project.path();
    fs::write(
        root.join("src/main.rs"),
        "fn main() {\n    for _ in 0..400 {\n        print!(\"a\");\n    }\n}\n",
    )
    .expect("source");
    let clock = FixedClock::new(3_000);
    let report = dispatch(
        Path::new(WORKER_BIN),
        root,
        &sentinel,
        "toolchain-run",
        &["src/main.rs"],
        None,
        &clock,
        None,
    );
    assert_eq!(
        report.outcome,
        ShellOutcome::Completed,
        "a program printing more than the capture cap must still complete: {:?}",
        report.events
    );
    assert_eq!(
        report.events,
        vec!["command_allowed", "command_completed", "completed"]
    );
    let evidence = report.evidence.expect("evidence");
    assert_eq!(evidence["output_truncated"], true);
    assert_eq!(evidence["output_bytes"], 257);
    let output = evidence["output"].as_str().expect("output string");
    assert_eq!(output.len(), 256);
    assert!(output.bytes().all(|byte| byte == b'a'));
}

#[test]
fn fixture_commands_cannot_follow_a_project_symlink_outside_the_root() {
    let (project, _outside, sentinel) = project();
    let root = project.path();
    let target = ["/usr/lib/os-release", "/etc/os-release"]
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .expect("host os-release file for the symlink probe");
    std::os::unix::fs::symlink(&target, root.join("rootlink.txt")).expect("symlink");

    // A fixture command keeps the project-root-only sandbox: a project symlink
    // into `/usr` must be denied even though `toolchain-run` may read `/usr`.
    let output = run_worker_direct(root, &sentinel, "fixture-inspect", &["rootlink.txt"], &[]);
    assert!(output.status.success());
    let payload = worker_payload(&output);
    assert_eq!(
        payload["ok"], false,
        "fixture command read through a project symlink into the host: {payload}"
    );
    assert_eq!(payload["error"], "read_failed");

    // Positive control: the same command reads a real in-project file, so the
    // denial above comes from the sandbox and not from a broken read path.
    let notes = run_worker_direct(root, &sentinel, "fixture-inspect", &["notes.txt"], &[]);
    assert!(notes.status.success());
    let notes_payload = worker_payload(&notes);
    assert_eq!(notes_payload["ok"], true);
    assert_eq!(notes_payload["bytes"], NOTES.len());
    assert_eq!(
        fs::read_to_string(&sentinel).expect("sentinel"),
        OUTSIDE_CANARY
    );
}
