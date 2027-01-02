//! Fixture/loopback tests for FT-03 (runner contract 45): successive provider
//! limits after a confirmed edit, multiple handovers per task, a first-turn
//! limit, exact compatible route dispatch order (DeepSeek -> Mistral -> fixture
//! route), preserved handover context, real tool-loop budget gate, failure
//! classification, zero denied paid calls and the durable all-exhausted wait.
//! Every assertion uses scripted loopback `FixtureServer` turns and temporary
//! databases/git checkouts; no live provider, credential, network or paid call.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::{TelemetryLabel, TelemetryTokens};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::TaskStatus;
use impkeeper_orchestrator::runner::{
    PATCH_CALL_ID, RUNNER_CONTRACT_VERSION, RunnerFailover, RunnerFailoverRoute,
    RunnerProviderAuth, RunnerRequest, RunnerRoute, WorktreeConfig, run_next_task,
    run_next_task_with_worktree,
};
use impkeeper_orchestrator::{
    CheckpointDraft, ContextEntryDraft, ContextHandoverDraft, FailoverHandoverBuildFields,
    FailoverHandoverFields, FailoverResolution, FinishRequest, Orchestrator, ProviderFailureDraft,
    ProviderFailureInput, RotationReason, RotationResource, TaskAuthorityRefs, route_breaker_key,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::contract::{ErrorKind, ProviderKind, RouteClass};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_runtime::{READ_REPOSITORY_FILE_TOOL, ToolContext, ToolJob};
use impkeeper_storage::{
    CostEvidenceDraft, FinishOutcome, JournalState, LeaseProof, NewEffect, StorageError,
};
use serde_json::{Value, json};

const PROJECT: &str = "project-a";
const TASK: &str = "task-1";
const REPORT_NAME: &str = "report.json";
const GOAL: &str = "Apply one confirmed edit and finish the task across provider limits.";
const ANSWER: &str = "The edit is confirmed and the task is finished.";
const REPORT: &[u8] = include_bytes!("../../../fixtures/wp04/test-report.json");
const MODEL_A: &str = "deepseek-chat";
const MODEL_B: &str = "mistral-small";
const MODEL_C: &str = "fixture-route-c";
const MODEL_VERSION: &str = "1";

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

fn git_project(dir: &Path) -> (PathBuf, PathBuf) {
    let root = dir.join(PROJECT);
    fs::create_dir_all(root.join("src")).expect("repo dirs");
    fs::write(root.join(REPORT_NAME), REPORT).expect("report");
    fs::write(root.join("src/a.txt"), "old\n").expect("a");
    git(&root, &["init", "-q"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    fs::write(root.join("src/a.txt"), "MAIN_DIRTY\n").expect("main dirty");
    let location = dir.join("worktrees");
    fs::create_dir_all(&location).expect("worktree location");
    (root, location)
}

fn plain_project(dir: &Path) -> PathBuf {
    let root = dir.join(PROJECT);
    fs::create_dir_all(&root).expect("project root");
    fs::write(root.join(REPORT_NAME), REPORT).expect("report");
    fs::write(root.join("src.txt"), "fixture source\n").expect("source");
    root
}

fn file_job(root: &Path) -> ToolJob {
    let path = root.join(REPORT_NAME);
    ToolJob::InProcess(Box::new(move |ctx: ToolContext| -> Option<Vec<u8>> {
        ctx.started();
        fs::read(&path).ok()
    }))
}

fn empty_job() -> ToolJob {
    ToolJob::InProcess(Box::new(|ctx: ToolContext| -> Option<Vec<u8>> {
        ctx.started();
        None
    }))
}

fn sse_tool_turn(id: &str, name: &str, arguments: Value) -> Vec<u8> {
    let text = json!({
        "id": "ft03-tool-turn",
        "choices": [{"delta": {"content": "I will use the tool."}}]
    });
    let call = json!({
        "id": "ft03-tool-turn",
        "choices": [{"delta": {"tool_calls": [{
            "index": 0,
            "id": id,
            "function": {"name": name, "arguments": arguments.to_string()}
        }]}}]
    });
    let finish = json!({"choices": [{"finish_reason": "tool_calls"}]});
    format!("data: {text}\n\ndata: {call}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn sse_text_turn(text: &str) -> Vec<u8> {
    let delta = json!({
        "id": "ft03-answer-turn",
        "choices": [{"delta": {"content": text}}]
    });
    let finish = json!({"choices": [{"finish_reason": "stop"}]});
    format!("data: {delta}\n\ndata: {finish}\n\ndata: [DONE]\n\n").into_bytes()
}

fn with_usage(turn: Vec<u8>) -> FixtureResponse {
    let chunk = json!({"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 50}});
    let body = String::from_utf8_lossy(&turn)
        .replace("data: [DONE]", &format!("data: {chunk}\n\ndata: [DONE]"));
    FixtureResponse::sse(body.into_bytes())
}

fn quota_error_response(reset_at: Option<i64>) -> FixtureResponse {
    let response = FixtureResponse::json(
        429,
        &json!({"error": {"code": "insufficient_quota", "message": "quota exhausted"}}),
    );
    match reset_at {
        Some(reset) => response.with_header("x-ratelimit-reset-at", reset.to_string()),
        None => response,
    }
}

fn candidate(account: &str, model: &str, fallback_billed: bool) -> RouteCandidate {
    RouteCandidate {
        provider: ProviderKind::OpenAiCompatible,
        account_id: account.to_string(),
        model: model.to_string(),
        model_version: MODEL_VERSION.into(),
        effort: None,
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: true,
        consented: true,
        manual_selected: false,
        supports_tools: true,
        supports_structured: false,
        context_tokens: 200_000,
        quality_tier: 3,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::unknown(),
        cost_micros: 0,
        fallback_billed,
        disclosure_refused: false,
    }
}

fn route_entry<'a>(base_url: &'a str, account: &'a str, model: &'a str) -> RunnerFailoverRoute<'a> {
    RunnerFailoverRoute {
        provider: ProviderKind::OpenAiCompatible,
        account_id: account,
        model,
        model_version: MODEL_VERSION,
        base_url,
        credential_ref: "loopback-fixture-key",
    }
}

fn make_failover<'a>(
    candidates: &'a [RouteCandidate],
    requirements: &'a RouteRequirements,
    routes: &'a [RunnerFailoverRoute<'a>],
    policy: &'a BackoffPolicy,
) -> RunnerFailover<'a> {
    RunnerFailover {
        source_provider: ProviderKind::OpenAiCompatible,
        source_session: "session-a",
        target_session: "session-b",
        actor: "owner",
        decision_note: "operator route file quota failover",
        candidates,
        requirements,
        require_paid_fallback_opt_in: false,
        routes,
        breaker_failure_threshold: 3,
        breaker_open_duration_s: 600,
        wait_policy: policy,
        wait_attempt: 0,
        wait_limit_seconds: 3_600,
        wait_resume_policy: impkeeper_core::task::ResumePolicy::Auto,
        rotation_tokens_before: 400,
        rotation_tokens_after: 200,
        target_context_tokens: 100_000,
    }
}

fn request<'a>(
    root: &'a Path,
    base_url: &'a str,
    failover: Option<RunnerFailover<'a>>,
) -> RunnerRequest<'a> {
    RunnerRequest {
        project_id: PROJECT,
        task_id: TASK,
        goal: GOAL,
        project_root: root,
        report: REPORT_NAME,
        owner: "runner-test",
        lease_seconds: 60,
        tool_deadline_seconds: None,
        approve_read: true,
        route: RunnerRoute {
            base_url,
            model_id: MODEL_A,
            model_version: MODEL_VERSION,
            max_output_tokens: Some(256),
        },
        provider_auth: RunnerProviderAuth::LoopbackFixture,
        failover,
    }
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

fn request_body_model(server: &FixtureServer, index: usize) -> String {
    server.requests()[index].body_json().expect("body json")["model"]
        .as_str()
        .expect("model")
        .to_string()
}

fn user_content(server: &FixtureServer, index: usize) -> String {
    let body = server.requests()[index].body_json().expect("body json");
    body["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["role"] == "user")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn successive_quota_limits_after_confirmed_edit_hand_over_twice_in_order_with_one_edit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-successive.sqlite");
    let (root, location) = git_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![
        with_usage(sse_tool_turn(
            "call-patch",
            impkeeper_runtime::APPLY_REPOSITORY_PATCH_TOOL,
            json!({"changes": [{"path": "src/a.txt", "operation": "replace", "content": "edited\n"}]}),
        )),
        quota_error_response(None),
    ]);
    let server_b = FixtureServer::start(vec![quota_error_response(None)]);
    let server_c = FixtureServer::start(vec![
        with_usage(sse_tool_turn(
            "call-read",
            READ_REPOSITORY_FILE_TOOL,
            json!({"path": "src/a.txt"}),
        )),
        FixtureResponse::sse(sse_text_turn(ANSWER)),
    ]);
    let base_a = server_a.base_url();
    let base_b = server_b.base_url();
    let base_c = server_c.base_url();
    let candidates = [
        candidate("mistral-api", MODEL_B, false),
        candidate("fixture-route", MODEL_C, false),
    ];
    let requirements = RouteRequirements {
        requires_tools: true,
        ..RouteRequirements::default()
    };
    let routes = [
        route_entry(&base_b, "mistral-api", MODEL_B),
        route_entry(&base_c, "fixture-route", MODEL_C),
    ];
    let policy = BackoffPolicy::default();
    let failover = make_failover(&candidates, &requirements, &routes, &policy);
    let req = request(&root, &base_a, Some(failover));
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
    // Exact dispatch order DeepSeek (A) -> Mistral (B) -> fixture route (C).
    assert_eq!(server_a.request_count(), 2);
    assert_eq!(server_b.request_count(), 1);
    assert_eq!(server_c.request_count(), 2);
    assert_eq!(request_body_model(&server_a, 0), MODEL_A);
    assert_eq!(request_body_model(&server_b, 0), MODEL_B);
    assert_eq!(request_body_model(&server_c, 0), MODEL_C);
    let handovers = orch.list_handovers(PROJECT, TASK).expect("handovers");
    assert_eq!(handovers.len(), 2);
    assert_eq!(handovers[0].target_model, MODEL_B);
    assert_eq!(handovers[1].target_model, MODEL_C);
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 2);
    assert!(
        decisions
            .iter()
            .all(|decision| !decision.paid_fallback_billed)
    );

    // Exactly one confirmed edit effect in the isolated worktree; the main
    // checkout stays untouched (a replay would be observable and is absent).
    assert_eq!(journal_count(&db_path), 2);
    assert_eq!(file_change_count(&db_path), 1);
    let worktree_root = location.join(format!("{PROJECT}-{TASK}-a1"));
    assert_eq!(
        fs::read_to_string(worktree_root.join("src/a.txt")).expect("worktree a"),
        "edited\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("src/a.txt")).expect("main a"),
        "MAIN_DIRTY\n"
    );
    let patch_key = format!(
        "{PROJECT}:{TASK}:attempt1:{}",
        impkeeper_runtime::APPLY_REPOSITORY_PATCH_TOOL
    );
    let patch = orch.database().get_journal(&patch_key).expect("patch row");
    assert_eq!(patch.state, JournalState::Confirmed);

    // Every handover target received the retained snapshot with plan, tool
    // receipt, diff reference and remaining budget delivered first.
    for server in [&server_b, &server_c] {
        let message = user_content(server, 0);
        assert!(message.starts_with("Retained context from the handover snapshot:\n"));
        assert!(message.contains(&format!("objective: {GOAL}")));
        assert!(message.contains("plan: checkpoint="), "{message}");
        assert!(message.contains("tool_receipt: idem="), "{message}");
        assert!(message.contains("tool=apply_repository_patch"), "{message}");
        assert!(message.contains("diff_reference: idem="), "{message}");
        assert!(message.contains("paths=src/a.txt:replace:"), "{message}");
        assert!(
            message.contains("remaining_budget: tokens_used=150;"),
            "{message}"
        );
        assert!(message.contains("tokens_remaining=16234;"), "{message}");
    }
    let retained = orch
        .context_continuation(PROJECT, TASK, "openai_compatible", MODEL_C, Some(100_000))
        .expect("continuation");
    let kinds: Vec<&str> = continuation_kinds(&retained.entries);
    assert!(kinds.contains(&"diff_reference"));
    assert!(kinds.contains(&"tool_receipt"));
    assert!(kinds.contains(&"remaining_budget"));
    assert!(kinds.contains(&"plan"));
}

fn continuation_kinds(entries: &[impkeeper_storage::ContextEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.kind.as_str()).collect()
}

#[test]
fn first_turn_quota_limit_hands_over_and_delivers_handover_context() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-first-turn.sqlite");
    let root = plain_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![quota_error_response(None)]);
    let server_b = FixtureServer::start(vec![
        with_usage(sse_tool_turn(
            "call-read",
            READ_REPOSITORY_FILE_TOOL,
            json!({"path": "src.txt"}),
        )),
        FixtureResponse::sse(sse_text_turn(ANSWER)),
    ]);
    let base_a = server_a.base_url();
    let base_b = server_b.base_url();
    let candidates = [candidate("mistral-api", MODEL_B, false)];
    let requirements = RouteRequirements {
        requires_tools: true,
        ..RouteRequirements::default()
    };
    let routes = [route_entry(&base_b, "mistral-api", MODEL_B)];
    let policy = BackoffPolicy::default();
    let failover = make_failover(&candidates, &requirements, &routes, &policy);
    let req = request(&root, &base_a, Some(failover));

    let outcome =
        run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor).expect("run task");

    assert_eq!(outcome.outcome, "completed", "{outcome:?}");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
    assert_eq!(server_a.request_count(), 1);
    assert_eq!(server_b.request_count(), 2);
    assert_eq!(request_body_model(&server_b, 0), MODEL_B);
    let handovers = orch.list_handovers(PROJECT, TASK).expect("handovers");
    assert_eq!(handovers.len(), 1);
    assert_eq!(handovers[0].target_model, MODEL_B);
    let message = user_content(&server_b, 0);
    assert!(message.starts_with("Retained context from the handover snapshot:\n"));
    assert!(message.contains(&format!("objective: {GOAL}")));
    assert!(message.contains("status="), "{message}");
    assert_eq!(journal_count(&db_path), 1);
}

#[test]
fn quota_rate_auth_context_and_policy_outcomes_are_classified_with_no_failover() {
    let cases: [(&str, FixtureResponse, &str, Option<&str>); 4] = [
        (
            "context_overflow",
            FixtureResponse::json(
                400,
                &json!({"error": {"code": "context_length_exceeded", "message": "too long"}}),
            ),
            "context_overflow",
            None,
        ),
        (
            "auth",
            FixtureResponse::json(401, &json!({"error": {"code": "invalid_api_key"}})),
            "auth_expired",
            None,
        ),
        (
            "policy",
            FixtureResponse::json(
                400,
                &json!({"error": {"code": "invalid_request_error", "message": "denied"}}),
            ),
            "invalid_request",
            None,
        ),
        (
            "rate_limit",
            FixtureResponse::json(
                429,
                &json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
            ),
            "rate_limited",
            Some("quota"),
        ),
    ];
    for (label, response, expected_reason, expected_wait) in cases {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join(format!("ft03-class-{label}.sqlite"));
        let root = plain_project(dir.path());
        let (_fixed, clock) = fixed_clock(1_000);
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        let server_a = FixtureServer::start(vec![response]);
        let server_b =
            FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
        let base_a = server_a.base_url();
        let base_b = server_b.base_url();
        let candidates = [candidate("mistral-api", MODEL_B, false)];
        let requirements = RouteRequirements::default();
        let routes = [route_entry(&base_b, "mistral-api", MODEL_B)];
        let policy = BackoffPolicy::default();
        let failover = make_failover(&candidates, &requirements, &routes, &policy);
        let req = request(&root, &base_a, Some(failover));

        let outcome = run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor)
            .expect("run task");

        assert_eq!(server_b.request_count(), 0, "{label}");
        assert_eq!(
            orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
            0,
            "{label}"
        );
        assert_eq!(request_body_model(&server_a, 0), MODEL_A, "{label}");
        match expected_wait {
            Some(wait_reason) => {
                assert_eq!(outcome.outcome, "waiting", "{label}: {outcome:?}");
                assert_eq!(outcome.status.as_deref(), Some("waiting"), "{label}");
                assert_eq!(outcome.wait_reason.as_deref(), Some(wait_reason), "{label}");
                assert_eq!(outcome.reason.as_deref(), Some(expected_reason), "{label}");
                // A first-turn rate-limit wait happens before any dispatch, so
                // it leaves no journal row and no handover.
                assert_eq!(outcome.journal_state, None, "{label}");
            }
            None => {
                assert_eq!(outcome.outcome, "failed", "{label}: {outcome:?}");
                assert_eq!(outcome.reason.as_deref(), Some(expected_reason), "{label}");
                assert_eq!(outcome.wait_reason, None, "{label}");
                assert_eq!(
                    orch.list_failover_decisions(PROJECT, TASK)
                        .expect("decisions")
                        .len(),
                    0,
                    "{label}"
                );
            }
        }
    }
}

#[test]
fn denied_paid_fallback_receives_zero_requests_and_is_not_a_quota_timer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-paid-denied.sqlite");
    let root = plain_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![quota_error_response(None)]);
    let server_paid =
        FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let base_a = server_a.base_url();
    let base_paid = server_paid.base_url();
    let candidates = [candidate("paid-api", MODEL_B, true)];
    let requirements = RouteRequirements {
        paid_fallback_authorized: false,
        ..RouteRequirements::default()
    };
    let routes = [route_entry(&base_paid, "paid-api", MODEL_B)];
    let policy = BackoffPolicy::default();
    let failover = make_failover(&candidates, &requirements, &routes, &policy);
    let req = request(&root, &base_a, Some(failover));

    let outcome =
        run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor).expect("run task");

    assert_eq!(outcome.outcome, "waiting", "{outcome:?}");
    assert_eq!(outcome.status.as_deref(), Some("waiting_for_quota"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(server_a.request_count(), 1);
    assert_eq!(server_paid.request_count(), 0);
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        0
    );
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].selected_provider.is_none());
    assert!(
        decisions[0]
            .exclusions
            .iter()
            .any(|exclusion| exclusion.reason == "paid_fallback_not_authorized")
    );
}

#[test]
fn unconfirmed_effect_blocks_failover_with_zero_provider_requests() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-unconfirmed.sqlite");
    let root = plain_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
        .expect("create task");
    let idem = format!("{PROJECT}:{TASK}:attempt1:read_test_report");
    let payload = json!({"project": PROJECT, "report": REPORT_NAME});
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: &idem,
                effect_id: &idem,
                payload: &payload,
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("prepare effect");
    assert!(
        orch.database_mut()
            .try_mark_dispatched(&idem, clock.as_ref(), &redactor)
            .expect("dispatch")
            .is_some()
    );
    let server_a = FixtureServer::start(vec![quota_error_response(None)]);
    let server_b = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let base_a = server_a.base_url();
    let base_b = server_b.base_url();
    let candidates = [candidate("mistral-api", MODEL_B, false)];
    let requirements = RouteRequirements::default();
    let routes = [route_entry(&base_b, "mistral-api", MODEL_B)];
    let policy = BackoffPolicy::default();
    let failover = make_failover(&candidates, &requirements, &routes, &policy);
    let req = request(&root, &base_a, Some(failover));

    let outcome =
        run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor).expect("run task");

    assert_eq!(outcome.outcome, "failed", "{outcome:?}");
    assert_eq!(outcome.reason.as_deref(), Some("reconciliation_required"));
    assert_eq!(outcome.status.as_deref(), Some("reconciling"));
    assert_eq!(outcome.journal_state, Some("uncertain"));
    assert_eq!(server_a.request_count(), 0);
    assert_eq!(server_b.request_count(), 0);
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        0
    );
}

#[test]
fn budget_gate_refuses_before_dispatch_with_zero_journal_and_positive_control() {
    for (label, tokens, expect_completed) in [("over", 16_384u64, false), ("within", 100, true)] {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join(format!("ft03-budget-{label}.sqlite"));
        let root = plain_project(dir.path());
        let (_fixed, clock) = fixed_clock(1_000);
        let redactor = Redactor::empty();
        let mut orch = open_orchestrator(&db_path, clock.as_ref());
        orch.database_mut()
            .create_task(PROJECT, TASK, clock.as_ref(), &redactor)
            .expect("create task");
        orch.record_cost_evidence(
            CostEvidenceDraft {
                project_id: PROJECT,
                task_id: TASK,
                token_label: TelemetryLabel::ProviderReported,
                tokens: TelemetryTokens {
                    input_tokens: Some(tokens),
                    output_tokens: None,
                    reasoning_tokens: None,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    uncached_tokens: None,
                },
                cost_label: TelemetryLabel::Unknown,
                cost_micros: None,
                pricing: None,
                note: None,
            },
            clock.as_ref(),
            &redactor,
        )
        .expect("record cost evidence");
        let server = FixtureServer::start(vec![
            with_usage(sse_tool_turn(
                "call-read",
                READ_REPOSITORY_FILE_TOOL,
                json!({"path": "src.txt"}),
            )),
            FixtureResponse::sse(sse_text_turn(ANSWER)),
        ]);
        let base = server.base_url();
        let req = request(&root, &base, None);
        let outcome = run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor)
            .expect("run task");
        if expect_completed {
            assert_eq!(outcome.outcome, "completed", "{label}: {outcome:?}");
            assert_eq!(outcome.answer.as_deref(), Some(ANSWER));
            assert_eq!(journal_count(&db_path), 1, "{label}");
            assert_eq!(server.request_count(), 2, "{label}");
        } else {
            assert_eq!(outcome.outcome, "failed", "{label}: {outcome:?}");
            assert_eq!(outcome.reason.as_deref(), Some("budget_exhausted"));
            assert_eq!(journal_count(&db_path), 0, "{label}");
            assert_eq!(server.request_count(), 1, "{label}");
        }
    }
}

#[test]
fn exhausted_chain_parks_durable_manual_wait_and_known_reset_waits_auto() {
    // Unknown reset: all three routes return quota exhaustion and the chain
    // parks in a durable manual quota wait with no due time and no lease.
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-exhausted-unknown.sqlite");
    let root = plain_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![quota_error_response(None)]);
    let server_b = FixtureServer::start(vec![quota_error_response(None)]);
    let server_c = FixtureServer::start(vec![quota_error_response(None)]);
    let base_a = server_a.base_url();
    let base_b = server_b.base_url();
    let base_c = server_c.base_url();
    let candidates = [
        candidate("mistral-api", MODEL_B, false),
        candidate("fixture-route", MODEL_C, false),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_entry(&base_b, "mistral-api", MODEL_B),
        route_entry(&base_c, "fixture-route", MODEL_C),
    ];
    let policy = BackoffPolicy::default();
    let failover = make_failover(&candidates, &requirements, &routes, &policy);
    let req = request(&root, &base_a, Some(failover));

    let outcome =
        run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor).expect("run task");

    assert_eq!(outcome.outcome, "waiting", "{outcome:?}");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    assert_eq!(outcome.reason.as_deref(), Some("quota_wait_exhausted"));
    assert_eq!(server_a.request_count(), 1);
    assert_eq!(server_b.request_count(), 1);
    assert_eq!(server_c.request_count(), 1);
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        2
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(
        task.resume_policy,
        impkeeper_core::task::ResumePolicy::Manual
    );
    assert_eq!(task.next_eligible_at, None);
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    // Reopen: the durable wait is stable and no further request is made.
    drop(orch);
    let mut reopened = open_orchestrator(&db_path, clock.as_ref());
    let task = reopened.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(
        task.resume_policy,
        impkeeper_core::task::ResumePolicy::Manual
    );
    assert_eq!(task.next_eligible_at, None);
    let req = request(&root, &base_a, None);
    let refused = run_next_task(&mut reopened, &req, empty_job(), clock.clone(), &redactor);
    assert!(refused.is_err());
    assert_eq!(server_a.request_count(), 1);
    assert_eq!(server_b.request_count(), 1);
    assert_eq!(server_c.request_count(), 1);
    // Explicit resume is the only way out.
    let resumed = reopened
        .resume(PROJECT, TASK, task.version, clock.as_ref(), &redactor)
        .expect("explicit resume");
    assert_eq!(resumed.status, TaskStatus::Queued);

    // Known reset: the third route reports an authoritative reset time, so
    // the all-exhausted wait stays automatic at that known reset.
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-exhausted-known.sqlite");
    let root = plain_project(dir.path());
    let (_fixed_known, clock) = fixed_clock(1_700_000_000);
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    let server_a = FixtureServer::start(vec![quota_error_response(None)]);
    let server_b = FixtureServer::start(vec![quota_error_response(None)]);
    let server_c = FixtureServer::start(vec![quota_error_response(Some(1_700_000_500))]);
    let base_a = server_a.base_url();
    let base_b = server_b.base_url();
    let base_c = server_c.base_url();
    let candidates = [
        candidate("mistral-api", MODEL_B, false),
        candidate("fixture-route", MODEL_C, false),
    ];
    let requirements = RouteRequirements::default();
    let routes = [
        route_entry(&base_b, "mistral-api", MODEL_B),
        route_entry(&base_c, "fixture-route", MODEL_C),
    ];
    let policy = BackoffPolicy::default();
    let failover = make_failover(&candidates, &requirements, &routes, &policy);
    let req = request(&root, &base_a, Some(failover));
    let outcome =
        run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor).expect("run task");
    assert_eq!(outcome.outcome, "waiting", "{outcome:?}");
    assert_eq!(outcome.status.as_deref(), Some("waiting"));
    assert_eq!(outcome.wait_reason.as_deref(), Some("quota"));
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Waiting);
    assert_eq!(task.wait_reason.as_deref(), Some("quota"));
    assert_eq!(task.resume_policy, impkeeper_core::task::ResumePolicy::Auto);
    assert_eq!(task.next_eligible_at, Some(1_700_000_500));
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
    assert_eq!(server_a.request_count(), 1);
    assert_eq!(server_b.request_count(), 1);
    assert_eq!(server_c.request_count(), 1);
}

#[test]
fn handover_snapshot_carries_plan_pending_tool_diff_test_and_budget_entries() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-snapshot.sqlite");
    let (fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, fixed.as_ref(), &redactor)
        .expect("create task");
    let mut checkpoint = CheckpointDraft::minimal(1, GOAL, "continue on target");
    checkpoint.progress = vec!["repository_patch".into(), "patch_applied".into()];
    checkpoint.remaining_work = vec!["rerun tests".into()];
    let version = orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("task")
        .version;
    orch.pause(
        PROJECT,
        TASK,
        version,
        &checkpoint,
        fixed.as_ref(),
        &redactor,
    )
    .expect("pause");
    let checkpoint = orch
        .database()
        .latest_checkpoint_version(PROJECT, TASK)
        .expect("checkpoint")
        .expect("latest checkpoint");
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    for (key, receipt) in [
        (
            "row-patch",
            json!({"repository_patch": {"changes": [{"path": "src/a.txt", "kind": "replace", "change_id": "chg-1"}], "diff": "diff --git\n+edited\n", "truncated": false}}),
        ),
        (
            "row-cargo",
            json!({"cargo_command": {"command": "test", "status": "passed", "compiled": true, "passed": true, "exit_code": 0, "diagnostics": "ok", "diagnostics_bytes": 2, "diagnostics_truncated": false}}),
        ),
    ] {
        let payload = json!({"project": PROJECT, "report": REPORT_NAME});
        orch.database_mut()
            .prepare_effect(
                &NewEffect {
                    project_id: PROJECT,
                    task_id: TASK,
                    idem_key: key,
                    effect_id: key,
                    payload: &payload,
                },
                fixed.as_ref(),
                &redactor,
            )
            .expect("prepare");
        assert!(
            orch.database_mut()
                .try_mark_dispatched(key, fixed.as_ref(), &redactor)
                .expect("dispatch")
                .is_some()
        );
        orch.database_mut()
            .confirm_effect(key, &receipt, fixed.as_ref(), &redactor)
            .expect("confirm");
    }
    orch.record_cost_evidence(
        CostEvidenceDraft {
            project_id: PROJECT,
            task_id: TASK,
            token_label: TelemetryLabel::ProviderReported,
            tokens: TelemetryTokens {
                input_tokens: Some(200),
                output_tokens: Some(100),
                reasoning_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                uncached_tokens: None,
            },
            cost_label: TelemetryLabel::Unknown,
            cost_micros: None,
            pricing: None,
            note: None,
        },
        fixed.as_ref(),
        &redactor,
    )
    .expect("usage");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: GOAL,
    }];
    let semantic_entries: [ContextEntryDraft<'static>; 0] = [];
    let outcome = orch
        .context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: after.version,
                kind: "provider_change",
                source_provider: "openai_compatible",
                source_model: MODEL_A,
                target_provider: "openai_compatible",
                target_model: MODEL_B,
                source_session: "session-a",
                target_session: "session-b",
                checkpoint_version: checkpoint.version,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: "ft03 snapshot",
                rotation_reason: RotationReason::ProviderChange,
                resource: RotationResource {
                    tokens_before: 400,
                    tokens_after: 200,
                },
                authority_entries: &authority_entries,
                semantic_entries: &semantic_entries,
                loss_notes: &[],
            },
            fixed.as_ref(),
            &redactor,
        )
        .expect("handover snapshot");
    let entries = &outcome.snapshot.entries;
    let kinds = continuation_kinds(entries);
    for kind in [
        "plan",
        "pending_work",
        "tool_receipt",
        "diff_reference",
        "test_result",
        "remaining_budget",
    ] {
        assert!(kinds.contains(&kind), "missing {kind}: {kinds:?}");
    }
    let content = |kind: &str| -> String {
        entries
            .iter()
            .filter(|entry| entry.kind == kind)
            .map(|entry| entry.content.clone())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(content("plan").contains("progress=repository_patch,patch_applied"));
    assert!(content("pending_work").contains("remaining_work=rerun tests"));
    assert!(content("tool_receipt").contains("tool=apply_repository_patch"));
    assert!(content("tool_receipt").contains("tool=run_cargo_command"));
    assert!(content("diff_reference").contains("paths=src/a.txt:replace:chg-1"));
    assert!(content("test_result").contains("command=test;status=passed;exit_code=0"));
    assert!(content("remaining_budget").contains("tokens_used=300;tokens_remaining=16084"));
    assert!(entries.len() <= 16);
}

fn seed_first_turn_handover(
    orch: &mut Orchestrator,
    clock: &dyn Clock,
    redactor: &Redactor,
    account: &str,
    model: &str,
    paid: bool,
) {
    orch.database_mut()
        .create_task(PROJECT, TASK, clock, redactor)
        .expect("create task");
    let claim = orch
        .claim_next(PROJECT, "seeder", 60, clock, redactor)
        .expect("claim")
        .expect("claimed");
    assert_eq!(claim.attempt.attempt_number, 1);
    let step1 = CheckpointDraft::minimal(
        1,
        GOAL,
        "read the bound test report and verify the citation",
    );
    let checkpoint = orch
        .checkpoint(PROJECT, TASK, &step1, clock, redactor)
        .expect("step 1 checkpoint");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.finish(
        &FinishRequest {
            project_id: PROJECT,
            task_id: TASK,
            expected_version: task.version,
            proof: LeaseProof {
                owner: "seeder",
                lease_epoch: claim.lease.lease_epoch,
            },
            outcome: FinishOutcome::Failed {
                reason: "quota_exhausted",
            },
        },
        clock,
        redactor,
    )
    .expect("finish failed");
    let failed = orch
        .database()
        .get_task(PROJECT, TASK)
        .expect("failed task");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: GOAL,
    }];
    let semantic_entries: [ContextEntryDraft<'_>; 0] = [];
    let loss_notes: [&str; 0] = [];
    let build = FailoverHandoverBuildFields {
        rotation_reason: RotationReason::ProviderChange,
        resource: RotationResource {
            tokens_before: 400,
            tokens_after: 200,
        },
        authority_entries: &authority_entries,
        semantic_entries: &semantic_entries,
        loss_notes: &loss_notes,
    };
    let handover_fields = FailoverHandoverFields {
        source_provider: "openai_compatible",
        source_model: MODEL_A,
        source_session: "session-a",
        target_session: "session-b",
        checkpoint_version: checkpoint.version,
        context_version: 0,
        target_context_tokens: Some(100_000),
        actor: "owner",
        note: "quota failover",
        build: Some(build),
    };
    let breaker_key = route_breaker_key(ProviderKind::OpenAiCompatible, "seeder", MODEL_A);
    let candidates = [candidate(account, model, paid)];
    let requirements = RouteRequirements {
        requires_tools: true,
        paid_fallback_authorized: paid,
        ..RouteRequirements::default()
    };
    let policy = BackoffPolicy::default();
    let refs = TaskAuthorityRefs::default();
    let mut random = DeterministicRandom::new(1);
    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: failed.version,
                failure: ProviderFailureInput::Normalized(ErrorKind::QuotaExhausted),
                breaker_key: &breaker_key,
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &policy,
                wait_limit_seconds: 3_600,
                wait_resume_policy: impkeeper_core::task::ResumePolicy::Auto,
                candidates: &candidates,
                requirements: &requirements,
                handover: Some(&handover_fields),
                decision_note: "quota failover",
                authority: None,
                authority_refs: &refs,
            },
            clock,
            &mut random,
            redactor,
        )
        .expect("failover handover");
    let FailoverResolution::Handover { outcome, .. } = resolution else {
        panic!("expected handover resolution");
    };
    assert_eq!(outcome.task.status, TaskStatus::Queued);
    assert_eq!(outcome.task.attempt, 2);
}

#[allow(clippy::too_many_arguments)]
fn confirm_attempt2_effect(
    orch: &mut Orchestrator,
    clock: &dyn Clock,
    redactor: &Redactor,
    key: &str,
    payload: &Value,
    receipt: &Value,
    progress: Vec<String>,
    verification: Vec<String>,
    external_effects: Vec<String>,
) {
    orch.database_mut()
        .prepare_effect(
            &NewEffect {
                project_id: PROJECT,
                task_id: TASK,
                idem_key: key,
                effect_id: key,
                payload,
            },
            clock,
            redactor,
        )
        .expect("prepare");
    assert!(
        orch.database_mut()
            .try_mark_dispatched(key, clock, redactor)
            .expect("dispatch")
            .is_some()
    );
    let mut draft = CheckpointDraft::minimal(2, GOAL, "answer from the retained effect");
    draft.progress = progress;
    draft.verification = verification;
    draft.external_effects = external_effects;
    orch.checkpoint(PROJECT, TASK, &draft, clock, redactor)
        .expect("step 2 checkpoint");
    orch.database_mut()
        .confirm_effect(key, receipt, clock, redactor)
        .expect("confirm");
}

#[allow(clippy::too_many_arguments)]
fn restart_fresh_handover_case(
    label: &str,
    key: &str,
    payload: &Value,
    receipt: &Value,
    progress: Vec<String>,
    verification: Vec<String>,
    external_effects: Vec<String>,
    expected_marker: &str,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join(format!("ft03-restart-{label}.sqlite"));
    let root = plain_project(dir.path());
    let (fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_first_turn_handover(
        &mut orch,
        clock.as_ref(),
        &redactor,
        "mistral-api",
        MODEL_B,
        false,
    );
    let claim = orch
        .claim_next(PROJECT, "seeder2", 60, clock.as_ref(), &redactor)
        .expect("claim")
        .expect("claim handover attempt");
    assert_eq!(claim.attempt.attempt_number, 2);
    confirm_attempt2_effect(
        &mut orch,
        clock.as_ref(),
        &redactor,
        key,
        payload,
        receipt,
        progress,
        verification,
        external_effects,
    );
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Running);
    // The worker died after the confirmed effect and before finishing; the
    // next invocation reclaims the expired lease.
    fixed.advance(120);
    let server_a = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let server_b = FixtureServer::start(vec![FixtureResponse::sse(sse_text_turn(ANSWER))]);
    let base_a = server_a.base_url();
    let base_b = server_b.base_url();
    let candidates = [candidate("mistral-api", MODEL_B, false)];
    let requirements = RouteRequirements {
        requires_tools: true,
        ..RouteRequirements::default()
    };
    let routes = [route_entry(&base_b, "mistral-api", MODEL_B)];
    let policy = BackoffPolicy::default();
    let failover = make_failover(&candidates, &requirements, &routes, &policy);
    let req = request(&root, &base_a, Some(failover));

    let outcome = run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor)
        .expect("resume fresh handover target");

    assert_eq!(outcome.outcome, "completed", "{label}: {outcome:?}");
    assert_eq!(outcome.answer.as_deref(), Some(ANSWER), "{label}");
    assert_eq!(outcome.provider_turns, 1, "{label}");
    assert_eq!(server_a.request_count(), 0, "{label}");
    assert_eq!(server_b.request_count(), 1, "{label}");
    assert_eq!(request_body_model(&server_b, 0), MODEL_B, "{label}");
    let message = user_content(&server_b, 0);
    assert!(
        message.starts_with("Retained context from the handover snapshot:\n"),
        "{label}: {message}"
    );
    let body = server_b.requests()[0].body_json().expect("body json");
    assert!(
        body.to_string().contains(expected_marker),
        "{label}: {body}"
    );
    // The confirmed effect is replayed from its durable receipt, never
    // dispatched again: one journal row, still confirmed, no new file change.
    assert_eq!(journal_count(&db_path), 1, "{label}");
    assert_eq!(
        orch.database().get_journal(key).expect("journal row").state,
        JournalState::Confirmed,
        "{label}"
    );
    assert_eq!(file_change_count(&db_path), 0, "{label}");
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Completed, "{label}");
    assert_eq!(task.attempt, 2, "{label}");
}

#[test]
fn fresh_handover_target_restart_replays_confirmed_read_without_collision() {
    restart_fresh_handover_case(
        "read",
        &format!("{PROJECT}:{TASK}:attempt2:read_test_report"),
        &json!({"project": PROJECT, "report": REPORT_NAME}),
        &json!({"repository_read": {"path": "src.txt", "content": "fixture source\n"}}),
        vec![
            "repository_read".into(),
            "path_confined".into(),
            "synread01".into(),
        ],
        vec!["path_confined".into()],
        vec![READ_REPOSITORY_FILE_TOOL.into()],
        "synread01",
    );
}

#[test]
fn fresh_handover_target_restart_replays_confirmed_patch_without_reapply() {
    restart_fresh_handover_case(
        "patch",
        &format!(
            "{PROJECT}:{TASK}:attempt2:{}",
            impkeeper_runtime::APPLY_REPOSITORY_PATCH_TOOL
        ),
        &json!({"project": PROJECT, "report": REPORT_NAME}),
        &json!({"repository_patch": {
            "changes": [{"path": "src/a.txt", "kind": "replace", "change_id": "chg-1"}],
            "diff": "diff --git a/src/a.txt b/src/a.txt\n+edited\n",
            "truncated": false
        }}),
        vec![
            "repository_patch".into(),
            "patch_applied".into(),
            PATCH_CALL_ID.into(),
        ],
        vec!["patch_applied".into()],
        vec![impkeeper_runtime::APPLY_REPOSITORY_PATCH_TOOL.into()],
        PATCH_CALL_ID,
    );
}

#[test]
fn fresh_handover_target_restart_replays_confirmed_cargo_without_rerun() {
    restart_fresh_handover_case(
        "cargo",
        &format!(
            "{PROJECT}:{TASK}:attempt2:{}",
            impkeeper_runtime::RUN_CARGO_COMMAND_TOOL
        ),
        &json!({
            "project": PROJECT,
            "report": REPORT_NAME,
            "call": "syntest01",
            "command": "cargo-test"
        }),
        &json!({"cargo_command": {
            "command": "test",
            "status": "passed",
            "compiled": true,
            "passed": true,
            "exit_code": 0,
            "diagnostics": "ok",
            "diagnostics_bytes": 2,
            "diagnostics_truncated": false
        }}),
        vec![
            "repository_cargo".into(),
            "cargo_command".into(),
            "syntest01".into(),
        ],
        vec!["cargo_command_recorded".into()],
        vec![impkeeper_runtime::RUN_CARGO_COMMAND_TOOL.into()],
        "syntest01",
    );
}

#[test]
fn fresh_handover_target_denied_paid_billing_blocks_with_zero_provider_requests() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-fresh-paid.sqlite");
    let root = plain_project(dir.path());
    let (_fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    seed_first_turn_handover(
        &mut orch,
        clock.as_ref(),
        &redactor,
        "paid-api",
        MODEL_B,
        true,
    );
    let decisions = orch
        .list_failover_decisions(PROJECT, TASK)
        .expect("decisions");
    assert_eq!(decisions.len(), 1);
    assert!(decisions[0].paid_fallback_billed);
    assert_eq!(
        orch.list_handovers(PROJECT, TASK).expect("handovers").len(),
        1
    );
    let server_a = FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let server_paid =
        FixtureServer::start(vec![FixtureResponse::json(200, &json!({"choices": []}))]);
    let base_a = server_a.base_url();
    let base_paid = server_paid.base_url();
    let candidates = [candidate("paid-api", MODEL_B, true)];
    let requirements = RouteRequirements {
        requires_tools: true,
        paid_fallback_authorized: false,
        ..RouteRequirements::default()
    };
    let routes = [route_entry(&base_paid, "paid-api", MODEL_B)];
    let policy = BackoffPolicy::default();
    let failover = make_failover(&candidates, &requirements, &routes, &policy);
    let req = request(&root, &base_a, Some(failover));

    let outcome =
        run_next_task(&mut orch, &req, empty_job(), clock.clone(), &redactor).expect("run task");

    assert_eq!(outcome.outcome, "failed", "{outcome:?}");
    assert_eq!(
        outcome.reason.as_deref(),
        Some("paid_fallback_not_authorized")
    );
    assert_eq!(outcome.status.as_deref(), Some("blocked"));
    assert_eq!(outcome.provider_turns, 0);
    assert_eq!(server_a.request_count(), 0);
    assert_eq!(server_paid.request_count(), 0);
    assert_eq!(journal_count(&db_path), 0);
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(
        task.wait_reason.as_deref(),
        Some("paid_fallback_not_authorized")
    );
    assert!(
        orch.database()
            .get_lease(PROJECT, TASK)
            .expect("lease")
            .is_none()
    );
}

#[test]
fn over_length_snapshot_entry_fails_closed_instead_of_truncating() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("ft03-snapshot-bound.sqlite");
    let (fixed, clock) = fixed_clock(1_000);
    let redactor = Redactor::empty();
    let mut orch = open_orchestrator(&db_path, clock.as_ref());
    orch.database_mut()
        .create_task(PROJECT, TASK, fixed.as_ref(), &redactor)
        .expect("create task");
    let mut checkpoint = CheckpointDraft::minimal(1, GOAL, "continue on target");
    checkpoint.progress = vec!["a".repeat(200), "b".repeat(200), "c".repeat(200)];
    let task = orch.database().get_task(PROJECT, TASK).expect("task");
    orch.pause(
        PROJECT,
        TASK,
        task.version,
        &checkpoint,
        fixed.as_ref(),
        &redactor,
    )
    .expect("pause");
    let latest = orch
        .database()
        .latest_checkpoint_version(PROJECT, TASK)
        .expect("checkpoint")
        .expect("latest checkpoint");
    let after = orch.database().get_task(PROJECT, TASK).expect("task");
    let authority_entries = [ContextEntryDraft {
        kind: "objective",
        content: GOAL,
    }];
    let semantic_entries: [ContextEntryDraft<'static>; 0] = [];
    let error = orch
        .context_handover_task(
            ContextHandoverDraft {
                project_id: PROJECT,
                task_id: TASK,
                expected_task_version: after.version,
                kind: "provider_change",
                source_provider: "openai_compatible",
                source_model: MODEL_A,
                target_provider: "openai_compatible",
                target_model: MODEL_B,
                source_session: "session-a",
                target_session: "session-b",
                checkpoint_version: latest.version,
                target_context_tokens: Some(100_000),
                actor: "owner",
                note: "ft03 bound",
                rotation_reason: RotationReason::ProviderChange,
                resource: RotationResource {
                    tokens_before: 400,
                    tokens_after: 200,
                },
                authority_entries: &authority_entries,
                semantic_entries: &semantic_entries,
                loss_notes: &[],
            },
            fixed.as_ref(),
            &redactor,
        )
        .expect_err("over-length builder entry must fail closed");
    assert!(
        matches!(
            error,
            impkeeper_orchestrator::OrchestratorError::Storage(StorageError::Handover(
                "handover_context"
            ))
        ),
        "{error:?}"
    );
    assert!(
        orch.list_handovers(PROJECT, TASK)
            .expect("handovers")
            .is_empty(),
        "no handover is written on the refused snapshot"
    );
}
