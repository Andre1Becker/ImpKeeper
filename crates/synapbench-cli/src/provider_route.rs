//! Operator provider route file parsing and broker credential runtime wiring.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use synapbench_core::clock::Clock;
use synapbench_core::redaction::Redactor;
use synapbench_orchestrator::runner::{RunnerProviderAuth, validate_production_route};
use synapbench_providers::capability::{CapabilityRegistry, ProviderRuntimeGate};
use synapbench_providers::live_transport::LiveHttpsTransport;
use synapbench_security::approvals::ApprovalStore;
use synapbench_security::audit::AuditLog;
use synapbench_security::broker::{Broker, GrantStore};
use synapbench_security::vault::Vault;

pub(crate) const MAX_PROVIDER_PATH_CHARS: usize = 1024;
const MAX_ROUTE_FILE_BYTES: usize = 16 * 1024;
const MAX_PASSPHRASE_BYTES: usize = 512;
const PROVIDER_ROUTE_VERSION: u32 = 1;
const PROVIDER: &str = "openai_compatible";
const TRANSPORT_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone)]
pub(crate) struct ProviderRouteConfig {
    pub(crate) base_url: String,
    pub(crate) model: String,
    pub(crate) model_version: String,
    pub(crate) account_id: String,
    pub(crate) credential_ref: String,
    pub(crate) vault_file: PathBuf,
    pub(crate) vault_passphrase_file: PathBuf,
    pub(crate) grant_store_file: PathBuf,
    pub(crate) broker_audit_db: PathBuf,
    pub(crate) capability_db: PathBuf,
    pub(crate) ca_certificate_file: Option<PathBuf>,
}

/// Clock adapter for the in-process approval store used by the broker.
pub(crate) struct ArcClock(pub(crate) Arc<dyn Clock>);

impl Clock for ArcClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProviderRoute {
    version: u32,
    provider: String,
    base_url: String,
    model: String,
    model_version: String,
    account_id: String,
    credential_ref: String,
    vault_file: String,
    vault_passphrase_file: String,
    grant_store_file: String,
    broker_audit_db: String,
    capability_db: String,
    #[serde(default)]
    ca_certificate_file: Option<String>,
}

pub(crate) fn provider_route_error(command: &str) -> Box<dyn std::error::Error> {
    format!("invalid {command} input: provider_route").into()
}

pub(crate) fn valid_cli_path(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    !text.is_empty() && text.len() <= MAX_PROVIDER_PATH_CHARS && !text.chars().any(char::is_control)
}

pub(crate) fn readable_regular_file(path: &Path) -> bool {
    if !valid_cli_path(path) {
        return false;
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata.file_type().is_file() && std::fs::File::open(path).is_ok(),
        Err(_) => false,
    }
}

pub(crate) fn writable_store_path(path: &Path) -> bool {
    if !valid_cli_path(path) {
        return false;
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata.file_type().is_file(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

pub(crate) fn normalized_path(path: &Path) -> Option<PathBuf> {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return Some(canonical);
    }
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let name = path.file_name()?;
    Some(std::fs::canonicalize(parent).ok()?.join(name))
}

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    match (normalized_path(left), normalized_path(right)) {
        (Some(left), Some(right)) => left == right,
        _ => left == right,
    }
}

fn path_from(raw: String) -> PathBuf {
    PathBuf::from(raw)
}

/// Reads and validates the operator provider route file without touching the
/// orchestrator database. `command` is `"run"` or `"service"` for the fixed
/// error prefix.
pub(crate) fn load_provider_route(
    path: &Path,
    command: &str,
) -> Result<ProviderRouteConfig, Box<dyn std::error::Error>> {
    let invalid = || provider_route_error(command);
    if !readable_regular_file(path) {
        return Err(invalid());
    }
    let metadata = std::fs::metadata(path).map_err(|_| invalid())?;
    if metadata.len() > MAX_ROUTE_FILE_BYTES as u64 {
        return Err(invalid());
    }
    let raw = std::fs::read_to_string(path).map_err(|_| invalid())?;
    let parsed: RawProviderRoute = serde_json::from_str(&raw).map_err(|_| invalid())?;
    if parsed.version != PROVIDER_ROUTE_VERSION || parsed.provider != PROVIDER {
        return Err(invalid());
    }
    validate_production_route(
        &parsed.base_url,
        &parsed.model,
        &parsed.model_version,
        &parsed.account_id,
        &parsed.credential_ref,
    )
    .map_err(|err| -> Box<dyn std::error::Error> {
        format!("invalid {command} input: {}", err.label()).into()
    })?;
    let config = ProviderRouteConfig {
        base_url: parsed.base_url,
        model: parsed.model,
        model_version: parsed.model_version,
        account_id: parsed.account_id,
        credential_ref: parsed.credential_ref,
        vault_file: path_from(parsed.vault_file),
        vault_passphrase_file: path_from(parsed.vault_passphrase_file),
        grant_store_file: path_from(parsed.grant_store_file),
        broker_audit_db: path_from(parsed.broker_audit_db),
        capability_db: path_from(parsed.capability_db),
        ca_certificate_file: parsed.ca_certificate_file.map(path_from),
    };
    if !readable_regular_file(&config.vault_file)
        || !readable_regular_file(&config.vault_passphrase_file)
        || !readable_regular_file(&config.capability_db)
        || !writable_store_path(&config.grant_store_file)
        || !writable_store_path(&config.broker_audit_db)
    {
        return Err(invalid());
    }
    if let Some(ca) = &config.ca_certificate_file
        && !readable_regular_file(ca)
    {
        return Err(invalid());
    }
    Ok(config)
}

/// Fails closed when two configured files would collide (the vault, grant
/// store, audit log, capability database and orchestrator database).
pub(crate) fn validate_provider_route_paths(
    config: &ProviderRouteConfig,
    orchestrator_db: &Path,
    command: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let invalid = || provider_route_error(command);
    let mut paths: Vec<&Path> = vec![
        orchestrator_db,
        &config.vault_file,
        &config.vault_passphrase_file,
        &config.grant_store_file,
        &config.broker_audit_db,
        &config.capability_db,
    ];
    if let Some(ca) = &config.ca_certificate_file {
        paths.push(ca);
    }
    for (index, left) in paths.iter().enumerate() {
        for right in &paths[index + 1..] {
            if same_path(left, right) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

/// Reads the vault passphrase file: one trailing newline is stripped, the
/// passphrase must be non-empty, at most 512 bytes and free of control
/// characters. The value is never accepted on argv or written anywhere.
pub(crate) fn read_passphrase_file(
    path: &Path,
    command: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    if !readable_regular_file(path) {
        return Err(provider_route_error(command));
    }
    let metadata = std::fs::metadata(path).map_err(|_| provider_route_error(command))?;
    if metadata.len() > (MAX_PASSPHRASE_BYTES + 2) as u64 {
        return Err(provider_route_error(command));
    }
    let content = std::fs::read_to_string(path).map_err(|_| provider_route_error(command))?;
    let trimmed = content
        .strip_suffix("\r\n")
        .or_else(|| content.strip_suffix('\n'))
        .unwrap_or(&content);
    if trimmed.is_empty()
        || trimmed.len() > MAX_PASSPHRASE_BYTES
        || trimmed.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
    {
        return Err(provider_route_error(command));
    }
    Ok(trimmed.to_string())
}

/// Opens the vault, broker audit log, durable grant store, WP03 capability
/// registry and HTTPS transport, unlocks the vault and returns the accepted
/// production broker provider auth. Every failure is fail-closed and does not
/// echo the passphrase or vault secret.
pub(crate) fn prepare_provider_auth(
    config: &ProviderRouteConfig,
    passphrase: &str,
    extra_audit_secrets: &[String],
    clock: Arc<dyn Clock>,
    redactor: Redactor,
    approvals: Option<Arc<ApprovalStore>>,
) -> Result<RunnerProviderAuth, Box<dyn std::error::Error>> {
    let vault = Vault::open(&config.vault_file, clock.clone())
        .map_err(|_| -> Box<dyn std::error::Error> { "vault open failed".into() })?;
    let mut audit = AuditLog::open(&config.broker_audit_db, clock.clone())
        .map_err(|_| -> Box<dyn std::error::Error> { "broker audit log failed".into() })?;
    audit.deny_secret_value(passphrase.to_string());
    for secret in extra_audit_secrets {
        audit.deny_secret_value(secret.clone());
    }
    let grant_store = GrantStore::open(&config.grant_store_file)
        .map_err(|_| -> Box<dyn std::error::Error> { "broker grant store failed".into() })?;
    let broker_approvals = match approvals {
        Some(store) => store,
        None => Arc::new(ApprovalStore::new(Box::new(ArcClock(clock.clone())))),
    };
    let broker = Broker::with_grant_store(
        vault,
        broker_approvals,
        Arc::new(audit),
        clock.clone(),
        redactor,
        Arc::new(grant_store),
    );
    broker
        .unlock_vault(passphrase.as_bytes())
        .map_err(|_| -> Box<dyn std::error::Error> { "vault unlock failed".into() })?;
    let broker = Arc::new(broker);
    let registry = CapabilityRegistry::open(&config.capability_db, clock).map_err(
        |_| -> Box<dyn std::error::Error> { "provider capability registry failed".into() },
    )?;
    let gate: Arc<dyn ProviderRuntimeGate> = Arc::new(registry);
    let transport = match &config.ca_certificate_file {
        Some(path) => LiveHttpsTransport::from_pem_file(
            path,
            TRANSPORT_TIMEOUT_MS,
            synapbench_providers::contract::MAX_RESPONSE_BYTES,
        ),
        None => LiveHttpsTransport::from_native_roots(TRANSPORT_TIMEOUT_MS),
    }
    .map_err(|_| -> Box<dyn std::error::Error> { "provider trust roots failed".into() })?;
    Ok(RunnerProviderAuth::BrokerHttps {
        broker,
        gate,
        account_id: config.account_id.clone(),
        credential_ref: config.credential_ref.clone(),
        transport,
    })
}
