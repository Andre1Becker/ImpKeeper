//! Fixture-backed runner tests for FT-04a (runner contract 43): an isolated
//! Git worktree per task from a host base commit, one reversible multi-file
//! patch through the gated file-change path, a bounded redacted Git diff,
//! existing-edit protection, pre-gate refusals with zero effects and restart
//! replay without a repeated apply. Every assertion is fixture/loopback
//! evidence: a real local Git repository, scripted loopback `FixtureServer`
//! provider turns and temporary databases; no live call, credential or network
//! beyond loopback.

mod support;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::thread;
use std::time::Duration;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::impact::ImpactBudget;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::runner::{
    PATCH_CALL_ID, RUNNER_CONTRACT_VERSION, RunnerOutcome, RunnerProviderAuth, RunnerRequest,
    RunnerRoute, WorktreeConfig, run_next_task_with_worktree,
};
use impkeeper_orchestrator::{FileChangeScope, Orchestrator, SteerUpdate};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_runtime::{APPLY_REPOSITORY_PATCH_TOOL, RepositoryPatchOutcome, ToolJob};
use impkeeper_security::policy::{PolicyEngine, ProjectPolicy};
use impkeeper_storage::registry::{AgentProfileDraft, ProjectDraft};
use impkeeper_storage::{JournalState, ReplayOutcome};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const GOAL: &str = "Apply a reversible multi-file patch in the isolated task worktree.";
const ANSWER: &str = "The patch was applied and reviewed.";
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn fixed_clock(now: i64) -> (Arc<FixedClock>, Arc<dyn Clock>) {
    let fixed = Arc::new(FixedClock::new(now));
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(fixed.clone()));
    (fixed, clock)
}

fn open_orchestrator(db_path: &Path, clock: &dyn Clock) -> Orchestrator {
    let mut random = DeterministicRandom::new(7);
    let mut orch = Orchestrator::open(db_path, clock, &mut random).expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.com",
        ])
        .args(args)
        .output()
        .expect("git");
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Builds a real Git checkout named `project-a` with committed base files, a
/// dirty main-checkout edit and a foreign untracked file. Returns the checkout
/// root and the worktree location outside it.
fn git_project(dir: &Path) -> (PathBuf, PathBuf) {
    let root = dir.join(PROJECT);
    fs::create_dir_all(root.join("src")).expect("repo dirs");
    fs::write(root.join(REPORT_NAME), REPORT).expect("report");
    fs::write(root.join("src/a.txt"), "old\n").expect("a");
    fs::write(root.join("src/remove.txt"), "gone\n").expect("remove");
    fs::set_permissions(root.join("src/a.txt"), fs::Permissions::from_mode(0o755)).expect("mode");
    git(&root, &["init", "-q"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    // Existing/foreign edits in the main checkout must stay untouched.
    fs::write(root.join("src/a.txt"), "MAIN_DIRTY\n").expect("main dirty");
    fs::write(root.join("foreign.txt"), "FOREIGN_MAIN_EDIT\n").expect("foreign main");
    let location = dir.join("worktrees");
    fs::create_dir_all(&location).expect("worktree location");
    (root, location)
}

fn file_job(root: &Path) -> ToolJob {
    let path = root.join(REPORT_NAME);
    ToolJob::InProcess(Box::new(
        move |ctx: impkeeper_runtime::ToolContext| -> Option<Vec<u8>> {
            ctx.started();
            fs::read(&path).ok()
        },
    ))
}

fn request<'a>(root: &'a Path, base_url: &'a str, approve_read: bool) -> RunnerRequest<'a> {
    RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: GOAL,
        project_root: root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read,
        route: RunnerRoute {
            base_url,
            model_id: "fixture-model",
            model_version: "1",
            max_output_tokens: Some(256),
        },
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover: None,
    }
}

fn sse_patch_turn(id: &str, arguments: Value) -> Vec<u8> {
    let text = json!({
        "id": "ft04a-tool-turn",
        "choices": [{"delta": {"content": "I will patch the worktree."}}]
    });
    let call = json!({
        "id": "ft04a-tool-turn",
        "choices": [{"delta": {"tool_calls": [{
            "index": 0,
            "id": id,
            "function": {
                "name": APPLY_REPOSITORY_PATCH_TOOL,
                "arguments": arguments.to_string(),
            }
        }]}}]
    });
    let finish = json!({"choices": [{"finish_reason": "tool_calls"}]});
    format!("data: {text}\n\ndata: {call}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn sse_text_turn(text: &str) -> Vec<u8> {
    let delta = json!({
        "id": "ft04a-answer-turn",
        "choices": [{"delta": {"content": text}}]
    });
    let finish = json!({"choices": [{"finish_reason": "stop"}]});
    format!("data: {delta}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn quota_error_response() -> FixtureResponse {
    FixtureResponse::json(
        429,
        &json!({"error": {"code": "insufficient_quota", "message": "quota exhausted"}}),
    )
}

fn journal_count(db_path: &Path) -> usize {
    let connection = rusqlite::Connection::open(db_path).expect("journal connection");
    connection
        .query_row(
            "SELECT COUNT(*) FROM journal WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
            |row| row.get::<_, i64>(0),
        )
        .expect("journal count") as usize
}

fn file_change_count(db_path: &Path) -> usize {
    let connection = rusqlite::Connection::open(db_path).expect("file change connection");
    connection
        .query_row(
            "SELECT COUNT(*) FROM task_file_changes WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
            |row| row.get::<_, i64>(0),
        )
        .expect("file change count") as usize
}

fn ledger_count(db_path: &Path) -> usize {
    let connection = rusqlite::Connection::open(db_path).expect("ledger connection");
    connection
        .query_row(
            "SELECT COUNT(*) FROM task_impact_ledger WHERE project_id = ?1 AND task_id = ?2",
            rusqlite::params![PROJECT, TASK],
            |row| row.get::<_, i64>(0),
        )
        .expect("ledger count") as usize
}

fn applied_event_count(orch: &Orchestrator) -> usize {
    match orch.database().replay(PROJECT, TASK, None).expect("replay") {
        ReplayOutcome::Events(page) => page
            .events
            .iter()
            .filter(|event| event.event_type == EventType::FileChangeApplied)
            .count(),
        ReplayOutcome::ResyncRequired { .. } => panic!("unexpected resync"),
    }
}

fn patch_key() -> String {
    format!("{PROJECT}:{TASK}:attempt1:{APPLY_REPOSITORY_PATCH_TOOL}")
}

fn multi_file_arguments() -> Value {
    json!({"changes": [
        {"path": "src/a.txt", "operation": "replace", "content": "new\n"},
        {"path": "src/created.txt", "operation": "create", "content": "created\n"},
        {"path": "src/remove.txt", "operation": "delete"}
    ]})
}

/// Registers the project with an agent profile of the given effective
/// autonomy level for the policy gate.
fn register_project_level(orch: &mut Orchestrator, root: &Path, level: &str) {
    let db = orch.database_mut();
    db.create_agent_profile(
        &AgentProfileDraft {
            name: "Helper".into(),
            slug: Some("helper".into()),
            instructions: None,
            preferred_model: None,
            autonomy_level: Some(level.into()),
        },
        100,
    )
    .expect("profile");
    db.create_project(
        &ProjectDraft {
            name: "Project".into(),
            slug: Some(PROJECT.into()),
            root: root.to_string_lossy().into_owned(),
            policy_preset: "standard".into(),
            agent_profile: "helper".into(),
            adopt: true,
            indexing: None,
        },
        100,
        &[],
    )
    .expect("project");
}

fn set_impact_budget(orch: &mut Orchestrator, budget: ImpactBudget) {
    let mut engine = PolicyEngine::new();
    engine.set_project_policy(
        PROJECT,
        ProjectPolicy {
            denied_operations: Vec::new(),
            preauthorized_r3_operations: vec![],
            impact_budget: Some(budget),
        },
    );
    orch.set_host_policy(engine);
}

#[test]
fn worktree_patch_applies_multi_file_revert_restores_exact_and_diff_is_bounded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-worktree.sqlite");
    let (root, location) = git_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_patch_turn("call-patch", multi_file_arguments())),
        FixtureResponse::sse(sse_text_turn(ANSWER)),
    ]);
    let base_url = server.base_url();
    let req = request(&root, &base_url, true);
    let worktree = WorktreeConfig {
        location_root: &location,
        base_commit: "HEAD",
        shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
    };
    let outcome = run_next_task_with_worktree(
        &mut orch,
        &req,
        file_job(&root),
        clock.clone(),
        &redactor,
        None,
        Some(&worktree),
    )
    .expect("run task");
    assert_eq!(outcome.contract_version, RUNNER_CONTRACT_VERSION);
    assert_eq!(outcome.outcome, "completed", "{outcome:?}");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(outcome.provider_turns, 2);
    assert_eq!(outcome.journal_state, Some("confirmed"));
    assert!(outcome.tool_dispatched);
    assert_eq!(server.request_count(), 2);

    // The isolated worktree received the multi-file change; the main checkout
    // dirty and foreign edits stayed untouched with zero overwrite.
    let worktree_root = location.join(format!("{PROJECT}-{TASK}-a1"));
    assert_eq!(
        fs::read_to_string(worktree_root.join("src/a.txt")).expect("a"),
        "new\n"
    );
    assert_eq!(
        fs::read_to_string(worktree_root.join("src/created.txt")).expect("created"),
        "created\n"
    );
    assert!(!worktree_root.join("src/remove.txt").exists());
    assert_eq!(
        fs::read_to_string(root.join("src/a.txt")).expect("main a"),
        "MAIN_DIRTY\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("foreign.txt")).expect("foreign"),
        "FOREIGN_MAIN_EDIT\n"
    );
    assert!(!root.join("src/created.txt").exists());
    assert_eq!(
        fs::read_to_string(root.join("src/remove.txt")).expect("main remove"),
        "gone\n"
    );

    // Exactly one confirmed patch journal row with metadata, bounded diff and
    // an honest truncation flag; every change is a normal recorded file change.
    assert_eq!(journal_count(&db_path), 1);
    assert_eq!(file_change_count(&db_path), 3);
    let journal = orch.database().get_journal(&patch_key()).expect("journal");
    assert_eq!(journal.state, JournalState::Confirmed);
    let receipt = journal.receipt.clone().expect("receipt");
    let retained: RepositoryPatchOutcome =
        serde_json::from_value(receipt["repository_patch"].clone()).expect("patch receipt");
    assert_eq!(retained.changes.len(), 3);
    assert!(!retained.truncated);
    assert!(retained.diff.len() <= impkeeper_runtime::MAX_WORKTREE_DIFF_BYTES);
    assert!(retained.diff.contains("+new"));
    assert!(retained.diff.contains("+created"));
    assert!(retained.diff.contains("-gone"));
    assert!(!retained.diff.contains("MAIN_DIRTY"));
    assert!(!retained.diff.contains("FOREIGN_MAIN_EDIT"));
    // The returned and stored diff never embeds the absolute worktree path.
    let location_text = fs::canonicalize(&location)
        .expect("canonical location")
        .to_string_lossy()
        .into_owned();
    assert!(!retained.diff.contains(&location_text), "{}", retained.diff);
    assert!(
        retained
            .changes
            .iter()
            .all(|change| change.change_id.len() <= 64)
    );

    // The model received the same bounded result with its matching call id.
    let requests = server.requests();
    let second = requests[1].body_json().expect("second request");
    let messages = second["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(roles, vec!["system", "user", "assistant", "tool"]);
    assert_eq!(messages[2]["tool_calls"][0]["id"], "call-patch");
    assert_eq!(
        messages[2]["tool_calls"][0]["function"]["name"],
        APPLY_REPOSITORY_PATCH_TOOL
    );
    assert_eq!(messages[3]["tool_call_id"], "call-patch");
    let model_result: RepositoryPatchOutcome =
        serde_json::from_str(messages[3]["content"].as_str().expect("tool content"))
            .expect("tool result");
    assert_eq!(model_result, retained);

    // Revert through the unchanged file-change gate restores every original
    // file exactly (content, deletion and mode) and keeps the main checkout
    // untouched.
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    let steps = [1, 2];
    let scope = FileChangeScope {
        project_id: PROJECT,
        task_id: TASK,
        expected_version: outcome.task_version.expect("version"),
        proof: None,
        steps: &steps,
    };
    assert_eq!(task.status.as_str(), "completed");
    for change in retained.changes.iter().rev() {
        orch.revert_file_change(&worktree_root, &scope, &change.change_id, clock.as_ref())
            .expect("revert");
    }
    assert_eq!(
        fs::read_to_string(worktree_root.join("src/a.txt")).expect("a"),
        "old\n"
    );
    assert_eq!(
        fs::metadata(worktree_root.join("src/a.txt"))
            .expect("meta")
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert!(!worktree_root.join("src/created.txt").exists());
    assert_eq!(
        fs::read_to_string(worktree_root.join("src/remove.txt")).expect("restored"),
        "gone\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("src/a.txt")).expect("main a"),
        "MAIN_DIRTY\n"
    );
}

#[test]
fn dirty_target_is_refused_with_zero_overwrite_journal_or_provider_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-dirty-target.sqlite");
    let (root, location) = git_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    // Allocate once through the public helper and leave a pre-existing edit.
    let allocated = impkeeper_orchestrator::worktree::allocate_task_worktree(
        &root, &location, PROJECT, TASK, 1, "HEAD",
    )
    .expect("allocate");
    fs::write(
        allocated.root.join("src/foreign.txt"),
        "PRE_EXISTING_EDIT\n",
    )
    .expect("dirty worktree");
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_patch_turn("call-patch", multi_file_arguments())),
        FixtureResponse::sse(sse_text_turn("must not be consumed")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, &base_url, true);
    let worktree = WorktreeConfig {
        location_root: &location,
        base_commit: "HEAD",
        shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
    };
    let outcome = run_next_task_with_worktree(
        &mut orch,
        &req,
        file_job(&root),
        clock.clone(),
        &redactor,
        None,
        Some(&worktree),
    )
    .expect("run task");
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("worktree_target_dirty"));
    assert_eq!(outcome.provider_turns, 0);
    assert!(!outcome.tool_dispatched);
    assert_eq!(server.request_count(), 0);
    assert_eq!(journal_count(&db_path), 0);
    assert_eq!(file_change_count(&db_path), 0);
    assert_eq!(
        fs::read_to_string(allocated.root.join("src/foreign.txt")).expect("preserved"),
        "PRE_EXISTING_EDIT\n"
    );
    assert_eq!(
        fs::read_to_string(allocated.root.join("src/a.txt")).expect("base content"),
        "old\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("src/a.txt")).expect("main dirty"),
        "MAIN_DIRTY\n"
    );
}

#[test]
fn symlink_escape_is_refused_before_dispatch_gate_with_zero_effects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-escape.sqlite");
    let outside = dir.path().join("outside.txt");
    fs::write(&outside, "OUTSIDE_CANARY\n").expect("outside");
    let (root, location) = git_project(dir.path());
    std::os::unix::fs::symlink(&outside, root.join("src/escape.txt")).expect("symlink");
    git(&root, &["add", "src/escape.txt"]);
    git(&root, &["commit", "-q", "-m", "symlink"]);
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_patch_turn(
            "call-escape",
            json!({"changes": [{
                "path": "src/escape.txt",
                "operation": "replace",
                "content": "hacked\n"
            }]}),
        )),
        FixtureResponse::sse(sse_text_turn("must not be consumed")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, &base_url, true);
    let worktree = WorktreeConfig {
        location_root: &location,
        base_commit: "HEAD",
        shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
    };
    let outcome = run_next_task_with_worktree(
        &mut orch,
        &req,
        file_job(&root),
        clock.clone(),
        &redactor,
        None,
        Some(&worktree),
    )
    .expect("run task");
    assert_eq!(outcome.outcome, "failed");
    assert_eq!(outcome.reason.as_deref(), Some("patch_path_outside_root"));
    assert_eq!(outcome.journal_state, None);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.provider_turns, 1);
    assert_eq!(server.request_count(), 1);
    assert_eq!(journal_count(&db_path), 0);
    assert_eq!(file_change_count(&db_path), 0);
    assert_eq!(
        fs::read_to_string(&outside).expect("outside unchanged"),
        "OUTSIDE_CANARY\n"
    );
}

#[test]
fn restart_after_confirmed_patch_replays_synpatch01_without_repeating_the_apply() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-patch-restart.sqlite");
    let (root, location) = git_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_patch_turn("call-patch", multi_file_arguments())),
        quota_error_response(),
    ]);
    let base_url = server.base_url();
    let req = request(&root, &base_url, true);
    let worktree = WorktreeConfig {
        location_root: &location,
        base_commit: "HEAD",
        shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
    };
    let first = run_next_task_with_worktree(
        &mut orch,
        &req,
        file_job(&root),
        clock.clone(),
        &redactor,
        None,
        Some(&worktree),
    )
    .expect("first run");
    assert_eq!(first.outcome, "waiting", "{first:?}");
    assert_eq!(first.wait_reason.as_deref(), Some("quota"));
    assert_eq!(first.journal_state, Some("confirmed"));
    assert_eq!(journal_count(&db_path), 1);
    assert_eq!(file_change_count(&db_path), 3);
    assert_eq!(applied_event_count(&orch), 3);

    // The worktree content now differs from what the patch applied: a restart
    // that repeated the apply would overwrite this sentinel.
    let worktree_root = location.join(format!("{PROJECT}-{TASK}-a1"));
    fs::write(worktree_root.join("src/a.txt"), "AFTER_CONFIRMED_PATCH\n").expect("sentinel");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    let resumed = orch
        .resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("resume waiting task");
    assert_eq!(resumed.status.as_str(), "queued");

    let server2 = FixtureServer::start(vec![FixtureResponse::sse(sse_text_turn(ANSWER))]);
    let base_url2 = server2.base_url();
    let req2 = request(&root, &base_url2, true);
    let second = run_next_task_with_worktree(
        &mut orch,
        &req2,
        file_job(&root),
        clock.clone(),
        &redactor,
        None,
        Some(&worktree),
    )
    .expect("resumed run");
    assert_eq!(second.outcome, "completed", "{second:?}");
    assert_eq!(second.answer.as_deref(), Some(ANSWER));
    assert_eq!(second.provider_turns, 1);
    assert!(!second.tool_dispatched);
    assert_eq!(second.journal_state, Some("confirmed"));
    assert_eq!(server2.request_count(), 1);
    assert_eq!(journal_count(&db_path), 1);
    assert_eq!(file_change_count(&db_path), 3);
    assert_eq!(applied_event_count(&orch), 3);
    assert_eq!(
        fs::read_to_string(worktree_root.join("src/a.txt")).expect("sentinel stayed"),
        "AFTER_CONFIRMED_PATCH\n"
    );
    let body = server2.requests()[0].body_json().expect("resumed body");
    assert!(body.get("tools").is_none());
    let messages = body["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["role"].as_str())
        .collect();
    assert_eq!(roles, vec!["system", "user", "assistant", "tool"]);
    assert_eq!(messages[2]["tool_calls"][0]["id"], PATCH_CALL_ID);
    assert_eq!(
        messages[2]["tool_calls"][0]["function"]["name"],
        APPLY_REPOSITORY_PATCH_TOOL
    );
    assert_eq!(messages[3]["tool_call_id"], PATCH_CALL_ID);
    let replayed: RepositoryPatchOutcome =
        serde_json::from_str(messages[3]["content"].as_str().expect("tool content"))
            .expect("replayed result");
    assert_eq!(replayed.changes.len(), 3);
}

fn assert_zero_effect_refusal(
    outcome: &RunnerOutcome,
    db_path: &Path,
    server_requests: usize,
    files_before: &[(PathBuf, String)],
    ledger_before: usize,
    label: &str,
) {
    assert_eq!(outcome.outcome, "failed", "{outcome:?}");
    assert_eq!(outcome.reason.as_deref(), Some(label), "{outcome:?}");
    assert_eq!(outcome.provider_turns, 1);
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert_eq!(server_requests, 1);
    assert_eq!(journal_count(db_path), 0);
    assert_eq!(file_change_count(db_path), 0);
    assert_eq!(ledger_count(db_path), ledger_before);
    for (path, expected) in files_before {
        assert_eq!(
            fs::read_to_string(path).expect("file preserved"),
            *expected,
            "{}",
            path.display()
        );
    }
}

#[test]
fn refusal_matrix_policy_steering_invalid_content_and_secret_content_zero_effects() {
    // Policy/autonomy denial: effective level `assistant` asks for R2Modify,
    // which has no approval flow for file changes.
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("runner-policy.sqlite");
        let (root, location) = git_project(dir.path());
        let (_fixed, clock) = fixed_clock(1_000);
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        register_project_level(&mut orch, &root, "assistant");
        let server = FixtureServer::start(vec![
            FixtureResponse::sse(sse_patch_turn("call-patch", multi_file_arguments())),
            FixtureResponse::sse(sse_text_turn("must not be consumed")),
        ]);
        let base_url = server.base_url();
        let req = request(&root, &base_url, true);
        let worktree = WorktreeConfig {
            location_root: &location,
            base_commit: "HEAD",
            shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
        };
        let ledger_before = ledger_count(&db_path);
        let outcome = run_next_task_with_worktree(
            &mut orch,
            &req,
            file_job(&root),
            clock.clone(),
            &redactor,
            None,
            Some(&worktree),
        )
        .expect("run task");
        let allocated = location.join(format!("{PROJECT}-{TASK}-a1"));
        assert_zero_effect_refusal(
            &outcome,
            &db_path,
            server.request_count(),
            &[
                (allocated.join("src/a.txt"), "old\n".to_string()),
                (allocated.join("src/remove.txt"), "gone\n".to_string()),
                (root.join("src/a.txt"), "MAIN_DIRTY\n".to_string()),
            ],
            ledger_before,
            "file_change_approval_required",
        );
    }

    // Steering invalidation of step 2 blocks with zero effects.
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("runner-steer.sqlite");
        let (root, location) = git_project(dir.path());
        let (_fixed, clock) = fixed_clock(1_000);
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
            .expect("task");
        let task = orch.database().get_task(PROJECT, TASK).expect("task");
        orch.steer(
            PROJECT,
            TASK,
            task.version,
            &SteerUpdate {
                from_step: 2,
                invalidated_steps: vec![2],
                invalidated_approvals: Vec::new(),
                note: None,
            },
            None,
            clock.as_ref(),
            &redactor,
        )
        .expect("steer");
        let server = FixtureServer::start(vec![
            FixtureResponse::sse(sse_patch_turn("call-patch", multi_file_arguments())),
            FixtureResponse::sse(sse_text_turn("must not be consumed")),
        ]);
        let base_url = server.base_url();
        let req = request(&root, &base_url, true);
        let worktree = WorktreeConfig {
            location_root: &location,
            base_commit: "HEAD",
            shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
        };
        let outcome = run_next_task_with_worktree(
            &mut orch,
            &req,
            file_job(&root),
            clock.clone(),
            &redactor,
            None,
            Some(&worktree),
        )
        .expect("run task");
        assert_eq!(outcome.outcome, "failed");
        assert_eq!(outcome.reason.as_deref(), Some("steering_invalidated"));
        assert!(!outcome.tool_dispatched);
        assert_eq!(server.request_count(), 0);
        assert_eq!(journal_count(&db_path), 0);
        assert_eq!(file_change_count(&db_path), 0);
        assert_eq!(
            fs::read_to_string(root.join("src/a.txt")).expect("main dirty"),
            "MAIN_DIRTY\n"
        );
    }

    // Invalid content (empty change list) and secret-like content (canary
    // redactor) refuse before the dispatch gate with zero effects.
    for (name, arguments, redactor_canary, expected_label) in [
        ("invalid", json!({"changes": []}), None, "patch_invalid"),
        (
            "secret",
            json!({"changes": [{
                "path": "src/a.txt",
                "operation": "replace",
                "content": "SECRET_CANARY_CONTENT\n"
            }]}),
            Some("SECRET_CANARY_CONTENT"),
            "redaction_failed",
        ),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join(format!("runner-{name}.sqlite"));
        let (root, location) = git_project(dir.path());
        let (_fixed, clock) = fixed_clock(1_000);
        let redactor = match redactor_canary {
            Some(canary) => Redactor::new([canary]).expect("canary redactor"),
            None => Redactor::empty(),
        };
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        let server = FixtureServer::start(vec![
            FixtureResponse::sse(sse_patch_turn("call-patch", arguments)),
            FixtureResponse::sse(sse_text_turn("must not be consumed")),
        ]);
        let base_url = server.base_url();
        let req = request(&root, &base_url, true);
        let worktree = WorktreeConfig {
            location_root: &location,
            base_commit: "HEAD",
            shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
        };
        let ledger_before = ledger_count(&db_path);
        let outcome = run_next_task_with_worktree(
            &mut orch,
            &req,
            file_job(&root),
            clock.clone(),
            &redactor,
            None,
            Some(&worktree),
        )
        .expect("run task");
        let allocated = location.join(format!("{PROJECT}-{TASK}-a1"));
        assert_zero_effect_refusal(
            &outcome,
            &db_path,
            server.request_count(),
            &[
                (allocated.join("src/a.txt"), "old\n".to_string()),
                (root.join("src/a.txt"), "MAIN_DIRTY\n".to_string()),
            ],
            ledger_before,
            expected_label,
        );
        let rendered = serde_json::to_string(&outcome).expect("outcome json");
        assert!(!rendered.contains("SECRET_CANARY_CONTENT"));
    }
}

#[test]
fn over_budget_patch_preview_refuses_without_writing_files_or_journal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-budget.sqlite");
    let (root, location) = git_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    set_impact_budget(
        &mut orch,
        ImpactBudget {
            max_changed_files: 0,
            ..ImpactBudget::default()
        },
    );
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_patch_turn("call-patch", multi_file_arguments())),
        FixtureResponse::sse(sse_text_turn("must not be consumed")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, &base_url, true);
    let worktree = WorktreeConfig {
        location_root: &location,
        base_commit: "HEAD",
        shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
    };
    let outcome = run_next_task_with_worktree(
        &mut orch,
        &req,
        file_job(&root),
        clock.clone(),
        &redactor,
        None,
        Some(&worktree),
    )
    .expect("run task");
    let allocated = location.join(format!("{PROJECT}-{TASK}-a1"));
    assert_eq!(outcome.outcome, "failed", "{outcome:?}");
    assert_eq!(outcome.reason.as_deref(), Some("file_change_impact_wait"));
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert_eq!(server.request_count(), 1);
    assert_eq!(journal_count(&db_path), 0);
    assert_eq!(file_change_count(&db_path), 0);
    assert_eq!(
        fs::read_to_string(allocated.join("src/a.txt")).expect("a"),
        "old\n"
    );
    assert!(!allocated.join("src/created.txt").exists());
    assert_eq!(
        fs::read_to_string(root.join("src/a.txt")).expect("main dirty"),
        "MAIN_DIRTY\n"
    );
}

#[test]
fn expired_lease_at_patch_dispatch_refuses_with_zero_effects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-lease.sqlite");
    let (root, location) = git_project(dir.path());
    let (fixed, clock) = fixed_clock(1_000);
    let server = GatedServer::start(vec![
        (sse_patch_turn("call-patch", multi_file_arguments()), true),
        (sse_text_turn("must not be consumed"), false),
    ]);
    let base_url = server.base_url();
    let root_thread = root.clone();
    let location_thread = location.clone();
    let clock_thread = clock.clone();
    let base_url_thread = base_url.clone();
    let handle = thread::spawn(move || {
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock_thread.as_ref());
        let req = request(&root_thread, &base_url_thread, true);
        let worktree = WorktreeConfig {
            location_root: &location_thread,
            base_commit: "HEAD",
            shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
        };
        run_next_task_with_worktree(
            &mut orch,
            &req,
            file_job(&root_thread),
            clock_thread.clone(),
            &redactor,
            None,
            Some(&worktree),
        )
        .expect("runner thread")
    });
    server.wait_request(1);
    fixed.advance(120);
    server.release(0);
    let outcome = handle.join().expect("join runner");
    assert_eq!(outcome.outcome, "failed", "{outcome:?}");
    assert_eq!(outcome.reason.as_deref(), Some("lease_expired"));
    assert!(!outcome.tool_dispatched);
    assert_eq!(outcome.journal_state, None);
    assert_eq!(server.request_count(), 1);
    let db_path_check = dir.path().join("runner-lease.sqlite");
    assert_eq!(journal_count(&db_path_check), 0);
    assert_eq!(file_change_count(&db_path_check), 0);
    let allocated = location.join(format!("{PROJECT}-{TASK}-a1"));
    assert_eq!(
        fs::read_to_string(allocated.join("src/a.txt")).expect("a"),
        "old\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("src/a.txt")).expect("main dirty"),
        "MAIN_DIRTY\n"
    );
}

#[test]
fn secret_preimage_patch_refuses_file_change_secret_with_zero_effects() {
    // The existing worktree file already contains the secret canary; the new
    // content is clean. The fail-closed intent check refuses the preimage with
    // `file_change_secret` before the dispatch gate and writes nothing.
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-preimage.sqlite");
    let (root, location) = git_project(dir.path());
    fs::write(root.join("src/secret.txt"), "PREIMAGE_SECRET_CANARY\n").expect("secret base");
    git(&root, &["add", "src/secret.txt"]);
    git(&root, &["commit", "-q", "-m", "secret base"]);
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::new(["PREIMAGE_SECRET_CANARY"]).expect("canary redactor");
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    register_project_level(&mut orch, &root, "developer");
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(sse_patch_turn(
            "call-patch",
            json!({"changes": [{
                "path": "src/secret.txt",
                "operation": "replace",
                "content": "clean content\n"
            }]}),
        )),
        FixtureResponse::sse(sse_text_turn("must not be consumed")),
    ]);
    let base_url = server.base_url();
    let req = request(&root, &base_url, true);
    let worktree = WorktreeConfig {
        location_root: &location,
        base_commit: "HEAD",
        shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
    };
    let ledger_before = ledger_count(&db_path);
    let outcome = run_next_task_with_worktree(
        &mut orch,
        &req,
        file_job(&root),
        clock.clone(),
        &redactor,
        None,
        Some(&worktree),
    )
    .expect("run task");
    let allocated = location.join(format!("{PROJECT}-{TASK}-a1"));
    assert_zero_effect_refusal(
        &outcome,
        &db_path,
        server.request_count(),
        &[
            (
                allocated.join("src/secret.txt"),
                "PREIMAGE_SECRET_CANARY\n".to_string(),
            ),
            (root.join("src/a.txt"), "MAIN_DIRTY\n".to_string()),
        ],
        ledger_before,
        "file_change_secret",
    );
    let rendered = serde_json::to_string(&outcome).expect("outcome json");
    assert!(!rendered.contains("PREIMAGE_SECRET_CANARY"));
}

#[test]
fn emergency_stop_at_patch_precheck_refuses_with_zero_effects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("runner-stop.sqlite");
    let (root, location) = git_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let server = GatedServer::start(vec![
        (sse_patch_turn("call-patch", multi_file_arguments()), true),
        (sse_text_turn("must not be consumed"), false),
    ]);
    let base_url = server.base_url();
    let root_thread = root.clone();
    let location_thread = location.clone();
    let clock_thread = clock.clone();
    let base_url_thread = base_url.clone();
    let db_thread = db_path.clone();
    let handle = thread::spawn(move || {
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_thread, clock_thread.as_ref());
        let req = request(&root_thread, &base_url_thread, true);
        let worktree = WorktreeConfig {
            location_root: &location_thread,
            base_commit: "HEAD",
            shell_worker: Path::new("/nonexistent/impkeeper-shell-worker"),
        };
        run_next_task_with_worktree(
            &mut orch,
            &req,
            file_job(&root_thread),
            clock_thread.clone(),
            &redactor,
            None,
            Some(&worktree),
        )
        .expect("runner thread")
    });
    server.wait_request(1);
    let ledger_before;
    {
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .activate_emergency_stop("owner", clock.as_ref())
            .expect("activate stop");
        ledger_before = ledger_count(&db_path);
    }
    server.release(0);
    let outcome = handle.join().expect("join runner");
    let allocated = location.join(format!("{PROJECT}-{TASK}-a1"));
    assert_zero_effect_refusal(
        &outcome,
        &db_path,
        server.request_count(),
        &[
            (allocated.join("src/a.txt"), "old\n".to_string()),
            (allocated.join("src/remove.txt"), "gone\n".to_string()),
            (root.join("src/a.txt"), "MAIN_DIRTY\n".to_string()),
        ],
        ledger_before,
        "emergency_stop_active",
    );
}

/// Loopback HTTP fixture that holds a scripted response until released and
/// counts every request, so a regression that dispatched the patch would make
/// an observable second provider request.
struct GatedServer {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
    received: Receiver<usize>,
    releases: Vec<SyncSender<()>>,
    requests: Arc<AtomicUsize>,
}

impl GatedServer {
    fn start(script: Vec<(Vec<u8>, bool)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind gate listener");
        let addr = listener.local_addr().expect("gate addr");
        let shutdown = Arc::new(AtomicBool::new(false));
        let flag = shutdown.clone();
        let (received_tx, received) = channel();
        let mut releases = Vec::new();
        let mut receivers = Vec::new();
        for (_body, _gate) in &script {
            let (tx, rx) = sync_channel::<()>(1);
            releases.push(tx);
            receivers.push(rx);
        }
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        let handle = thread::spawn(move || {
            for (index, incoming) in listener.incoming().enumerate() {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = incoming else {
                    continue;
                };
                let stream_for_read = stream.try_clone().expect("clone gate stream");
                let mut reader = BufReader::new(stream_for_read);
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let done = line == "\r\n" || line == "\n";
                    head.push_str(&line);
                    if done {
                        break;
                    }
                }
                let length = head
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut request_body = vec![0u8; length];
                let _ = reader.read_exact(&mut request_body);
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = received_tx.send(index + 1);
                let Some((response, gate)) = script.get(index) else {
                    break;
                };
                if *gate {
                    let _ = receivers[index].recv_timeout(Duration::from_secs(5));
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    response.len()
                );
                let mut stream = stream;
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(response);
                let _ = stream.flush();
                if script.len() == index + 1 {
                    break;
                }
            }
        });
        Self {
            addr,
            shutdown,
            handle: Some(handle),
            received,
            releases,
            requests,
        }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    fn wait_request(&self, count: usize) {
        loop {
            let seen = self
                .received
                .recv_timeout(Duration::from_secs(5))
                .expect("timed out waiting for request");
            if seen >= count {
                return;
            }
        }
    }

    fn release(&self, index: usize) {
        self.releases[index]
            .send(())
            .expect("release gate response");
    }

    fn request_count(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

impl Drop for GatedServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        for release in &self.releases {
            let _ = release.try_send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
