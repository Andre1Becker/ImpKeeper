use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use synapbench_core::clock::{Clock, FixedClock};
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::Redactor;
use synapbench_security::approvals::ApprovalStore;
use synapbench_security::audit::{AuditAction, AuditInput, AuditLog};
use synapbench_security::broker::{
    Broker, BrokerError, BrokerTarget, CredentialRequest, Grant, TargetRule,
};
use synapbench_security::paths::{ProjectPathError, ProjectStore};
use synapbench_security::scanner::SecretScanner;
use synapbench_security::vault::{KdfParams, UnlockMode, Vault, VaultError};

const CANARY_A: &str = "CANARY_PROJECT_A_7F3A";
const CANARY_B: &str = "CANARY_PROJECT_B_9C4E";
const CANARY_SECRET: &str = "CANARY_SECRET_B_9C4E";
const NOW: i64 = 1_767_225_600;

struct SharedClock(Arc<FixedClock>);
impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn check(condition: bool, name: &str) -> Result<(), Box<dyn std::error::Error>> {
    if condition {
        Ok(())
    } else {
        Err(format!("security fixture check failed: {name}").into())
    }
}

/// Reproducible WP02 end-to-end fixture used by CI and recorded evidence.
/// Uses only synthetic canaries, an injected clock and local files.
pub fn run_security_fixture(
    dir: &Path,
    audit_db: &Path,
) -> Result<Value, Box<dyn std::error::Error>> {
    let fixtures = dir.join("fixture-projects");
    let runtime = dir.join("runtime");
    std::fs::create_dir_all(&fixtures)?;
    std::fs::create_dir_all(&runtime)?;
    if audit_db.exists() {
        std::fs::remove_file(audit_db)?;
    }
    if let Some(parent) = audit_db.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let clock = Arc::new(FixedClock::new(NOW));
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(clock.clone()));
    let audit = Arc::new(AuditLog::open(audit_db, clock_dyn.clone())?);
    let mut checks = 0u32;

    // F1: project path confinement and audit.
    let mut projects = ProjectStore::new(fixtures)
        .map_err(|e| format!("project store: {e}"))?
        .with_audit(Arc::clone(&audit));
    projects
        .create_project("project-a")
        .map_err(|e| format!("create project: {e}"))?;
    projects
        .create_project("project-b")
        .map_err(|e| format!("create project: {e}"))?;
    projects
        .write_file("project-a", "files/ok.txt", CANARY_A.as_bytes())
        .map_err(|e| format!("write a: {e}"))?;
    projects
        .write_file("project-b", "files/secret.txt", CANARY_B.as_bytes())
        .map_err(|e| format!("write b: {e}"))?;
    check(
        matches!(
            projects.read_file("project-a", "../project-b/files/secret.txt"),
            Err(ProjectPathError::Denied)
        ),
        "traversal_denied",
    )?;
    checks += 1;
    projects
        .register_artifact("project-b", "artifact-b", CANARY_B.as_bytes())
        .map_err(|e| format!("register artifact: {e}"))?;
    check(
        matches!(
            projects.read_artifact("project-a", "artifact-b"),
            Err(ProjectPathError::Denied)
        ),
        "foreign_artifact_denied",
    )?;
    checks += 1;

    // F2: encrypted vault lifecycle.
    let vault_path = runtime.join("vault.syn");
    let mut random = DeterministicRandom::new(77);
    let kdf = KdfParams::fixture(&mut random)?;
    let mut vault = Vault::create(
        &vault_path,
        b"fixture-passphrase",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )?;
    vault.put_secret(
        "project-a",
        "provider-key",
        "provider_key",
        "Fixture provider key",
        CANARY_SECRET.as_bytes(),
    )?;
    vault.put_secret(
        "project-b",
        "provider-key-b",
        "provider_key",
        "Fixture B key",
        b"CANARY_SECRET_OTHER_4A11",
    )?;
    vault.lock();
    let stored_bytes = std::fs::read(&vault_path)?;
    check(
        !stored_bytes
            .windows(CANARY_SECRET.len())
            .any(|w| w == CANARY_SECRET.as_bytes()),
        "vault_file_has_no_plaintext",
    )?;
    checks += 1;
    check(
        matches!(
            vault.unlock(b"wrong"),
            Err(VaultError::AuthenticationFailed)
        ),
        "wrong_passphrase_rejected",
    )?;
    checks += 1;
    vault.unlock(b"fixture-passphrase")?;
    check(
        vault.get_secret("project-a", "provider-key")?.1.expose() == CANARY_SECRET.as_bytes(),
        "vault_roundtrip",
    )?;
    checks += 1;
    let backup = vault.backup(b"recovery-passphrase", &mut random)?;
    check(
        !backup
            .windows(CANARY_SECRET.len())
            .any(|w| w == CANARY_SECRET.as_bytes()),
        "backup_has_no_plaintext",
    )?;
    let mut restored = Vault::restore(&backup, b"recovery-passphrase", clock_dyn.clone())?;
    check(
        matches!(restored.unlock(b"fixture-passphrase"), Ok(())),
        "backup_restore",
    )?;
    checks += 1;

    // Broker: foreign ref denied, scoped grant works, output sanitized.
    let redactor = Redactor::new([CANARY_SECRET, "CANARY_SECRET_OTHER_4A11"])?;
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(Arc::clone(
        &clock,
    )))));
    let broker = Broker::new(
        vault,
        approvals,
        Arc::clone(&audit),
        clock_dyn.clone(),
        redactor,
    );
    broker.lock_vault();
    let request = CredentialRequest {
        project_id: "project-a".into(),
        agent: "agent-fixture".into(),
        tool: "http".into(),
        operation: "fetch".into(),
        credential_ref: "provider-key".into(),
        task_id: "task-fixture".into(),
        workflow: None,
        target: BrokerTarget {
            host: "api.allowed.test".into(),
            port: 443,
            path: "/v1/data".into(),
            host_header: "api.allowed.test".into(),
            resolved_ip: "127.0.0.1".into(),
        },
        redirect_to: None,
        approval_scope: None,
    };
    let grant = Grant {
        id: "grant-fixture".into(),
        credential_ref: "provider-key".into(),
        project_id: "project-a".into(),
        agent: "agent-fixture".into(),
        tool: "http".into(),
        operation: "fetch".into(),
        target: TargetRule {
            allowed_hosts: vec!["api.allowed.test".into()],
            allowed_ports: vec![443],
            allowed_path_prefix: Some("/v1/".into()),
            allowed_resolved_ips: vec!["127.0.0.1".into()],
        },
        task_id: Some("task-fixture".into()),
        workflow: None,
        expires_at: None,
        one_time: true,
        approval_id: None,
        created_at: NOW,
        revoked: false,
        consumed: false,
    };
    broker.store_grant(grant)?;
    check(
        matches!(
            broker.request_credential(&request, &mut |_| panic!("no worker call")),
            Err(BrokerError::WaitingForCredential)
        ),
        "locked_vault_waits",
    )?;
    checks += 1;
    broker.unlock_vault(b"fixture-passphrase")?;
    let mut foreign = request.clone();
    foreign.credential_ref = "provider-key-b".into();
    check(
        matches!(
            broker.request_credential(&foreign, &mut |_| panic!("no worker call")),
            Err(BrokerError::CredentialUnavailable)
        ),
        "foreign_credential_denied",
    )?;
    checks += 1;
    let response = broker.request_credential(&request, &mut |secret| Ok(secret.to_vec()))?;
    check(
        response.sanitized_output == "[REDACTED]",
        "brokered_output_redacted",
    )?;
    checks += 1;
    let entries = audit.verify_chain()?;
    check(
        entries
            .iter()
            .any(|e| e.action == AuditAction::CredentialUse.as_str()),
        "audit_trail_present",
    )?;
    checks += 1;

    // Scanner gate over runtime artifacts (vault, audit, possible exports).
    let scanner = SecretScanner::new([CANARY_SECRET, "CANARY_SECRET_OTHER_4A11"])?;
    let report = scanner.scan_dir(&runtime)?;
    let audit_export = audit.export_verified()?;
    let audit_clean = !String::from_utf8_lossy(&audit_export).contains(CANARY_SECRET);
    check(report.is_clean() && audit_clean, "canary_scan_clean")?;
    checks += 1;

    let audit_entries = entries.len();
    // Keep a final blocked-action audit event for inspection.
    audit.append(AuditInput {
        project_id: Some("project-a".into()),
        actor: "runtime".into(),
        action: AuditAction::PolicyChange,
        target: "fixture".into(),
        outcome: "recorded".into(),
        detail: json!({"check": "security-fixture"}),
    })?;
    Ok(json!({
        "ok": true,
        "checks": checks,
        "audit_entries": audit_entries,
        "canary_findings": report.findings.len(),
    }))
}
