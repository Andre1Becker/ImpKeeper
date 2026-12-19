use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{Value, json};
use synapbench_core::clock::FixedClock;
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::{PayloadRedactor, RedactionError, Redactor};
use synapbench_extensions::{
    Manifest, PackageSnapshot, WorkerInput, parse_manifest_value, parse_package_snapshot,
};
use synapbench_orchestrator::extensions::ExtensionMcpTransport;
use synapbench_orchestrator::{
    ActivationState, CatalogFilter, ExtensionActivationRequest, ExtensionInstallRequest,
    ExtensionKey, ExtensionMcpAccessRequest, ExtensionMcpCallCompletion, ExtensionMcpCallRequest,
    ExtensionMcpHealthCompletion, ExtensionMcpPlan, ExtensionMcpRegisterRequest,
    ExtensionProjectDeletion, ExtensionReviewRequest, ExtensionWorkerCompletion,
    ExtensionWorkerPlan, ExtensionWorkerRequest, InstallScope, InstallTarget, Orchestrator,
    OrchestratorError, ScopeContext, ScopeRef,
};
use synapbench_runtime::mcp::{EndpointIdentity, McpError};
use synapbench_storage::{Database, StorageError, WorkerInput as StorageWorkerInput, migrations};

const ALPHA: &str = "project-alpha";
const BETA: &str = "project-beta";
const NOW: i64 = 1_800_000_000;
const WORKER_FIXTURE: &str = include_str!("../../../fixtures/extensions/tool_alpha_worker.json");
const MCP_FIXTURE: &str = include_str!("../../../fixtures/extensions/mcp_alpha.json");

struct ChangingRedactor;

impl PayloadRedactor for ChangingRedactor {
    fn redact(&self, _value: &Value) -> Result<Value, RedactionError> {
        Ok(Value::String("changed".to_string()))
    }
}

fn open_fresh(dir: &Path, name: &str) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join(name);
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(13)).expect("open");
    orch.database_mut().migrate(&clock).expect("migrate");
    (orch, clock, db_path)
}

fn label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.label(),
    }
}

fn storage_label<T>(result: Result<T, StorageError>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(StorageError::Extension(reason)) => reason,
        Err(_) => "storage_error",
    }
}

fn worker_snapshot() -> PackageSnapshot {
    parse_package_snapshot(WORKER_FIXTURE).expect("worker fixture")
}

fn mcp_snapshot() -> PackageSnapshot {
    parse_package_snapshot(MCP_FIXTURE).expect("mcp fixture")
}

fn worker_key() -> ExtensionKey<'static> {
    ExtensionKey {
        scope: InstallScope::Project,
        extension_id: "alpha-runner",
        version: "0.1.0",
    }
}

fn mcp_key() -> ExtensionKey<'static> {
    ExtensionKey {
        scope: InstallScope::Project,
        extension_id: "alpha-mcp",
        version: "0.1.0",
    }
}

fn worker_manifest() -> Manifest {
    parse_manifest_value(&json!({
        "schema_version": 1,
        "id": "alpha-runner",
        "type": "tool",
        "version": "0.1.0",
        "name": "Fixture extension",
        "description": "Synthetic fixture extension",
        "license": "Apache-2.0",
        "origin": "archive",
        "compatibility": {"min_extension_contract": 1, "platforms": ["any"]},
        "dependencies": [],
        "entry_points": [{"kind": "executable", "path": "bin/run"}],
        "tools": ["runner"],
        "permissions": [
            {"kind": "process", "target": "fixture"},
            {"kind": "env", "target": "ALPHA_MODE"},
            {"kind": "credential", "target": "alpha-token"}
        ],
        "credentials": ["alpha-token"],
        "resource_limits": {"max_context_tokens": 2000, "max_runtime_seconds": 30, "max_memory_mb": 128},
        "config_keys": ["mode"],
        "persistence": "none",
        "activation": {"languages": [], "phases": [], "roles": []}
    }))
    .expect("worker manifest")
}

fn install(orch: &mut Orchestrator, clock: &FixedClock, project: &str, snapshot: &PackageSnapshot) {
    orch.install_extension_package(
        &ExtensionInstallRequest {
            target: InstallTarget::Project(project),
            snapshot,
            actor: "owner",
        },
        clock,
        &Redactor::empty(),
    )
    .expect("install");
}

fn review_and_activate(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    project: &str,
    key: ExtensionKey<'_>,
) {
    let digest = orch
        .get_extension_install(project, &key)
        .expect("install")
        .permission_digest;
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: project,
            key,
            permission_digest: &digest,
            approval_ref: "approval-review-1",
            actor: "owner",
        },
        clock,
        &Redactor::empty(),
    )
    .expect("review");
    orch.activate_extension(
        &ExtensionActivationRequest {
            project_id: project,
            key,
            scope: ScopeRef::project(project),
            approval_ref: Some("approval-activate-1"),
            actor: "owner",
        },
        clock,
        &Redactor::empty(),
    )
    .expect("activate");
}

#[allow(clippy::too_many_arguments)]
fn worker_request<'a>(
    project: &'a str,
    entry: &'a str,
    inputs: Vec<WorkerInput>,
    env_names: Vec<String>,
    credential_names: Vec<String>,
    config_keys: Vec<String>,
    timeout_seconds: u32,
    approval_ref: &'a str,
) -> ExtensionWorkerRequest<'a> {
    ExtensionWorkerRequest {
        project_id: project,
        key: worker_key(),
        actor: "owner",
        approval_ref,
        context: ScopeContext::project(project),
        entry_point_path: entry,
        inputs,
        env_names,
        credential_names,
        config_keys,
        timeout_seconds,
    }
}

fn ready_worker(orch: &mut Orchestrator, clock: &FixedClock) {
    install(orch, clock, ALPHA, &worker_snapshot());
    review_and_activate(orch, clock, ALPHA, worker_key());
    install(orch, clock, ALPHA, &mcp_snapshot());
    review_and_activate(orch, clock, ALPHA, mcp_key());
}

fn failing_http(port: u16, path: &str) -> ExtensionMcpTransport<'static> {
    synapbench_orchestrator::extensions::ExtensionMcpTransport::Http {
        endpoint: EndpointIdentity::loopback(port, path),
        post: Box::new(|_, _, _, _, _| Err(McpError::TransportUnavailable)),
    }
}

fn register_mcp_server(orch: &mut Orchestrator, clock: &FixedClock) {
    orch.register_extension_mcp_server(
        &ExtensionMcpRegisterRequest {
            project_id: ALPHA,
            key: mcp_key(),
            actor: "owner",
            approval_ref: "approval-mcp-1",
            transport_kind: "stdio",
            transport_ref: "synapbench-mcp-fixture-server",
            timeout_seconds: 10,
        },
        clock,
        &Redactor::empty(),
    )
    .unwrap();
}

#[test]
fn worker_and_mcp_types_activate_only_with_required_entry_points() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "eligibility.sqlite");
    let empty = Redactor::empty();
    // Worker fixture package activates after review.
    install(&mut orch, &clock, ALPHA, &worker_snapshot());
    review_and_activate(&mut orch, &clock, ALPHA, worker_key());
    // MCP fixture package activates after review.
    install(&mut orch, &clock, ALPHA, &mcp_snapshot());
    review_and_activate(&mut orch, &clock, ALPHA, mcp_key());
    let states: Vec<ActivationState> = orch
        .list_extension_activations(ALPHA, 16)
        .unwrap()
        .into_iter()
        .map(|row| row.state)
        .collect();
    assert_eq!(
        states,
        vec![ActivationState::Active, ActivationState::Active]
    );

    // A tool manifest with a module entry point stays refused.
    let mut module_manifest = worker_manifest().to_value();
    module_manifest["id"] = json!("alpha-module");
    module_manifest["entry_points"] = json!([{"kind": "module", "path": "module.bin"}]);
    let module_manifest = parse_manifest_value(&module_manifest).unwrap();
    let module_pkg = PackageSnapshot::assemble(
        module_manifest,
        "",
        &[("module.bin", synapbench_extensions::FileKind::Other, b"m")],
    );
    install(&mut orch, &clock, ALPHA, &module_pkg);
    let module_key = ExtensionKey {
        scope: InstallScope::Project,
        extension_id: "alpha-module",
        version: "0.1.0",
    };
    let digest = orch
        .get_extension_install(ALPHA, &module_key)
        .unwrap()
        .permission_digest;
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: ALPHA,
            key: module_key,
            permission_digest: &digest,
            approval_ref: "approval-review-1",
            actor: "owner",
        },
        &clock,
        &empty,
    )
    .unwrap();
    assert_eq!(
        label(orch.activate_extension(
            &ExtensionActivationRequest {
                project_id: ALPHA,
                key: module_key,
                scope: ScopeRef::project(ALPHA),
                approval_ref: Some("approval-activate-1"),
                actor: "owner",
            },
            &clock,
            &empty,
        )),
        "extension_executable_unsupported"
    );
}

#[test]
fn worker_requests_fail_closed_with_fixed_labels_and_audited_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "worker-refusals.sqlite");
    let empty = Redactor::empty();
    let program = PathBuf::from("/nonexistent/extension-worker");
    let root = dir.path();

    install(&mut orch, &clock, ALPHA, &worker_snapshot());
    let digest = orch
        .get_extension_install(ALPHA, &worker_key())
        .unwrap()
        .permission_digest;
    // Unreviewed before activation.
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(
                ALPHA,
                "bin/run",
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                5,
                "approval-1"
            ),
            root,
            &program,
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_permission_unreviewed"
    );
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: ALPHA,
            key: worker_key(),
            permission_digest: &digest,
            approval_ref: "approval-review-1",
            actor: "owner",
        },
        &clock,
        &empty,
    )
    .unwrap();
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(
                ALPHA,
                "bin/run",
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                5,
                "approval-1"
            ),
            root,
            &program,
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_not_active"
    );
    orch.activate_extension(
        &ExtensionActivationRequest {
            project_id: ALPHA,
            key: worker_key(),
            scope: ScopeRef::project(ALPHA),
            approval_ref: Some("approval-activate-1"),
            actor: "owner",
        },
        &clock,
        &empty,
    )
    .unwrap();

    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(
                ALPHA,
                "bin/run",
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                5,
                ""
            ),
            root,
            &program,
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_worker_unauthorized"
    );
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(
                ALPHA,
                "bin/other",
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                5,
                "approval-1"
            ),
            root,
            &program,
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_worker_entry"
    );
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(
                ALPHA,
                "bin/run",
                Vec::new(),
                vec!["UNDECLARED".to_string()],
                Vec::new(),
                Vec::new(),
                5,
                "approval-1"
            ),
            root,
            &program,
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_worker_env"
    );
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(
                ALPHA,
                "bin/run",
                Vec::new(),
                Vec::new(),
                vec!["beta-token".to_string()],
                Vec::new(),
                5,
                "approval-1"
            ),
            root,
            &program,
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_worker_credential"
    );
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(
                ALPHA,
                "bin/run",
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec!["debug".to_string()],
                5,
                "approval-1"
            ),
            root,
            &program,
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_worker_config"
    );
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(
                ALPHA,
                "bin/run",
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                31,
                "approval-1"
            ),
            root,
            &program,
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_worker_timeout"
    );
    let refusals: Vec<String> = orch
        .list_extension_audit(ALPHA, 0, 128)
        .unwrap()
        .into_iter()
        .filter(|row| row.decision == "refusal")
        .map(|row| row.reason)
        .collect();
    for reason in [
        "extension_permission_unreviewed",
        "extension_not_active",
        "extension_worker_entry",
        "extension_worker_env",
        "extension_worker_credential",
        "extension_worker_config",
        "extension_worker_timeout",
    ] {
        assert!(refusals.iter().any(|row| row == reason), "{reason}");
    }
}

#[test]
fn changing_redactor_fails_closed_before_any_write_or_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "worker-redaction.sqlite");
    ready_worker(&mut orch, &clock);
    let program = PathBuf::from("/nonexistent/extension-worker");
    let request = worker_request(
        ALPHA,
        "bin/run",
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        5,
        "approval-1",
    );
    assert_eq!(
        label(orch.run_extension_worker(
            &request,
            dir.path(),
            &program,
            None,
            None,
            &clock,
            &ChangingRedactor,
        )),
        "extension_redaction"
    );
    assert!(
        orch.list_extension_worker_runs(ALPHA, 8)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn worker_missing_binary_pre_spawn_cancel_and_credential_denial_are_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "worker-outcomes.sqlite");
    ready_worker(&mut orch, &clock);
    let missing = dir.path().join("missing-worker");
    let ok_request = worker_request(
        ALPHA,
        "bin/run",
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        5,
        "approval-1",
    );
    let unavailable = orch
        .run_extension_worker(
            &ok_request,
            dir.path(),
            &missing,
            None,
            None,
            &clock,
            &Redactor::empty(),
        )
        .unwrap();
    assert_eq!(unavailable.outcome, "failed");
    assert_eq!(unavailable.reason, "worker_unavailable");
    assert!(!unavailable.worker_started);
    assert!(!unavailable.worker_stopped);

    let cancel = || true;
    let cancelled = orch
        .run_extension_worker(
            &ok_request,
            dir.path(),
            &missing,
            None,
            Some(&cancel),
            &clock,
            &Redactor::empty(),
        )
        .unwrap();
    assert_eq!(cancelled.outcome, "cancelled");
    assert_eq!(cancelled.reason, "worker_cancelled");
    assert!(!cancelled.worker_started);
    assert!(!cancelled.worker_stopped);

    let credential_request = worker_request(
        ALPHA,
        "bin/run",
        Vec::new(),
        Vec::new(),
        vec!["alpha-token".to_string()],
        Vec::new(),
        5,
        "approval-1",
    );
    let denied = orch
        .run_extension_worker(
            &credential_request,
            dir.path(),
            &missing,
            None,
            None,
            &clock,
            &Redactor::empty(),
        )
        .unwrap();
    assert_eq!(denied.outcome, "denied");
    assert_eq!(denied.reason, "credential_unavailable");
    assert!(!denied.worker_started);
    assert!(!denied.worker_stopped);
    let runs = orch.list_extension_worker_runs(ALPHA, 16).unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(
        orch.get_extension_worker_run(ALPHA, unavailable.run_seq)
            .unwrap(),
        unavailable
    );
    assert_eq!(
        label(orch.get_extension_worker_run(BETA, unavailable.run_seq)),
        "extension_not_found"
    );
}

#[test]
fn worker_finish_validates_labels_and_rolls_back_with_its_audit_row() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "worker-atomic.sqlite");
    ready_worker(&mut orch, &clock);
    let request = worker_request(
        ALPHA,
        "bin/run",
        vec![WorkerInput {
            name: "fixture_mode".to_string(),
            value: "ok".to_string(),
        }],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        5,
        "approval-1",
    );
    let plan: ExtensionWorkerPlan = orch
        .database_mut()
        .prepare_extension_worker_run(&request, &clock, &Redactor::empty())
        .unwrap();
    let _ = StorageWorkerInput {
        name: "unused".to_string(),
        value: "x".to_string(),
    };
    let bad = ExtensionWorkerCompletion {
        outcome: "ok",
        reason: "worker_failed",
        worker_started: true,
        worker_stopped: true,
        output_digest: "",
        output_size: 0,
    };
    assert_eq!(
        storage_label(orch.database_mut().finish_extension_worker_run(
            &plan,
            &bad,
            &clock,
            &Redactor::empty()
        )),
        "extension_worker_label"
    );
    // Temporary trigger aborts the audit insert after the run row insert.
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER test_rollback_worker BEFORE INSERT ON extension_audit
             WHEN NEW.decision = 'worker' AND NEW.reason = 'ok'
             BEGIN SELECT RAISE(ABORT, 'worker_rollback'); END;",
        )
        .unwrap();
    }
    let good = ExtensionWorkerCompletion {
        outcome: "ok",
        reason: "ok",
        worker_started: true,
        worker_stopped: true,
        output_digest: &"a".repeat(64),
        output_size: 12,
    };
    assert!(
        orch.database_mut()
            .finish_extension_worker_run(&plan, &good, &clock, &Redactor::empty())
            .is_err()
    );
    assert!(
        orch.list_extension_worker_runs(ALPHA, 8)
            .unwrap()
            .is_empty()
    );
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch("DROP TRIGGER test_rollback_worker;")
            .unwrap();
    }
    let record = orch
        .database_mut()
        .finish_extension_worker_run(&plan, &good, &clock, &Redactor::empty())
        .unwrap();
    assert_eq!(record.outcome, "ok");
    assert_eq!(record.output_digest, "a".repeat(64));
    assert_eq!(orch.list_extension_worker_runs(ALPHA, 8).unwrap().len(), 1);
    let audit = orch.list_extension_audit(ALPHA, 0, 64).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.decision == "worker" && row.reason == "ok")
    );
}

#[test]
fn tampered_worker_and_mcp_rows_fail_closed_on_read() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "worker-payload.sqlite");
    ready_worker(&mut orch, &clock);
    let conn = Connection::open(&db_path).unwrap();
    // Worker run row passing SQL CHECKs but violating the outcome pair rule.
    conn.execute(
        "INSERT INTO extension_worker_runs
            (project_id, install_seq, install_scope, extension_id, version, scope_kind, scope_id,
             entry_point_kind, entry_point_path, input_names_json, input_digest, env_names_json,
             credential_names_json, config_keys_json, timeout_seconds, outcome, reason,
             worker_started, worker_stopped, output_digest, output_size, actor, created_at)
         VALUES (?1, 1, 'project', 'alpha-runner', '0.1.0', 'project', ?1, 'executable', 'bin/run',
                 '[]', ?2, '[]', '[]', '[]', 5, 'ok', 'worker_failed', 1, 1, '', 0, 'owner', 1)",
        rusqlite::params![ALPHA, "c".repeat(64)],
    )
    .unwrap();
    assert_eq!(
        label(orch.list_extension_worker_runs(ALPHA, 8)),
        "extension_payload"
    );
    let conn = Connection::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO extension_mcp_servers
            (project_id, install_seq, install_scope, extension_id, version, server_id,
             transport_kind, transport_ref, timeout_seconds, permission_digest, state,
             approval_ref, registered_by, created_at, updated_at)
         VALUES (?1, 2, 'project', 'alpha-mcp', '0.1.0', 'alpha-mcp', 'stdio', 'bad ref',
                 10, ?2, 'registered', 'approval-1', 'owner', 1, 1)",
        rusqlite::params![ALPHA, "d".repeat(64)],
    )
    .unwrap();
    assert_eq!(
        label(orch.list_extension_mcp_servers(ALPHA, 8)),
        "extension_payload"
    );
}

#[test]
fn mcp_registration_is_lazy_validated_and_refusals_are_audited() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "mcp-register.sqlite");
    let empty = Redactor::empty();
    install(&mut orch, &clock, ALPHA, &mcp_snapshot());
    let register = |orch: &mut Orchestrator,
                    transport_kind: &str,
                    transport_ref: &str,
                    timeout_seconds: u32,
                    approval_ref: &str| {
        orch.register_extension_mcp_server(
            &ExtensionMcpRegisterRequest {
                project_id: ALPHA,
                key: mcp_key(),
                actor: "owner",
                approval_ref,
                transport_kind,
                transport_ref,
                timeout_seconds,
            },
            &clock,
            &Redactor::empty(),
        )
    };
    assert_eq!(
        label(register(
            &mut orch,
            "stdio",
            "fixture-mcp",
            10,
            "approval-1"
        )),
        "extension_permission_unreviewed"
    );
    let digest = orch
        .get_extension_install(ALPHA, &mcp_key())
        .unwrap()
        .permission_digest;
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: ALPHA,
            key: mcp_key(),
            permission_digest: &digest,
            approval_ref: "approval-review-1",
            actor: "owner",
        },
        &clock,
        &empty,
    )
    .unwrap();
    assert_eq!(
        label(register(
            &mut orch,
            "stdio",
            "fixture-mcp",
            10,
            "approval-1"
        )),
        "extension_not_active"
    );
    orch.activate_extension(
        &ExtensionActivationRequest {
            project_id: ALPHA,
            key: mcp_key(),
            scope: ScopeRef::project(ALPHA),
            approval_ref: Some("approval-activate-1"),
            actor: "owner",
        },
        &clock,
        &empty,
    )
    .unwrap();
    assert_eq!(
        label(register(&mut orch, "stdio", "bad ref", 10, "approval-1")),
        "extension_mcp_transport"
    );
    assert_eq!(
        label(register(&mut orch, "stdio", "fixture-mcp", 0, "approval-1")),
        "extension_mcp_timeout"
    );
    assert_eq!(
        label(register(
            &mut orch,
            "stdio",
            "fixture-mcp",
            61,
            "approval-1"
        )),
        "extension_mcp_timeout"
    );
    assert_eq!(
        label(register(&mut orch, "stdio", "fixture-mcp", 10, "")),
        "extension_mcp_unauthorized"
    );
    let server = register(&mut orch, "stdio", "fixture-mcp", 10, "approval-1").unwrap();
    assert_eq!(server.state, "registered");
    assert_eq!(server.server_id, "alpha-mcp");
    let audit_before = orch.list_extension_audit(ALPHA, 0, 64).unwrap().len();
    // Exact duplicate is idempotent without a new audit row.
    let duplicate = register(&mut orch, "stdio", "fixture-mcp", 10, "approval-1").unwrap();
    assert_eq!(duplicate, server);
    assert_eq!(
        orch.list_extension_audit(ALPHA, 0, 64).unwrap().len(),
        audit_before
    );
    // Re-register with a new approval reference refreshes and audits.
    let refreshed = register(&mut orch, "stdio", "fixture-mcp", 10, "approval-2").unwrap();
    assert_eq!(refreshed.approval_ref, "approval-2");
    let disconnected = orch
        .disconnect_extension_mcp_server(ALPHA, "alpha-mcp", "owner", &clock, &empty)
        .unwrap();
    assert_eq!(disconnected.state, "disconnected");
    let again = orch
        .disconnect_extension_mcp_server(ALPHA, "alpha-mcp", "owner", &clock, &empty)
        .unwrap();
    assert_eq!(again.state, "disconnected");
    assert_eq!(
        label(orch.check_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-2",
                context: ScopeContext::project(ALPHA),
            },
            synapbench_orchestrator::extensions::ExtensionMcpTransport::Stdio {
                program: PathBuf::from("/nonexistent/mcp-fixture-server"),
                args: Vec::new(),
            },
            None,
            &clock,
            &empty,
        )),
        "extension_mcp_disconnected"
    );
    assert_eq!(
        label(orch.check_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: BETA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-2",
                context: ScopeContext::project(BETA),
            },
            synapbench_orchestrator::extensions::ExtensionMcpTransport::Stdio {
                program: PathBuf::from("/nonexistent/mcp-fixture-server"),
                args: Vec::new(),
            },
            None,
            &clock,
            &empty,
        )),
        "extension_mcp_not_found"
    );
    let mcp_refusals: Vec<String> = orch
        .list_extension_audit(ALPHA, 0, 256)
        .unwrap()
        .into_iter()
        .filter(|row| row.decision == "refusal")
        .map(|row| row.reason)
        .collect();
    for reason in [
        "extension_permission_unreviewed",
        "extension_not_active",
        "extension_mcp_disconnected",
    ] {
        assert!(mcp_refusals.iter().any(|row| row == reason), "{reason}");
    }
}

#[test]
fn mcp_health_and_call_finish_roll_back_with_audit_and_conflict_on_plan_drift() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "mcp-finish.sqlite");
    let empty = Redactor::empty();
    ready_worker(&mut orch, &clock);
    orch.register_extension_mcp_server(
        &ExtensionMcpRegisterRequest {
            project_id: ALPHA,
            key: mcp_key(),
            actor: "owner",
            approval_ref: "approval-mcp-1",
            transport_kind: "stdio",
            transport_ref: "synapbench-mcp-fixture-server",
            timeout_seconds: 10,
        },
        &clock,
        &empty,
    )
    .unwrap();
    let plan: ExtensionMcpPlan = orch
        .database_mut()
        .prepare_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
            },
            &clock,
            &empty,
        )
        .unwrap();
    let bad_health = ExtensionMcpHealthCompletion {
        outcome: "ok",
        reason: "ok",
        connected: false,
        tools_count: 1,
    };
    assert_eq!(
        storage_label(orch.database_mut().finish_extension_mcp_health(
            &plan,
            &bad_health,
            &clock,
            &empty
        )),
        "extension_mcp_label"
    );
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER test_rollback_mcp_health BEFORE INSERT ON extension_audit
             WHEN NEW.decision = 'mcp_health'
             BEGIN SELECT RAISE(ABORT, 'mcp_health_rollback'); END;",
        )
        .unwrap();
    }
    let good_health = ExtensionMcpHealthCompletion {
        outcome: "ok",
        reason: "ok",
        connected: true,
        tools_count: 2,
    };
    assert!(
        orch.database_mut()
            .finish_extension_mcp_health(&plan, &good_health, &clock, &empty)
            .is_err()
    );
    assert!(
        orch.list_extension_mcp_health_checks(ALPHA, "alpha-mcp", 8)
            .unwrap()
            .is_empty()
    );
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch("DROP TRIGGER test_rollback_mcp_health;")
            .unwrap();
    }
    let health = orch
        .database_mut()
        .finish_extension_mcp_health(&plan, &good_health, &clock, &empty)
        .unwrap();
    assert_eq!(health.outcome, "ok");
    let audit = orch.list_extension_audit(ALPHA, 0, 128).unwrap();
    assert!(audit.iter().any(|row| row.decision == "mcp_connect"));
    assert!(audit.iter().any(|row| row.decision == "mcp_health"));

    // Call plan: bounded arguments are canonicalized and hashed.
    let call_request = ExtensionMcpCallRequest {
        project_id: ALPHA,
        actor: "owner",
        server_id: "alpha-mcp",
        approval_ref: "approval-mcp-1",
        context: ScopeContext::project(ALPHA),
        tool_name: "report_lookup",
        arguments_json: "{ \"project\" : \"alpha\" }",
    };
    assert_eq!(
        storage_label(orch.database_mut().prepare_extension_mcp_call(
            &ExtensionMcpCallRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
                tool_name: "bad tool",
                arguments_json: "{}",
            },
            &clock,
            &empty,
        )),
        "extension_mcp_tool"
    );
    let call_plan: ExtensionMcpPlan = orch
        .database_mut()
        .prepare_extension_mcp_call(&call_request, &clock, &empty)
        .unwrap();
    assert_eq!(call_plan.arguments_json, r#"{"project":"alpha"}"#);
    assert_eq!(call_plan.arguments_digest.len(), 64);
    let bad_call = ExtensionMcpCallCompletion {
        outcome: "ok",
        reason: "ok",
        is_error: true,
        output_digest: "",
        output_size: 0,
    };
    assert_eq!(
        storage_label(
            orch.database_mut()
                .finish_extension_mcp_call(&call_plan, &bad_call, &clock, &empty)
        ),
        "extension_mcp_label"
    );
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER test_rollback_mcp_call BEFORE INSERT ON extension_audit
             WHEN NEW.decision = 'mcp_call'
             BEGIN SELECT RAISE(ABORT, 'mcp_call_rollback'); END;",
        )
        .unwrap();
    }
    let good_call = ExtensionMcpCallCompletion {
        outcome: "ok",
        reason: "ok",
        is_error: false,
        output_digest: &"e".repeat(64),
        output_size: 8,
    };
    assert!(
        orch.database_mut()
            .finish_extension_mcp_call(&call_plan, &good_call, &clock, &empty)
            .is_err()
    );
    assert!(
        orch.list_extension_mcp_calls(ALPHA, "alpha-mcp", 8)
            .unwrap()
            .is_empty()
    );
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch("DROP TRIGGER test_rollback_mcp_call;")
            .unwrap();
    }
    let call = orch
        .database_mut()
        .finish_extension_mcp_call(&call_plan, &good_call, &clock, &empty)
        .unwrap();
    assert_eq!(call.outcome, "ok");
    assert_eq!(
        orch.list_extension_mcp_calls(ALPHA, "alpha-mcp", 8)
            .unwrap()
            .len(),
        1
    );

    // Plan drift after preparation fails closed with the conflict label.
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE extension_mcp_servers SET timeout_seconds = 9 WHERE server_id = 'alpha-mcp'",
            [],
        )
        .unwrap();
    }
    assert_eq!(
        storage_label(orch.database_mut().finish_extension_mcp_health(
            &plan,
            &good_health,
            &clock,
            &empty
        )),
        "extension_mcp_conflict"
    );
}

#[test]
fn schema_27_fails_closed_for_every_new_api_then_upgrades_to_28() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("schema27.sqlite");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at INTEGER NOT NULL
            );",
        )
        .unwrap();
        for migration in migrations::MIGRATIONS
            .iter()
            .filter(|migration| migration.version <= 27)
        {
            conn.execute_batch(migration.sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![migration.version, migration.name, NOW],
            )
            .unwrap();
        }
    }
    let clock = FixedClock::new(NOW);
    let mut db = Database::open(&db_path).unwrap();
    let empty = Redactor::empty();
    assert_eq!(storage_label(db.has_extension_schema()), "extension_schema");
    let request = worker_request(
        ALPHA,
        "bin/run",
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        5,
        "approval-1",
    );
    let key = worker_key();
    let mcp_key = mcp_key();
    assert_eq!(
        storage_label(db.prepare_extension_worker_run(&request, &clock, &empty)),
        "extension_schema"
    );
    let dummy_plan = ExtensionWorkerPlan {
        project_id: ALPHA.to_string(),
        install_seq: 1,
        install_scope: InstallScope::Project,
        extension_id: "alpha-runner".to_string(),
        version: "0.1.0".to_string(),
        permission_digest: "a".repeat(64),
        scope_kind: "project".to_string(),
        scope_id: ALPHA.to_string(),
        entry_point_kind: "executable".to_string(),
        entry_point_path: "bin/run".to_string(),
        input_names: Vec::new(),
        input_digest: "b".repeat(64),
        env_names: Vec::new(),
        credential_names: Vec::new(),
        config_keys: Vec::new(),
        timeout_seconds: 5,
        actor: "owner".to_string(),
        approval_ref: "approval-1".to_string(),
        payload_json: "{}".to_string(),
    };
    let completion = ExtensionWorkerCompletion {
        outcome: "ok",
        reason: "ok",
        worker_started: true,
        worker_stopped: true,
        output_digest: "",
        output_size: 0,
    };
    assert_eq!(
        storage_label(db.finish_extension_worker_run(&dummy_plan, &completion, &clock, &empty)),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.get_extension_worker_run(ALPHA, 1)),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.list_extension_worker_runs(ALPHA, 8)),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.register_extension_mcp_server(
            &ExtensionMcpRegisterRequest {
                project_id: ALPHA,
                key,
                actor: "owner",
                approval_ref: "approval-1",
                transport_kind: "stdio",
                transport_ref: "fixture-mcp",
                timeout_seconds: 5,
            },
            &clock,
            &empty,
        )),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.get_extension_mcp_server(ALPHA, "alpha-mcp")),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.list_extension_mcp_servers(ALPHA, 8)),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.prepare_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-1",
                context: ScopeContext::project(ALPHA),
            },
            &clock,
            &empty,
        )),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.prepare_extension_mcp_call(
            &ExtensionMcpCallRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-1",
                context: ScopeContext::project(ALPHA),
                tool_name: "report_lookup",
                arguments_json: "{}",
            },
            &clock,
            &empty,
        )),
        "extension_schema"
    );
    let dummy_mcp_plan = ExtensionMcpPlan {
        project_id: ALPHA.to_string(),
        server_seq: 1,
        server_id: "alpha-mcp".to_string(),
        install_seq: 1,
        install_scope: InstallScope::Project,
        extension_id: "alpha-mcp".to_string(),
        version: "0.1.0".to_string(),
        permission_digest: "c".repeat(64),
        transport_kind: "stdio".to_string(),
        transport_ref: "fixture-mcp".to_string(),
        timeout_seconds: 5,
        actor: "owner".to_string(),
        approval_ref: "approval-1".to_string(),
        scope_kind: "project".to_string(),
        scope_id: ALPHA.to_string(),
        tool_name: String::new(),
        arguments_json: String::new(),
        arguments_digest: String::new(),
    };
    let health_completion = ExtensionMcpHealthCompletion {
        outcome: "ok",
        reason: "ok",
        connected: true,
        tools_count: 1,
    };
    assert_eq!(
        storage_label(db.finish_extension_mcp_health(
            &dummy_mcp_plan,
            &health_completion,
            &clock,
            &empty,
        )),
        "extension_schema"
    );
    let call_completion = ExtensionMcpCallCompletion {
        outcome: "ok",
        reason: "ok",
        is_error: false,
        output_digest: "",
        output_size: 0,
    };
    assert_eq!(
        storage_label(db.finish_extension_mcp_call(
            &dummy_mcp_plan,
            &call_completion,
            &clock,
            &empty,
        )),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.disconnect_extension_mcp_server(
            ALPHA,
            "alpha-mcp",
            "owner",
            &clock,
            &empty
        )),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.list_extension_mcp_health_checks(ALPHA, "alpha-mcp", 8)),
        "extension_schema"
    );
    assert_eq!(
        storage_label(db.list_extension_mcp_calls(ALPHA, "alpha-mcp", 8)),
        "extension_schema"
    );
    let _ = mcp_key;
    // Upgrade applies only 0028 and creates empty new tables.
    let applied = db.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 4);
    assert_eq!(applied[0].version, 28);
    assert_eq!(applied[0].name, "0028_extension_workers");
    assert_eq!(applied[1].version, 29);
    assert_eq!(applied[1].name, "0029_extension_hooks_workflows");
    assert_eq!(applied[2].version, 30);
    assert_eq!(applied[2].name, "0030_extension_provenance_telemetry");
    assert_eq!(applied[3].version, 31);
    assert_eq!(applied[3].name, "0031_activity_achievements");
    assert!(db.has_extension_schema().unwrap());
    assert_eq!(db.schema_version().unwrap(), 31);
    drop(db);
    let conn = Connection::open(&db_path).unwrap();
    for table in [
        "extension_worker_runs",
        "extension_mcp_servers",
        "extension_mcp_health_checks",
        "extension_mcp_calls",
    ] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
    }
}

#[test]
fn project_deletion_removes_worker_and_mcp_rows_only_for_that_project() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "worker-delete.sqlite");
    let empty = Redactor::empty();
    ready_worker(&mut orch, &clock);
    let request = worker_request(
        ALPHA,
        "bin/run",
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        5,
        "approval-1",
    );
    let missing = dir.path().join("missing-worker");
    orch.run_extension_worker(&request, dir.path(), &missing, None, None, &clock, &empty)
        .unwrap();
    orch.register_extension_mcp_server(
        &ExtensionMcpRegisterRequest {
            project_id: ALPHA,
            key: mcp_key(),
            actor: "owner",
            approval_ref: "approval-mcp-1",
            transport_kind: "stdio",
            transport_ref: "synapbench-mcp-fixture-server",
            timeout_seconds: 10,
        },
        &clock,
        &empty,
    )
    .unwrap();
    let plan = orch
        .database_mut()
        .prepare_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
            },
            &clock,
            &empty,
        )
        .unwrap();
    orch.database_mut()
        .finish_extension_mcp_health(
            &plan,
            &ExtensionMcpHealthCompletion {
                outcome: "ok",
                reason: "ok",
                connected: true,
                tools_count: 2,
            },
            &clock,
            &empty,
        )
        .unwrap();
    let call_plan = orch
        .database_mut()
        .prepare_extension_mcp_call(
            &ExtensionMcpCallRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
                tool_name: "report_lookup",
                arguments_json: "{}",
            },
            &clock,
            &empty,
        )
        .unwrap();
    orch.database_mut()
        .finish_extension_mcp_call(
            &call_plan,
            &ExtensionMcpCallCompletion {
                outcome: "ok",
                reason: "ok",
                is_error: false,
                output_digest: &"f".repeat(64),
                output_size: 4,
            },
            &clock,
            &empty,
        )
        .unwrap();
    let deleted = orch
        .delete_project_extensions(
            &ExtensionProjectDeletion {
                project_id: ALPHA,
                actor: "owner",
                approval_ref: Some("approval-delete-1"),
            },
            &empty,
        )
        .unwrap();
    assert_eq!(deleted.removed_worker_runs, 1);
    assert_eq!(deleted.removed_mcp_servers, 1);
    assert_eq!(deleted.removed_mcp_health_checks, 1);
    assert_eq!(deleted.removed_mcp_calls, 1);
    assert!(
        orch.list_extension_worker_runs(ALPHA, 8)
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.list_extension_mcp_servers(ALPHA, 8)
            .unwrap()
            .is_empty()
    );
    // BETA and global state stay untouched.
    assert_eq!(
        orch.list_extension_catalog(&ScopeContext::project(BETA), &CatalogFilter::default())
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn changing_redactor_fails_closed_for_mcp_registration_and_finish() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "mcp-redaction.sqlite");
    ready_worker(&mut orch, &clock);
    assert_eq!(
        label(orch.register_extension_mcp_server(
            &ExtensionMcpRegisterRequest {
                project_id: ALPHA,
                key: mcp_key(),
                actor: "owner",
                approval_ref: "approval-mcp-1",
                transport_kind: "stdio",
                transport_ref: "synapbench-mcp-fixture-server",
                timeout_seconds: 10,
            },
            &clock,
            &ChangingRedactor,
        )),
        "extension_redaction"
    );
    assert!(
        orch.list_extension_mcp_servers(ALPHA, 8)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn undeclared_mcp_tool_is_refused_before_connect_and_audited() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "mcp-undeclared.sqlite");
    ready_worker(&mut orch, &clock);
    register_mcp_server(&mut orch, &clock);
    let label = label(orch.call_extension_mcp_tool(
        &ExtensionMcpCallRequest {
            project_id: ALPHA,
            actor: "owner",
            server_id: "alpha-mcp",
            approval_ref: "approval-mcp-1",
            context: ScopeContext::project(ALPHA),
            tool_name: "undeclared_tool",
            arguments_json: "{}",
        },
        ExtensionMcpTransport::Stdio {
            program: PathBuf::from("/nonexistent/never-spawned"),
            args: Vec::new(),
        },
        None,
        &clock,
        &Redactor::empty(),
    ));
    assert_eq!(label, "extension_mcp_tool_undeclared");
    assert!(
        orch.list_extension_mcp_calls(ALPHA, "alpha-mcp", 8)
            .unwrap()
            .is_empty()
    );
    let audit = orch.list_extension_audit(ALPHA, 0, 128).unwrap();
    assert!(
        audit
            .iter()
            .any(|row| row.decision == "refusal" && row.reason == "extension_mcp_tool_undeclared")
    );
}

#[test]
fn mcp_finish_conflicts_after_disconnect_and_worker_plan_is_bound_to_install() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "plan-conflict.sqlite");
    let empty = Redactor::empty();
    ready_worker(&mut orch, &clock);
    register_mcp_server(&mut orch, &clock);
    let plan = orch
        .database_mut()
        .prepare_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
            },
            &clock,
            &empty,
        )
        .unwrap();
    let health_completion = ExtensionMcpHealthCompletion {
        outcome: "ok",
        reason: "ok",
        connected: true,
        tools_count: 2,
    };
    orch.disconnect_extension_mcp_server(ALPHA, "alpha-mcp", "owner", &clock, &empty)
        .unwrap();
    assert_eq!(
        storage_label(orch.database_mut().finish_extension_mcp_health(
            &plan,
            &health_completion,
            &clock,
            &empty
        )),
        "extension_mcp_conflict"
    );
    assert!(
        orch.list_extension_mcp_health_checks(ALPHA, "alpha-mcp", 8)
            .unwrap()
            .is_empty()
    );
    register_mcp_server(&mut orch, &clock);
    assert!(
        orch.database_mut()
            .finish_extension_mcp_health(&plan, &health_completion, &clock, &empty)
            .is_ok()
    );

    let request = worker_request(
        ALPHA,
        "bin/run",
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        5,
        "approval-1",
    );
    let worker_plan = orch
        .database_mut()
        .prepare_extension_worker_run(&request, &clock, &empty)
        .unwrap();
    let worker_completion = ExtensionWorkerCompletion {
        outcome: "ok",
        reason: "ok",
        worker_started: true,
        worker_stopped: true,
        output_digest: &"a".repeat(64),
        output_size: 4,
    };
    let mut foreign = worker_plan.clone();
    foreign.project_id = BETA.to_string();
    foreign.scope_id = BETA.to_string();
    assert_eq!(
        storage_label(orch.database_mut().finish_extension_worker_run(
            &foreign,
            &worker_completion,
            &clock,
            &empty
        )),
        "extension_worker_conflict"
    );
    let mut drifted = worker_plan.clone();
    drifted.version = "9.9.9".to_string();
    assert_eq!(
        storage_label(orch.database_mut().finish_extension_worker_run(
            &drifted,
            &worker_completion,
            &clock,
            &empty
        )),
        "extension_worker_conflict"
    );
    assert!(
        orch.list_extension_worker_runs(ALPHA, 8)
            .unwrap()
            .is_empty()
    );
    let record = orch
        .database_mut()
        .finish_extension_worker_run(&worker_plan, &worker_completion, &clock, &empty)
        .unwrap();
    assert_eq!(record.run_seq, 1);
}

#[test]
fn streamable_http_transport_uses_loopback_endpoint_and_records_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, _db) = open_fresh(dir.path(), "mcp-http.sqlite");
    let empty = Redactor::empty();
    ready_worker(&mut orch, &clock);
    orch.register_extension_mcp_server(
        &ExtensionMcpRegisterRequest {
            project_id: ALPHA,
            key: mcp_key(),
            actor: "owner",
            approval_ref: "approval-mcp-1",
            transport_kind: "streamable_http",
            transport_ref: "http://127.0.0.1:8080/mcp",
            timeout_seconds: 10,
        },
        &clock,
        &empty,
    )
    .unwrap();
    let health = orch
        .check_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
            },
            failing_http(8080, "/mcp"),
            None,
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(health.outcome, "unavailable");
    assert_eq!(health.reason, "mcp_unavailable");
    assert!(!health.connected);
    let call = orch
        .call_extension_mcp_tool(
            &ExtensionMcpCallRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
                tool_name: "report_lookup",
                arguments_json: "{}",
            },
            failing_http(8080, "/mcp"),
            None,
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(call.outcome, "unavailable");
    assert_eq!(call.reason, "mcp_unavailable");
    assert_eq!(
        label(orch.check_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
            },
            failing_http(8081, "/mcp"),
            None,
            &clock,
            &empty,
        )),
        "extension_mcp_transport"
    );
    assert_eq!(
        orch.list_extension_mcp_health_checks(ALPHA, "alpha-mcp", 8)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        orch.list_extension_mcp_calls(ALPHA, "alpha-mcp", 8)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn raw_constraints_update_triggers_and_foreign_keys_hold_on_new_tables() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "raw-constraints.sqlite");
    let empty = Redactor::empty();
    ready_worker(&mut orch, &clock);
    register_mcp_server(&mut orch, &clock);
    let missing = dir.path().join("missing-worker");
    let request = worker_request(
        ALPHA,
        "bin/run",
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        5,
        "approval-1",
    );
    orch.run_extension_worker(&request, dir.path(), &missing, None, None, &clock, &empty)
        .unwrap();
    let health_plan = orch
        .database_mut()
        .prepare_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
            },
            &clock,
            &empty,
        )
        .unwrap();
    orch.database_mut()
        .finish_extension_mcp_health(
            &health_plan,
            &ExtensionMcpHealthCompletion {
                outcome: "ok",
                reason: "ok",
                connected: true,
                tools_count: 1,
            },
            &clock,
            &empty,
        )
        .unwrap();
    let call_plan = orch
        .database_mut()
        .prepare_extension_mcp_call(
            &ExtensionMcpCallRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-mcp-1",
                context: ScopeContext::project(ALPHA),
                tool_name: "report_lookup",
                arguments_json: "{}",
            },
            &clock,
            &empty,
        )
        .unwrap();
    orch.database_mut()
        .finish_extension_mcp_call(
            &call_plan,
            &ExtensionMcpCallCompletion {
                outcome: "ok",
                reason: "ok",
                is_error: false,
                output_digest: &"b".repeat(64),
                output_size: 3,
            },
            &clock,
            &empty,
        )
        .unwrap();

    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    for (sql, trigger) in [
        (
            "UPDATE extension_worker_runs SET outcome = 'ok'",
            "extension_worker_runs_append_only",
        ),
        (
            "UPDATE extension_mcp_health_checks SET connected = 0",
            "extension_mcp_health_checks_append_only",
        ),
        (
            "UPDATE extension_mcp_calls SET outcome = 'ok'",
            "extension_mcp_calls_append_only",
        ),
    ] {
        let error = conn.execute_batch(sql).unwrap_err().to_string();
        assert!(error.contains(trigger), "{sql}: {error}");
    }
    let worker_insert = "INSERT INTO extension_worker_runs
        (project_id, install_seq, install_scope, extension_id, version, scope_kind, scope_id,
         entry_point_kind, entry_point_path, input_names_json, input_digest, env_names_json,
         credential_names_json, config_keys_json, timeout_seconds, outcome, reason,
         worker_started, worker_stopped, output_digest, output_size, actor, created_at)
        VALUES (?1, ?2, 'project', 'alpha-runner', '0.1.0', 'project', ?1, 'executable', 'bin/run',
                '[]', ?3, '[]', '[]', '[]', 5, ?4, 'ok', 1, 1, '', 0, 'owner', 1)";
    let check = conn
        .execute(
            worker_insert,
            rusqlite::params![ALPHA, 1, "c".repeat(64), "weird"],
        )
        .unwrap_err()
        .to_string();
    assert!(check.contains("CHECK"), "{check}");
    let fk = conn
        .execute(
            worker_insert,
            rusqlite::params![ALPHA, 9999, "c".repeat(64), "ok"],
        )
        .unwrap_err()
        .to_string();
    assert!(fk.contains("FOREIGN KEY"), "{fk}");
    let server_insert = "INSERT INTO extension_mcp_servers
        (project_id, install_seq, install_scope, extension_id, version, server_id,
         transport_kind, transport_ref, timeout_seconds, permission_digest, state,
         approval_ref, registered_by, created_at, updated_at)
        VALUES (?1, 2, 'project', 'alpha-mcp', '0.1.0', ?2, ?3, 'fixture-mcp',
                10, ?4, ?5, 'approval-1', 'owner', 1, 1)";
    for (server_id, kind, state, needle) in [
        ("beta-mcp", "stdio", "weird", "CHECK"),
        ("beta-mcp", "websocket", "registered", "CHECK"),
        ("gamma-mcp", "stdio", "registered", "CHECK"),
    ] {
        let result = conn.execute(
            server_insert,
            rusqlite::params![ALPHA, server_id, kind, "d".repeat(64), state],
        );
        if needle == "CHECK" && server_id == "gamma-mcp" {
            assert!(result.is_ok(), "valid distinct server insert");
            let duplicate = conn
                .execute(
                    server_insert,
                    rusqlite::params![ALPHA, "gamma-mcp", "stdio", "d".repeat(64), "registered"],
                )
                .unwrap_err()
                .to_string();
            assert!(duplicate.contains("UNIQUE"), "{duplicate}");
        } else {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("CHECK"), "{error}");
        }
    }
    let health_insert = "INSERT INTO extension_mcp_health_checks
        (server_seq, project_id, server_id, outcome, reason, connected, tools_count, checked_by, created_at)
        VALUES (?1, ?2, 'alpha-mcp', ?3, 'ok', 1, 1, 'owner', 1)";
    let health_check = conn
        .execute(health_insert, rusqlite::params![1, ALPHA, "weird"])
        .unwrap_err()
        .to_string();
    assert!(health_check.contains("CHECK"), "{health_check}");
    let health_fk = conn
        .execute(health_insert, rusqlite::params![9999, ALPHA, "ok"])
        .unwrap_err()
        .to_string();
    assert!(health_fk.contains("FOREIGN KEY"), "{health_fk}");
    let call_insert = "INSERT INTO extension_mcp_calls
        (server_seq, project_id, server_id, tool_name, arguments_digest, outcome, reason,
         is_error, output_digest, output_size, called_by, created_at)
        VALUES (?1, ?2, 'alpha-mcp', 'report_lookup', ?3, ?4, 'ok', 0, '', 0, 'owner', 1)";
    let call_check = conn
        .execute(
            call_insert,
            rusqlite::params![1, ALPHA, "e".repeat(64), "weird"],
        )
        .unwrap_err()
        .to_string();
    assert!(call_check.contains("CHECK"), "{call_check}");
    let call_fk = conn
        .execute(
            call_insert,
            rusqlite::params![9999, ALPHA, "e".repeat(64), "ok"],
        )
        .unwrap_err()
        .to_string();
    assert!(call_fk.contains("FOREIGN KEY"), "{call_fk}");
}

#[test]
fn empty_digest_with_nonzero_size_fails_revalidation() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "digest-size.sqlite");
    let empty = Redactor::empty();
    ready_worker(&mut orch, &clock);
    register_mcp_server(&mut orch, &clock);
    let conn = Connection::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO extension_worker_runs
            (project_id, install_seq, install_scope, extension_id, version, scope_kind, scope_id,
             entry_point_kind, entry_point_path, input_names_json, input_digest, env_names_json,
             credential_names_json, config_keys_json, timeout_seconds, outcome, reason,
             worker_started, worker_stopped, output_digest, output_size, actor, created_at)
         VALUES (?1, 1, 'project', 'alpha-runner', '0.1.0', 'project', ?1, 'executable', 'bin/run',
                 '[]', ?2, '[]', '[]', '[]', 5, 'ok', 'ok', 1, 1, '', 4, 'owner', 1)",
        rusqlite::params![ALPHA, "c".repeat(64)],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO extension_mcp_calls
            (server_seq, project_id, server_id, tool_name, arguments_digest, outcome, reason,
             is_error, output_digest, output_size, called_by, created_at)
         VALUES (1, ?1, 'alpha-mcp', 'report_lookup', ?2, 'ok', 'ok', 0, '', 4, 'owner', 1)",
        rusqlite::params![ALPHA, "d".repeat(64)],
    )
    .unwrap();
    drop(conn);
    assert_eq!(
        label(orch.list_extension_worker_runs(ALPHA, 8)),
        "extension_payload"
    );
    assert_eq!(
        label(orch.list_extension_mcp_calls(ALPHA, "alpha-mcp", 8)),
        "extension_payload"
    );
    let _ = empty;
}
