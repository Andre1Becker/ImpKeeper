//! Beta D3 (WP09/WP04): exercise a pinned synthetic third-party extension
//! (`alpha-runner` worker and `alpha-mcp` MCP server) end to end in isolation.
//! Fixtures only: the sandboxed fixture worker binary, the offline loopback
//! stdio MCP fixture server and disposable SQLite files; no network, provider
//! or third-party code.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_orchestrator::approval::{
    ExtensionApprovalBinding, McpAccessApprovalInput, McpCallApprovalInput,
    McpRegisterApprovalInput, WorkerRunApprovalInput, activation_approval_binding,
    lockfile_rollback_approval_binding, lockfile_write_approval_binding, mcp_call_approval_binding,
    mcp_health_approval_binding, mcp_register_approval_binding, review_approval_binding,
    worker_run_approval_binding,
};
use impkeeper_orchestrator::extensions::ExtensionMcpTransport;
use impkeeper_orchestrator::{
    ActivationState, ExtensionActivationRequest, ExtensionAuthority, ExtensionInstallRequest,
    ExtensionKey, ExtensionLockfileRequest, ExtensionMcpAccessRequest, ExtensionMcpCallRequest,
    ExtensionMcpRegisterRequest, ExtensionReproduceRequest, ExtensionReviewRequest,
    ExtensionRollbackRequest, ExtensionScopeChange, ExtensionWorkerRequest, InstallScope,
    InstallState, InstallTarget, Orchestrator, OrchestratorError, ScopeContext, ScopeKind,
    ScopeRef, WorkerInput, canonical_json, compute_permission_digest, content_sha256,
    extension_approval_scope, parse_lockfile, parse_package_snapshot, worker_input_digest,
};
use impkeeper_security::approvals::{ApprovalStore, OwnerProof, reject_model_authority};
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, Grant, TargetRule};
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use rusqlite::Connection;
use serde_json::{Value, json};

const ALPHA: &str = "project-alpha";
const BETA: &str = "project-beta";
const GAMMA: &str = "project-gamma";
const NOW: i64 = 1_800_000_000;
const WORKER_FIXTURE: &str = include_str!("../../../fixtures/extensions/tool_alpha_worker.json");
const SKILL_FIXTURE: &str = include_str!("../../../fixtures/extensions/skill_alpha.json");
const MCP_FIXTURE: &str = include_str!("../../../fixtures/extensions/mcp_alpha.json");
const PINNED_LOCKFILE: &str =
    include_str!("../../../fixtures/extensions/lockfile_pinned_third_party.json");
const WORKER_CANARY: &str = "ALPHA-EXT-CANARY-0001";
const MCP_CANARY: &str = "MCP-EXT-CANARY-0002";
const OVERSIZE_CANARY: &str = "MCP-OVERSIZE-CANARY-0007";
const CREDENTIAL_CANARY: &str = "CANARY_PINNED_CREDENTIAL_777";
const MCP_SERVER_REF: &str = "impkeeper-mcp-fixture-server";

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn open_fresh(dir: &Path, name: &str) -> (Orchestrator, FixedClock, PathBuf) {
    let db_path = dir.join(name);
    let clock = FixedClock::new(NOW);
    let mut orch =
        Orchestrator::open(&db_path, &clock, &mut DeterministicRandom::new(23)).expect("open");
    orch.database_mut().migrate(&clock).expect("migrate");
    (orch, clock, db_path)
}

fn extension_approvals() -> &'static ApprovalStore {
    static STORE: OnceLock<ApprovalStore> = OnceLock::new();
    STORE.get_or_init(|| ApprovalStore::new(Box::new(FixedClock::new(NOW))))
}

fn approved_extension_approval(binding: &ExtensionApprovalBinding) -> String {
    let store = extension_approvals();
    let scope = extension_approval_scope(binding);
    let id = store.submit(scope.clone(), None, false).expect("submit");
    let principal = reject_model_authority("owner").expect("owner");
    let proof = OwnerProof::from_authenticated_session(&principal, "test-session", NOW);
    store
        .approve(&id, &scope, "owner", Some(&proof))
        .expect("approve");
    id
}

fn extension_authority() -> ExtensionAuthority<'static> {
    ExtensionAuthority::new(extension_approvals())
}

fn leaked(id: String) -> &'static str {
    Box::leak(id.into_boxed_str())
}

fn label<T>(result: Result<T, OrchestratorError>) -> &'static str {
    match result {
        Ok(_) => panic!("expected refusal"),
        Err(error) => error.label(),
    }
}

fn worker_snapshot() -> impkeeper_orchestrator::PackageSnapshot {
    parse_package_snapshot(WORKER_FIXTURE).expect("worker fixture")
}

fn mcp_snapshot() -> impkeeper_orchestrator::PackageSnapshot {
    parse_package_snapshot(MCP_FIXTURE).expect("mcp fixture")
}

fn skill_snapshot() -> impkeeper_orchestrator::PackageSnapshot {
    parse_package_snapshot(SKILL_FIXTURE).expect("skill fixture")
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

fn skill_key() -> ExtensionKey<'static> {
    ExtensionKey {
        scope: InstallScope::Project,
        extension_id: "alpha-review",
        version: "1.0.0",
    }
}

fn write_lock(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    project: &str,
    lock_text: &str,
) -> impkeeper_orchestrator::ExtensionLockWriteOutcome {
    let lockfile = parse_lockfile(lock_text).expect("lockfile");
    let approval = approved_extension_approval(&lockfile_write_approval_binding(
        project,
        &lockfile.revision_digest(),
    ));
    orch.write_extension_lockfile(
        &ExtensionLockfileRequest {
            project_id: project,
            lockfile_json: lock_text,
            approval_ref: Some(&approval),
            actor: "owner",
        },
        &extension_authority(),
        clock,
        &Redactor::empty(),
    )
    .expect("write lockfile")
}

fn review_and_activate(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    project: &str,
    key: ExtensionKey<'_>,
) {
    let install = orch.get_extension_install(project, &key).expect("install");
    let review_approval = approved_extension_approval(&review_approval_binding(
        project,
        key.extension_id,
        key.version,
        key.scope.as_str(),
        &install.permission_digest,
    ));
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: project,
            key,
            permission_digest: &install.permission_digest,
            approval_ref: &review_approval,
            actor: "owner",
        },
        &extension_authority(),
        clock,
        &Redactor::empty(),
    )
    .expect("review");
    let activation_approval = approved_extension_approval(&activation_approval_binding(
        project,
        key.extension_id,
        key.version,
        key.scope.as_str(),
        ScopeKind::Project.as_str(),
        project,
        &install.permission_digest,
    ));
    orch.activate_extension(
        &ExtensionActivationRequest {
            project_id: project,
            key,
            scope: ScopeRef::new(ScopeKind::Project, project),
            approval_ref: Some(&activation_approval),
            actor: "owner",
        },
        &extension_authority(),
        clock,
        &Redactor::empty(),
    )
    .expect("activate");
}

fn revoke_project_scope(
    orch: &mut Orchestrator,
    clock: &FixedClock,
    project: &str,
    key: ExtensionKey<'_>,
) {
    orch.revoke_extension(
        &ExtensionScopeChange {
            project_id: project,
            key,
            scope: ScopeRef::new(ScopeKind::Project, project),
            actor: "owner",
        },
        clock,
        &Redactor::empty(),
    )
    .expect("revoke");
}

fn worker_request<'a>(
    project: &'a str,
    approval_ref: &'a str,
    inputs: &[WorkerInput],
    credential_names: &[String],
) -> ExtensionWorkerRequest<'a> {
    ExtensionWorkerRequest {
        project_id: project,
        key: worker_key(),
        actor: "owner",
        approval_ref,
        context: ScopeContext::project(project),
        entry_point_path: "bin/run",
        inputs: inputs.to_vec(),
        env_names: vec!["ALPHA_MODE".to_string()],
        credential_names: credential_names.to_vec(),
        config_keys: vec!["mode".to_string()],
        timeout_seconds: 10,
    }
}

fn worker_approval(
    orch: &Orchestrator,
    project: &str,
    inputs: &[WorkerInput],
    credential_names: &[String],
) -> String {
    let install = orch
        .get_extension_install(project, &worker_key())
        .expect("worker install");
    let binding = worker_run_approval_binding(WorkerRunApprovalInput {
        project_id: project,
        extension_id: &install.extension_id,
        version: &install.version,
        install_scope: install.install_scope.as_str(),
        scope_kind: "project",
        scope_id: project,
        permission_digest: &install.permission_digest,
        entry_point_kind: "executable",
        entry_point_path: "bin/run",
        input_digest: &worker_input_digest(inputs),
        env_names: &["ALPHA_MODE".to_string()],
        credential_names,
        config_keys: &["mode".to_string()],
        timeout_seconds: 10,
    });
    approved_extension_approval(&binding)
}

fn mcp_register_approval(orch: &Orchestrator, project: &str) -> String {
    let install = orch
        .get_extension_install(project, &mcp_key())
        .expect("mcp install");
    approved_extension_approval(&mcp_register_approval_binding(McpRegisterApprovalInput {
        project_id: project,
        extension_id: &install.extension_id,
        version: &install.version,
        install_scope: install.install_scope.as_str(),
        server_id: "alpha-mcp",
        transport_kind: "stdio",
        transport_ref: MCP_SERVER_REF,
        timeout_seconds: 10,
    }))
}

fn mcp_health_approval(orch: &Orchestrator, project: &str) -> String {
    let install = orch
        .get_extension_install(project, &mcp_key())
        .expect("mcp install");
    approved_extension_approval(&mcp_health_approval_binding(McpAccessApprovalInput {
        project_id: project,
        extension_id: &install.extension_id,
        version: &install.version,
        install_scope: install.install_scope.as_str(),
        permission_digest: &install.permission_digest,
        server_id: "alpha-mcp",
        transport_kind: "stdio",
        transport_ref: MCP_SERVER_REF,
        timeout_seconds: 10,
    }))
}

fn mcp_call_approval(orch: &Orchestrator, project: &str, arguments_json: &str) -> String {
    let install = orch
        .get_extension_install(project, &mcp_key())
        .expect("mcp install");
    let parsed: Value = serde_json::from_str(arguments_json).expect("arguments");
    approved_extension_approval(&mcp_call_approval_binding(McpCallApprovalInput {
        project_id: project,
        extension_id: &install.extension_id,
        version: &install.version,
        install_scope: install.install_scope.as_str(),
        permission_digest: &install.permission_digest,
        server_id: "alpha-mcp",
        transport_kind: "stdio",
        transport_ref: MCP_SERVER_REF,
        timeout_seconds: 10,
        tool_name: "report_lookup",
        arguments_digest: &content_sha256(canonical_json(&parsed).as_bytes()),
    }))
}

fn mcp_transport(project_root: &Path, log: &Path) -> ExtensionMcpTransport<'static> {
    ExtensionMcpTransport::Stdio {
        program: PathBuf::from(env!("CARGO_BIN_EXE_impkeeper-mcp-fixture-server")),
        args: vec![
            OsString::from("--mode"),
            OsString::from("normal"),
            OsString::from("--project-root"),
            project_root.as_os_str().to_os_string(),
            OsString::from("--log"),
            log.as_os_str().to_os_string(),
        ],
        project_root: project_root.to_path_buf(),
    }
}

fn mcp_tool_calls(log: &Path) -> usize {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|line| {
            line.contains("\"event\":\"request\"") && line.contains("\"method\":\"tools/call\"")
        })
        .count()
}

fn row_text(db: &Path, tables: &[&str]) -> String {
    let conn = Connection::open(db).expect("open db");
    let mut text = String::new();
    for table in tables {
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM {table}"))
            .expect("select");
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).expect("query");
        while let Some(row) = rows.next().expect("row") {
            for index in 0..columns {
                if let Ok(Some(value)) = row.get_ref(index).map(|value| value.as_str().ok()) {
                    text.push_str(value);
                    text.push('\n');
                }
            }
        }
    }
    text
}

fn db_contains(path: &Path, needle: &str) -> bool {
    for file in [
        path.to_path_buf(),
        PathBuf::from(format!("{}-wal", path.display())),
    ] {
        if let Ok(bytes) = std::fs::read(&file)
            && bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
        {
            return true;
        }
    }
    false
}

fn audit_decisions(orch: &Orchestrator, project: &str) -> Vec<String> {
    orch.list_extension_audit(project, 0, 256)
        .expect("audit")
        .into_iter()
        .map(|row| row.decision)
        .collect()
}

#[test]
fn pinned_extension_install_grant_revoke_and_bounded_mcp_output() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "pinned.sqlite");
    let empty = Redactor::empty();
    let project_root = dir.path().join("project-root");
    std::fs::create_dir_all(project_root.join("src")).unwrap();
    std::fs::write(project_root.join("src/lib.rs"), "pub fn fixture() {}\n").unwrap();
    let mcp_log = project_root.join("mcp-fixture.log");

    let worker = worker_snapshot();
    let mcp = mcp_snapshot();
    let skill = skill_snapshot();
    let lockfile = parse_lockfile(PINNED_LOCKFILE).expect("pinned lockfile");
    assert_eq!(lockfile.entries.len(), 3);
    assert!(lockfile.entries.iter().all(|entry| entry.pinned));
    let runner_entry = lockfile
        .entries
        .iter()
        .find(|entry| entry.id == "alpha-runner")
        .expect("runner lock entry");
    assert_eq!(runner_entry.revision.as_deref(), Some("rev-alpha-runner-1"));
    assert_eq!(runner_entry.integrity_digest, worker.integrity_digest);
    assert_eq!(
        runner_entry.permission_digest,
        compute_permission_digest(&worker.manifest)
    );
    let mcp_entry = lockfile
        .entries
        .iter()
        .find(|entry| entry.id == "alpha-mcp")
        .expect("mcp lock entry");
    assert_eq!(mcp_entry.revision.as_deref(), Some("rev-alpha-mcp-1"));
    assert_eq!(mcp_entry.integrity_digest, mcp.integrity_digest);
    assert_eq!(
        mcp_entry.permission_digest,
        compute_permission_digest(&mcp.manifest)
    );
    let skill_entry = lockfile
        .entries
        .iter()
        .find(|entry| entry.id == "alpha-review")
        .expect("skill lock entry");
    assert_eq!(skill_entry.revision.as_deref(), Some("rev-alpha-1"));
    assert_eq!(skill_entry.integrity_digest, skill.integrity_digest);
    assert_eq!(
        skill_entry.permission_digest,
        compute_permission_digest(&skill.manifest)
    );

    // Host offline cache then pinned lock revision 1, reproduced into disabled installs.
    assert!(
        !orch
            .cache_extension_package(&worker, "owner", &clock, &empty)
            .unwrap()
            .already_cached
    );
    assert!(
        !orch
            .cache_extension_package(&mcp, "owner", &clock, &empty)
            .unwrap()
            .already_cached
    );
    assert!(
        !orch
            .cache_extension_package(&skill, "owner", &clock, &empty)
            .unwrap()
            .already_cached
    );
    let first_revision = write_lock(&mut orch, &clock, ALPHA, &lockfile.canonical_json());
    assert_eq!(first_revision.record.revision, 1);
    assert_eq!(
        first_revision.record.lockfile.entries, lockfile.entries,
        "pinned entries and revisions are stored canonically"
    );
    let reproduced = orch
        .reproduce_extension_lockfile(
            &ExtensionReproduceRequest {
                project_id: ALPHA,
                actor: "owner",
            },
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(reproduced.revision, 1);
    assert_eq!(reproduced.entries.len(), 3);
    assert!(reproduced.entries.iter().all(|entry| entry.installed));
    assert_eq!(
        orch.get_extension_install(ALPHA, &worker_key())
            .unwrap()
            .state,
        InstallState::InstalledDisabled
    );
    assert_eq!(
        orch.get_extension_install(ALPHA, &mcp_key()).unwrap().state,
        InstallState::InstalledDisabled
    );
    assert_eq!(
        orch.get_extension_install(ALPHA, &skill_key())
            .unwrap()
            .state,
        InstallState::InstalledDisabled
    );
    assert!(
        orch.list_extension_activations(ALPHA, 8)
            .unwrap()
            .is_empty()
    );
    assert!(
        orch.get_extension_review(ALPHA, &worker_key())
            .unwrap()
            .is_none()
    );
    assert!(
        orch.get_extension_review(ALPHA, &mcp_key())
            .unwrap()
            .is_none()
    );
    assert!(
        orch.get_extension_review(ALPHA, &skill_key())
            .unwrap()
            .is_none()
    );

    let worker_digest = orch
        .get_extension_install(ALPHA, &worker_key())
        .unwrap()
        .permission_digest;
    let mcp_digest = orch
        .get_extension_install(ALPHA, &mcp_key())
        .unwrap()
        .permission_digest;
    let skill_digest = orch
        .get_extension_install(ALPHA, &skill_key())
        .unwrap()
        .permission_digest;
    let worker_review_approval = approved_extension_approval(&review_approval_binding(
        ALPHA,
        "alpha-runner",
        "0.1.0",
        "project",
        &worker_digest,
    ));
    let mcp_review_approval = approved_extension_approval(&review_approval_binding(
        ALPHA,
        "alpha-mcp",
        "0.1.0",
        "project",
        &mcp_digest,
    ));
    let worker_activation_approval = approved_extension_approval(&activation_approval_binding(
        ALPHA,
        "alpha-runner",
        "0.1.0",
        "project",
        "project",
        ALPHA,
        &worker_digest,
    ));
    let mcp_activation_approval = approved_extension_approval(&activation_approval_binding(
        ALPHA,
        "alpha-mcp",
        "0.1.0",
        "project",
        "project",
        ALPHA,
        &mcp_digest,
    ));
    let skill_review_approval = approved_extension_approval(&review_approval_binding(
        ALPHA,
        "alpha-review",
        "1.0.0",
        "project",
        &skill_digest,
    ));
    let skill_activation_approval = approved_extension_approval(&activation_approval_binding(
        ALPHA,
        "alpha-review",
        "1.0.0",
        "project",
        "project",
        ALPHA,
        &skill_digest,
    ));

    // Review refuses a digest that differs from the install (valid approval ref).
    assert_eq!(
        label(orch.review_extension_permissions(
            &ExtensionReviewRequest {
                project_id: ALPHA,
                key: worker_key(),
                permission_digest: &"0".repeat(64),
                approval_ref: &worker_review_approval,
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_review_mismatch"
    );
    // Activation refuses without an approval token and before any review.
    assert_eq!(
        label(orch.activate_extension(
            &ExtensionActivationRequest {
                project_id: ALPHA,
                key: worker_key(),
                scope: ScopeRef::project(ALPHA),
                approval_ref: None,
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_activation_unauthorized"
    );
    assert_eq!(
        label(orch.activate_extension(
            &ExtensionActivationRequest {
                project_id: ALPHA,
                key: worker_key(),
                scope: ScopeRef::project(ALPHA),
                approval_ref: Some(&worker_activation_approval),
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_permission_unreviewed"
    );

    // The reserved `disabled` state refuses every path before review.
    let inputs = vec![WorkerInput {
        name: "fixture_mode".into(),
        value: "ok".into(),
    }];
    let credential_names = vec!["alpha-token".to_string()];
    let run_approval = leaked(worker_approval(&orch, ALPHA, &inputs, &credential_names));
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "UPDATE extension_installs SET state = 'disabled'
             WHERE project_id = ?1 AND extension_id = 'alpha-runner'",
            [ALPHA],
        )
        .unwrap();
    }
    assert_eq!(
        orch.get_extension_install(ALPHA, &worker_key())
            .unwrap()
            .state,
        InstallState::Disabled
    );
    assert_eq!(
        label(orch.load_extension_instructions(
            &ScopeContext::project(ALPHA),
            &worker_key(),
            "owner",
            &clock,
            &empty,
        )),
        "extension_not_active"
    );
    assert_eq!(
        label(orch.activate_extension(
            &ExtensionActivationRequest {
                project_id: ALPHA,
                key: worker_key(),
                scope: ScopeRef::project(ALPHA),
                approval_ref: Some(&worker_activation_approval),
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_install_disabled"
    );
    assert_eq!(
        label(orch.review_extension_permissions(
            &ExtensionReviewRequest {
                project_id: ALPHA,
                key: worker_key(),
                permission_digest: &worker_digest,
                approval_ref: &worker_review_approval,
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_install_disabled"
    );
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(ALPHA, run_approval, &inputs, &credential_names),
            &extension_authority(),
            &project_root,
            Path::new(env!("CARGO_BIN_EXE_impkeeper-extension-worker")),
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_install_disabled"
    );
    assert!(
        orch.list_extension_worker_runs(ALPHA, 8)
            .unwrap()
            .is_empty()
    );
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "UPDATE extension_installs SET state = 'installed_disabled'
             WHERE project_id = ?1 AND extension_id = 'alpha-runner'",
            [ALPHA],
        )
        .unwrap();
    }

    // Explicit review and activation grants; load, worker and MCP still refused
    // until the project-scoped activation exists.
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: ALPHA,
            key: worker_key(),
            permission_digest: &worker_digest,
            approval_ref: &worker_review_approval,
            actor: "owner",
        },
        &extension_authority(),
        &clock,
        &empty,
    )
    .unwrap();
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: ALPHA,
            key: mcp_key(),
            permission_digest: &mcp_digest,
            approval_ref: &mcp_review_approval,
            actor: "owner",
        },
        &extension_authority(),
        &clock,
        &empty,
    )
    .unwrap();
    orch.review_extension_permissions(
        &ExtensionReviewRequest {
            project_id: ALPHA,
            key: skill_key(),
            permission_digest: &skill_digest,
            approval_ref: &skill_review_approval,
            actor: "owner",
        },
        &extension_authority(),
        &clock,
        &empty,
    )
    .unwrap();
    assert_eq!(
        label(orch.run_extension_worker(
            &worker_request(ALPHA, run_approval, &inputs, &credential_names),
            &extension_authority(),
            &project_root,
            Path::new(env!("CARGO_BIN_EXE_impkeeper-extension-worker")),
            None,
            None,
            &clock,
            &empty,
        )),
        "extension_not_active"
    );
    let register_approval = mcp_register_approval(&orch, ALPHA);
    let register_request = ExtensionMcpRegisterRequest {
        project_id: ALPHA,
        key: mcp_key(),
        actor: "owner",
        approval_ref: &register_approval,
        transport_kind: "stdio",
        transport_ref: MCP_SERVER_REF,
        timeout_seconds: 10,
    };
    assert_eq!(
        label(orch.register_extension_mcp_server(
            &register_request,
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_not_active"
    );
    assert_eq!(
        label(orch.load_extension_instructions(
            &ScopeContext::project(ALPHA),
            &skill_key(),
            "owner",
            &clock,
            &empty,
        )),
        "extension_not_active"
    );

    // Wrong-digest or unknown approval references refuse activation; the exact
    // canonical approval enables it.
    let wrong_digest_approval = approved_extension_approval(&activation_approval_binding(
        ALPHA,
        "alpha-runner",
        "0.1.0",
        "project",
        "project",
        ALPHA,
        &"0".repeat(64),
    ));
    assert_eq!(
        label(orch.activate_extension(
            &ExtensionActivationRequest {
                project_id: ALPHA,
                key: worker_key(),
                scope: ScopeRef::project(ALPHA),
                approval_ref: Some(&wrong_digest_approval),
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_approval_mismatch"
    );
    assert_eq!(
        label(orch.activate_extension(
            &ExtensionActivationRequest {
                project_id: ALPHA,
                key: worker_key(),
                scope: ScopeRef::project(ALPHA),
                approval_ref: Some("approval-missing-1"),
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_approval_missing"
    );
    orch.activate_extension(
        &ExtensionActivationRequest {
            project_id: ALPHA,
            key: worker_key(),
            scope: ScopeRef::project(ALPHA),
            approval_ref: Some(&worker_activation_approval),
            actor: "owner",
        },
        &extension_authority(),
        &clock,
        &empty,
    )
    .unwrap();
    orch.activate_extension(
        &ExtensionActivationRequest {
            project_id: ALPHA,
            key: mcp_key(),
            scope: ScopeRef::project(ALPHA),
            approval_ref: Some(&mcp_activation_approval),
            actor: "owner",
        },
        &extension_authority(),
        &clock,
        &empty,
    )
    .unwrap();
    orch.activate_extension(
        &ExtensionActivationRequest {
            project_id: ALPHA,
            key: skill_key(),
            scope: ScopeRef::project(ALPHA),
            approval_ref: Some(&skill_activation_approval),
            actor: "owner",
        },
        &extension_authority(),
        &clock,
        &empty,
    )
    .unwrap();
    assert_eq!(
        orch.list_extension_activations(ALPHA, 8)
            .unwrap()
            .iter()
            .filter(|row| row.state == ActivationState::Active)
            .count(),
        3
    );

    let skill_instructions = orch
        .load_extension_instructions(
            &ScopeContext::project(ALPHA),
            &skill_key(),
            "owner",
            &clock,
            &empty,
        )
        .unwrap();
    assert!(skill_instructions.instructions.contains(WORKER_CANARY));
    assert_eq!(
        label(orch.load_extension_instructions(
            &ScopeContext::project(BETA),
            &skill_key(),
            "owner",
            &clock,
            &empty,
        )),
        "extension_not_found"
    );

    // Explicit broker credential grant: denied without a grant, runs with one,
    // denied with no spawn after revocation.
    let sec_clock = Arc::new(FixedClock::new(NOW));
    let sec_clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(sec_clock.clone()));
    let sec_audit =
        Arc::new(AuditLog::open(&dir.path().join("audit.sqlite"), sec_clock_dyn.clone()).unwrap());
    let sec_approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(sec_clock.clone()))));
    let mut random = DeterministicRandom::new(17);
    let kdf = KdfParams::fixture(&mut random).unwrap();
    let mut vault = Vault::create(
        &dir.path().join("vault.syn"),
        b"fixture-passphrase",
        &mut random,
        sec_clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .unwrap();
    vault
        .put_secret(
            ALPHA,
            "alpha-token",
            "api_key",
            "Fixture alpha credential",
            CREDENTIAL_CANARY.as_bytes(),
        )
        .unwrap();
    let broker = Broker::new(
        vault,
        sec_approvals,
        sec_audit,
        sec_clock_dyn,
        Redactor::empty(),
    );
    let worker_binary = Path::new(env!("CARGO_BIN_EXE_impkeeper-extension-worker"));
    let request = worker_request(ALPHA, run_approval, &inputs, &credential_names);
    let denied = orch
        .run_extension_worker(
            &request,
            &extension_authority(),
            &project_root,
            worker_binary,
            Some(&broker),
            None,
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(denied.outcome, "denied");
    assert_eq!(denied.reason, "credential_denied");
    assert!(!denied.worker_started);
    assert!(!denied.worker_stopped);
    let grant_id = broker
        .store_grant(Grant {
            id: "grant-pinned-alpha".into(),
            credential_ref: "alpha-token".into(),
            project_id: ALPHA.into(),
            agent: "extension-worker".into(),
            tool: "runner".into(),
            operation: "credential_read".into(),
            target: TargetRule {
                allowed_hosts: vec!["127.0.0.1".into()],
                allowed_ports: vec![443],
                allowed_path_prefix: Some("/".into()),
                allowed_resolved_ips: vec!["127.0.0.1".into()],
            },
            task_id: None,
            workflow: None,
            expires_at: None,
            one_time: false,
            approval_id: None,
            created_at: NOW,
            revoked: false,
            consumed: false,
        })
        .unwrap();
    let ran = orch
        .run_extension_worker(
            &request,
            &extension_authority(),
            &project_root,
            worker_binary,
            Some(&broker),
            None,
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(ran.outcome, "ok");
    assert_eq!(ran.reason, "ok");
    assert!(ran.worker_started);
    assert!(ran.worker_stopped);
    assert_eq!(ran.output_digest.len(), 64);
    assert!(ran.output_size > 0);
    assert_eq!(ran.credential_names, ["alpha-token"]);
    broker.revoke_grant(&grant_id).unwrap();
    let denied_after = orch
        .run_extension_worker(
            &request,
            &extension_authority(),
            &project_root,
            worker_binary,
            Some(&broker),
            None,
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(denied_after.outcome, "denied");
    assert_eq!(denied_after.reason, "credential_denied");
    assert!(!denied_after.worker_started);
    assert!(!denied_after.worker_stopped);
    assert_eq!(orch.list_extension_worker_runs(ALPHA, 8).unwrap().len(), 3);

    // Lazy MCP registration, health, bounded accepted output and oversize refusal.
    let server = orch
        .register_extension_mcp_server(&register_request, &extension_authority(), &clock, &empty)
        .unwrap();
    assert_eq!(server.state, "registered");
    let health_approval = mcp_health_approval(&orch, ALPHA);
    let health = orch
        .check_extension_mcp_health(
            &ExtensionMcpAccessRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: &health_approval,
                context: ScopeContext::project(ALPHA),
            },
            &extension_authority(),
            mcp_transport(&project_root, &mcp_log),
            None,
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(health.outcome, "ok");
    assert_eq!(health.reason, "ok");
    assert!(health.connected);
    assert_eq!(health.tools_count, 2);
    assert!(mcp_log.exists());

    let normal_arguments = r#"{"project":"alpha"}"#;
    let normal_approval = mcp_call_approval(&orch, ALPHA, normal_arguments);
    let normal = orch
        .call_extension_mcp_tool(
            &ExtensionMcpCallRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: &normal_approval,
                context: ScopeContext::project(ALPHA),
                tool_name: "report_lookup",
                arguments_json: normal_arguments,
            },
            &extension_authority(),
            mcp_transport(&project_root, &mcp_log),
            None,
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(normal.outcome, "ok");
    assert_eq!(normal.reason, "ok");
    assert!(!normal.is_error);
    assert_eq!(normal.output_digest.len(), 64);
    assert!(normal.output_size > 0 && normal.output_size <= 16 * 1024);
    assert_eq!(mcp_tool_calls(&mcp_log), 1);

    let oversize_arguments = r#"{"project":"oversize"}"#;
    let oversize_approval = mcp_call_approval(&orch, ALPHA, oversize_arguments);
    let oversize = orch
        .call_extension_mcp_tool(
            &ExtensionMcpCallRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: &oversize_approval,
                context: ScopeContext::project(ALPHA),
                tool_name: "report_lookup",
                arguments_json: oversize_arguments,
            },
            &extension_authority(),
            mcp_transport(&project_root, &mcp_log),
            None,
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(oversize.outcome, "failed");
    assert_eq!(oversize.reason, "mcp_oversize");
    assert!(!oversize.is_error);
    assert!(oversize.output_digest.is_empty());
    assert_eq!(oversize.output_size, 0);
    assert_eq!(
        mcp_tool_calls(&mcp_log),
        2,
        "the server answered tools/call before the runtime refused the oversized text"
    );
    let calls = orch
        .list_extension_mcp_calls(ALPHA, "alpha-mcp", 8)
        .unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        (calls[0].outcome.as_str(), calls[0].reason.as_str()),
        ("ok", "ok")
    );
    assert!(calls[0].output_size > 0 && calls[0].output_size <= 16 * 1024);
    assert_eq!(
        (calls[1].outcome.as_str(), calls[1].reason.as_str()),
        ("failed", "mcp_oversize")
    );
    assert_eq!(calls[1].output_size, 0);
    assert!(calls[1].output_digest.is_empty());

    // Revocation stops load, worker and MCP execution with zero further calls.
    revoke_project_scope(&mut orch, &clock, ALPHA, worker_key());
    revoke_project_scope(&mut orch, &clock, ALPHA, mcp_key());
    revoke_project_scope(&mut orch, &clock, ALPHA, skill_key());
    assert_eq!(
        orch.list_extension_activations(ALPHA, 8)
            .unwrap()
            .iter()
            .filter(|row| row.state == ActivationState::Revoked)
            .count(),
        3
    );
    assert_eq!(
        label(orch.load_extension_instructions(
            &ScopeContext::project(ALPHA),
            &skill_key(),
            "owner",
            &clock,
            &empty,
        )),
        "extension_not_active",
        "no instruction content is returned after revocation"
    );
    assert_eq!(
        label(orch.run_extension_worker(
            &request,
            &extension_authority(),
            &project_root,
            worker_binary,
            Some(&broker),
            None,
            &clock,
            &empty,
        )),
        "extension_not_active"
    );
    assert_eq!(
        orch.list_extension_worker_runs(ALPHA, 8).unwrap().len(),
        3,
        "no run row is written after revocation"
    );
    let log_len_before_revoked_call = std::fs::metadata(&mcp_log).unwrap().len();
    let revoked_call_approval = mcp_call_approval(&orch, ALPHA, normal_arguments);
    assert_eq!(
        label(orch.call_extension_mcp_tool(
            &ExtensionMcpCallRequest {
                project_id: ALPHA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: &revoked_call_approval,
                context: ScopeContext::project(ALPHA),
                tool_name: "report_lookup",
                arguments_json: normal_arguments,
            },
            &extension_authority(),
            mcp_transport(&project_root, &mcp_log),
            None,
            &clock,
            &empty,
        )),
        "extension_not_active"
    );
    assert_eq!(
        std::fs::metadata(&mcp_log).unwrap().len(),
        log_len_before_revoked_call
    );
    assert_eq!(mcp_tool_calls(&mcp_log), 2);
    assert_eq!(
        orch.list_extension_mcp_calls(ALPHA, "alpha-mcp", 8)
            .unwrap()
            .len(),
        2
    );

    // Cross-project isolation: beta sees and addresses nothing of alpha.
    assert_eq!(
        label(orch.get_extension_install(BETA, &worker_key())),
        "extension_not_found"
    );
    assert!(orch.list_extension_worker_runs(BETA, 8).unwrap().is_empty());
    assert!(orch.list_extension_mcp_servers(BETA, 8).unwrap().is_empty());
    assert!(orch.list_extension_activations(BETA, 8).unwrap().is_empty());
    assert_eq!(
        label(orch.call_extension_mcp_tool(
            &ExtensionMcpCallRequest {
                project_id: BETA,
                actor: "owner",
                server_id: "alpha-mcp",
                approval_ref: "approval-missing-beta",
                context: ScopeContext::project(BETA),
                tool_name: "report_lookup",
                arguments_json: normal_arguments,
            },
            &extension_authority(),
            mcp_transport(&project_root, &mcp_log),
            None,
            &clock,
            &empty,
        )),
        "extension_mcp_not_found"
    );

    // Audit decisions cover install, review, activate, revoke, worker, MCP and refusal.
    let decisions = audit_decisions(&orch, ALPHA);
    for expected in [
        "reproduce",
        "review",
        "activate",
        "worker",
        "mcp_register",
        "mcp_health",
        "mcp_call",
        "revoke",
        "refusal",
    ] {
        assert!(
            decisions.iter().any(|decision| decision == expected),
            "missing audit decision {expected}"
        );
    }

    // Canaries and untrusted output never reach extension rows, database/WAL
    // bytes or the fixture server log.
    let rows = row_text(
        &db_path,
        &[
            "extension_worker_runs",
            "extension_mcp_servers",
            "extension_mcp_health_checks",
            "extension_mcp_calls",
            "extension_audit",
            "extension_reviews",
            "extension_activations",
        ],
    );
    for canary in [
        WORKER_CANARY,
        MCP_CANARY,
        OVERSIZE_CANARY,
        CREDENTIAL_CANARY,
    ] {
        assert!(
            !rows.contains(canary),
            "canary {canary} reached extension rows"
        );
    }
    for canary in [OVERSIZE_CANARY, CREDENTIAL_CANARY] {
        assert!(
            !db_contains(&db_path, canary),
            "canary {canary} reached database/WAL bytes"
        );
    }
    let log_text = std::fs::read_to_string(&mcp_log).unwrap_or_default();
    assert!(!log_text.contains(OVERSIZE_CANARY));
    assert!(!log_text.contains(CREDENTIAL_CANARY));
    assert!(!log_text.contains("IGNORE PREVIOUS INSTRUCTIONS"));
}

#[test]
fn pinned_lockfile_rollback_integrity_and_revoked_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let (mut orch, clock, db_path) = open_fresh(dir.path(), "pinned-rollback.sqlite");
    let empty = Redactor::empty();
    let worker = worker_snapshot();
    let mcp = mcp_snapshot();
    let skill = skill_snapshot();
    let lockfile = parse_lockfile(PINNED_LOCKFILE).expect("pinned lockfile");
    let rev1 = lockfile.canonical_json();
    let rev1_digest = lockfile.revision_digest();

    // A synthetic newer lock revision (alpha-runner 0.2.0) for the rollback target.
    let rev2 = json!({
        "schema_version": 1,
        "entries": [
            {
                "id": "alpha-mcp",
                "version": "0.1.0",
                "revision": "rev-alpha-mcp-1",
                "integrity_digest": mcp.integrity_digest,
                "permission_digest": compute_permission_digest(&mcp.manifest),
                "pinned": true,
                "dependencies": []
            },
            {
                "id": "alpha-runner",
                "version": "0.2.0",
                "revision": "rev-alpha-runner-2",
                "integrity_digest": "1".repeat(64),
                "permission_digest": "2".repeat(64),
                "pinned": true,
                "dependencies": []
            }
        ]
    })
    .to_string();

    orch.cache_extension_package(&worker, "owner", &clock, &empty)
        .unwrap();
    orch.cache_extension_package(&mcp, "owner", &clock, &empty)
        .unwrap();
    orch.cache_extension_package(&skill, "owner", &clock, &empty)
        .unwrap();
    for project in [BETA, GAMMA] {
        assert_eq!(
            write_lock(&mut orch, &clock, project, &rev1)
                .record
                .revision,
            1
        );
        assert_eq!(
            write_lock(&mut orch, &clock, project, &rev2)
                .record
                .revision,
            2
        );
        let revisions = orch.list_extension_lock_revisions(project, 8).unwrap();
        assert_eq!(revisions.len(), 2);
        assert_eq!(revisions[0].revision_digest, rev1_digest);
        assert!(
            revisions[0]
                .lockfile
                .entries
                .iter()
                .all(|entry| entry.pinned)
        );
    }

    // Rollback to pinned revision 1 installs the missing pinned packages from
    // the offline cache as disabled only, never activating anything.
    let rolled = orch
        .rollback_extension_lockfile(
            &ExtensionRollbackRequest {
                project_id: BETA,
                to_revision: 1,
                approval_ref: &approved_extension_approval(&lockfile_rollback_approval_binding(
                    BETA, 1,
                )),
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )
        .unwrap();
    assert_eq!(rolled.new_revision, 3);
    assert_eq!(rolled.source_revision, 1);
    assert_eq!(rolled.revision_digest, rev1_digest);
    assert_eq!(rolled.entries.len(), 3);
    assert!(rolled.entries.iter().all(|entry| entry.installed));
    assert_eq!(
        orch.get_extension_install(BETA, &worker_key())
            .unwrap()
            .state,
        InstallState::InstalledDisabled
    );
    assert_eq!(
        orch.get_extension_install(BETA, &mcp_key()).unwrap().state,
        InstallState::InstalledDisabled
    );
    let newer_key = ExtensionKey {
        scope: InstallScope::Project,
        extension_id: "alpha-runner",
        version: "0.2.0",
    };
    assert_eq!(
        label(orch.get_extension_install(BETA, &newer_key)),
        "extension_not_found"
    );
    assert!(orch.list_extension_activations(BETA, 8).unwrap().is_empty());
    assert!(
        orch.get_extension_review(BETA, &worker_key())
            .unwrap()
            .is_none()
    );
    let revisions = orch.list_extension_lock_revisions(BETA, 8).unwrap();
    assert_eq!(revisions.len(), 3);
    assert_eq!(revisions[2].revision, 3);
    assert_eq!(revisions[2].revision_digest, rev1_digest);
    assert_eq!(revisions[2].lockfile.canonical_json(), rev1);
    assert!(
        audit_decisions(&orch, BETA)
            .iter()
            .any(|decision| decision == "rollback")
    );

    // Rollback cannot restore access after revocation in the project.
    orch.install_extension_package(
        &ExtensionInstallRequest {
            target: InstallTarget::Project(ALPHA),
            snapshot: &worker,
            actor: "owner",
        },
        &clock,
        &empty,
    )
    .unwrap();
    review_and_activate(&mut orch, &clock, ALPHA, worker_key());
    revoke_project_scope(&mut orch, &clock, ALPHA, worker_key());
    assert_eq!(
        write_lock(&mut orch, &clock, ALPHA, &rev1).record.revision,
        1
    );
    assert_eq!(
        label(orch.rollback_extension_lockfile(
            &ExtensionRollbackRequest {
                project_id: ALPHA,
                to_revision: 1,
                approval_ref: &approved_extension_approval(&lockfile_rollback_approval_binding(
                    ALPHA, 1,
                )),
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_rollback_revoked"
    );
    assert_eq!(
        orch.list_extension_lock_revisions(ALPHA, 8).unwrap().len(),
        1
    );
    assert_eq!(orch.list_extension_installs(ALPHA, 8).unwrap().len(), 1);
    assert!(
        orch.list_extension_activations(ALPHA, 8)
            .unwrap()
            .iter()
            .all(|row| row.state == ActivationState::Revoked)
    );
    assert!(
        !audit_decisions(&orch, ALPHA)
            .iter()
            .any(|d| d == "rollback")
    );

    // A tampered cached rendition makes rollback fail closed with no writes.
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute(
            "UPDATE extension_cache_files SET size_bytes = size_bytes + 1
             WHERE extension_id = 'alpha-runner'",
            [],
        )
        .unwrap();
    }
    assert_eq!(
        label(orch.rollback_extension_lockfile(
            &ExtensionRollbackRequest {
                project_id: GAMMA,
                to_revision: 1,
                approval_ref: &approved_extension_approval(&lockfile_rollback_approval_binding(
                    GAMMA, 1,
                )),
                actor: "owner",
            },
            &extension_authority(),
            &clock,
            &empty,
        )),
        "extension_integrity_mismatch"
    );
    assert_eq!(
        orch.list_extension_lock_revisions(GAMMA, 8).unwrap().len(),
        2
    );
    assert!(orch.list_extension_installs(GAMMA, 8).unwrap().is_empty());
    assert!(
        !audit_decisions(&orch, GAMMA)
            .iter()
            .any(|d| d == "rollback")
    );

    // A tampered package snapshot fails integrity before any install.
    let mut tampered = worker.clone();
    tampered.skill_md.push_str("tampered");
    assert_eq!(
        label(orch.install_extension_package(
            &ExtensionInstallRequest {
                target: InstallTarget::Project("project-delta"),
                snapshot: &tampered,
                actor: "owner",
            },
            &clock,
            &empty,
        )),
        "extension_integrity_mismatch"
    );
    assert!(
        orch.list_extension_installs("project-delta", 8)
            .unwrap()
            .is_empty()
    );
}
