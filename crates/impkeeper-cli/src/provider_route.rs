//! Operator provider route file parsing and broker credential runtime wiring.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use impkeeper_core::clock::Clock;
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::ResumePolicy;
use impkeeper_orchestrator::runner::{
    FAILOVER_CANDIDATE_CONTEXT_TOKENS, FAILOVER_CANDIDATE_QUALITY_TIER, RunnerFailover,
    RunnerFailoverRoute, RunnerProviderAuth, validate_production_failover,
    validate_production_route,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::capability::{CapabilityRegistry, ProviderRuntimeGate};
use impkeeper_providers::contract::{ProviderKind, RouteClass};
use impkeeper_providers::live_transport::{LiveHttpsTransport, QuotaInjection};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, BrokerError, GrantStore};
use impkeeper_security::secret_input::{MAX_PASSPHRASE_BYTES, validate_passphrase_text};
use impkeeper_security::vault::Vault;
use impkeeper_storage::emergency_stop::read_emergency_stop_state;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;

pub(crate) const MAX_PROVIDER_PATH_CHARS: usize = 1024;
const MAX_ROUTE_FILE_BYTES: usize = 16 * 1024;
const PROVIDER_ROUTE_VERSION_V1: u32 = 1;
const PROVIDER_ROUTE_VERSION_V2: u32 = 2;
const PROVIDER: &str = "openai_compatible";
const TRANSPORT_TIMEOUT_MS: u64 = 30_000;

/// Maximum number of failover routes in a version-2 route file.
pub(crate) const MAX_FAILOVER_ROUTES: usize = 4;
/// Fixed bounded failover constants of the CLI (runner contract version 17).
pub(crate) const FAILOVER_SOURCE_SESSION: &str = "cli-route-primary";
pub(crate) const FAILOVER_TARGET_SESSION: &str = "cli-route-failover";
pub(crate) const FAILOVER_ACTOR: &str = "operator-route-file";
pub(crate) const FAILOVER_DECISION_NOTE: &str = "operator route file quota failover";
const FAILOVER_BREAKER_FAILURE_THRESHOLD: u32 = 3;
const FAILOVER_BREAKER_OPEN_DURATION_S: i64 = 600;
const FAILOVER_ROTATION_TOKENS_BEFORE: u64 = 400;
const FAILOVER_ROTATION_TOKENS_AFTER: u64 = 200;
const FAILOVER_TARGET_CONTEXT_TOKENS: u64 = 100_000;
const FAILOVER_WAIT_JITTER_DIVISOR: u64 = 4;
/// Defaults of the optional `failover.wait` object.
const DEFAULT_WAIT_BASE_MS: u64 = 10_000;
const DEFAULT_WAIT_MAX_MS: u64 = 60_000;
const DEFAULT_WAIT_MAX_ATTEMPTS: u32 = 5;
const DEFAULT_WAIT_LIMIT_SECONDS: i64 = 3_600;
/// Bounds of the optional `failover.wait` object.
const MAX_WAIT_BASE_MS: u64 = 3_600_000;
const MAX_WAIT_MAX_MS: u64 = 86_400_000;
const MAX_WAIT_ATTEMPTS: u32 = 100;
const MAX_WAIT_LIMIT_SECONDS: i64 = 86_400;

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
    /// Present only for a version-2 route file.
    pub(crate) failover: Option<FailoverConfig>,
}

/// One validated operator failover route of a version-2 route file.
#[derive(Debug, Clone)]
pub(crate) struct FailoverRouteConfig {
    pub(crate) base_url: String,
    pub(crate) model: String,
    pub(crate) model_version: String,
    pub(crate) account_id: String,
    pub(crate) credential_ref: String,
    pub(crate) fallback_billed: bool,
}

/// Validated `failover` object of a version-2 route file.
#[derive(Debug, Clone)]
pub(crate) struct FailoverConfig {
    pub(crate) routes: Vec<FailoverRouteConfig>,
    pub(crate) paid_fallback_authorized: bool,
    pub(crate) wait_policy: BackoffPolicy,
    pub(crate) wait_limit_seconds: i64,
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
    #[serde(default)]
    failover: Option<RawFailover>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFailover {
    routes: Vec<RawFailoverRoute>,
    paid_fallback_authorized: bool,
    #[serde(default)]
    wait: Option<RawWait>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFailoverRoute {
    base_url: String,
    model: String,
    model_version: String,
    account_id: String,
    credential_ref: String,
    fallback_billed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWait {
    base_ms: u64,
    max_ms: u64,
    max_attempts: u32,
    limit_seconds: i64,
}

pub(crate) fn provider_route_error(command: &str) -> Box<dyn std::error::Error> {
    format!("invalid {command} input: provider_route").into()
}

/// Validates the documented adapter-boundary quota injection flag before any
/// store, vault or database is opened: it requires `--provider-route` and the
/// bounded 1-based request index `1..=64`.
pub(crate) fn validate_inject_quota_request(
    value: Option<u32>,
    provider_route_present: bool,
    command: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(request) = value else {
        return Ok(());
    };
    if !provider_route_present || QuotaInjection::new(request).is_none() {
        return Err(format!("invalid {command} input: inject_quota_at_request").into());
    }
    Ok(())
}

/// Fixed human stderr line that marks an injected quota failure as operator
/// fault injection and states that the injected request made no connection.
pub(crate) fn injected_quota_note(request: u32) -> String {
    format!(
        "note: injected quota 429 on provider request {request} of this invocation (fault injection; the injected request made no provider connection)"
    )
}

/// Returns the armed live quota injection of a provider auth, if any, so the
/// CLI prints the fault-injection note from the invocation's fired state.
pub(crate) fn quota_injection(auth: &RunnerProviderAuth) -> Option<QuotaInjection> {
    match auth {
        RunnerProviderAuth::BrokerLoopbackTls { transport, .. }
        | RunnerProviderAuth::BrokerHttps { transport, .. } => transport.quota_injection(),
        _ => None,
    }
}

/// Returns the broker of a provider auth, so the product API emergency stop
/// revokes temporary grants in the very store the provider requests use.
pub(crate) fn provider_broker(auth: &RunnerProviderAuth) -> Option<Arc<Broker>> {
    match auth {
        RunnerProviderAuth::Broker { broker, .. }
        | RunnerProviderAuth::BrokerLoopbackTls { broker, .. }
        | RunnerProviderAuth::BrokerHttps { broker, .. } => Some(Arc::clone(broker)),
        RunnerProviderAuth::LoopbackFixture => None,
    }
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
    use std::os::unix::fs::MetadataExt;
    if let (Ok(left), Ok(right)) = (std::fs::metadata(left), std::fs::metadata(right))
        && (left.dev(), left.ino()) == (right.dev(), right.ino())
    {
        return true;
    }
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
    let config = parse_provider_route(path, command)?;
    if !missing_route_references(&config, readable_regular_file).is_empty() {
        return Err(provider_route_error(command));
    }
    Ok(config)
}

/// Field names of the referenced files that are not usable; `readable` is the
/// caller's test for the files that must exist.
pub(crate) fn missing_route_references(
    config: &ProviderRouteConfig,
    readable: impl Fn(&Path) -> bool,
) -> Vec<&'static str> {
    let mut unusable = Vec::new();
    for (field, path) in [
        ("vault_file", &config.vault_file),
        ("vault_passphrase_file", &config.vault_passphrase_file),
        ("capability_db", &config.capability_db),
    ] {
        if !readable(path) {
            unusable.push(field);
        }
    }
    for (field, path) in [
        ("grant_store_file", &config.grant_store_file),
        ("broker_audit_db", &config.broker_audit_db),
    ] {
        if !writable_store_path(path) {
            unusable.push(field);
        }
    }
    if let Some(ca) = &config.ca_certificate_file
        && !readable(ca)
    {
        unusable.push("ca_certificate_file");
    }
    unusable
}

/// Reads and validates the route file itself; no referenced file is touched.
pub(crate) fn parse_provider_route(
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
    if parsed.provider != PROVIDER {
        return Err(invalid());
    }
    // Keep typed deserialization (including duplicate-key refusal). Serde
    // also accepts positional structs, so check the version-specific shapes
    // separately without using this second parse as the source of field values.
    let shape: serde_json::Value = serde_json::from_str(&raw).map_err(|_| invalid())?;
    match (parsed.version, &shape) {
        (PROVIDER_ROUTE_VERSION_V1, serde_json::Value::Object(root))
            if !root.contains_key("failover") => {}
        // The last legacy positional field is ca_certificate_file. Reject a
        // 14th value even when it deserializes as a null failover.
        (PROVIDER_ROUTE_VERSION_V1, serde_json::Value::Array(fields)) if fields.len() <= 13 => {}
        (PROVIDER_ROUTE_VERSION_V2, serde_json::Value::Object(root)) => {
            let failover = root
                .get("failover")
                .and_then(serde_json::Value::as_object)
                .ok_or_else(invalid)?;
            let routes = failover
                .get("routes")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(invalid)?;
            if routes.iter().any(|route| !route.is_object())
                || failover.get("wait").is_some_and(|wait| !wait.is_object())
            {
                return Err(invalid());
            }
        }
        _ => return Err(invalid()),
    }
    validate_production_route(
        &parsed.base_url,
        &parsed.model,
        &parsed.model_version,
        &parsed.account_id,
        &parsed.credential_ref,
    )
    .map_err(|err| -> Box<dyn std::error::Error> {
        if parsed.version == PROVIDER_ROUTE_VERSION_V2 {
            invalid()
        } else {
            format!("invalid {command} input: {}", err.label()).into()
        }
    })?;
    let failover = match parsed.failover {
        Some(raw_failover) => Some(validate_failover_object(
            raw_failover,
            &parsed.account_id,
            &parsed.model,
            &parsed.model_version,
            command,
        )?),
        None => None,
    };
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
        failover,
    };
    Ok(config)
}

fn validate_failover_object(
    raw: RawFailover,
    primary_account: &str,
    primary_model: &str,
    primary_model_version: &str,
    command: &str,
) -> Result<FailoverConfig, Box<dyn std::error::Error>> {
    let invalid = || provider_route_error(command);
    if raw.routes.is_empty() || raw.routes.len() > MAX_FAILOVER_ROUTES {
        return Err(invalid());
    }
    let (wait_policy, wait_limit_seconds) = match raw.wait {
        None => (
            BackoffPolicy {
                base_ms: DEFAULT_WAIT_BASE_MS,
                max_ms: DEFAULT_WAIT_MAX_MS,
                max_attempts: DEFAULT_WAIT_MAX_ATTEMPTS,
                jitter_divisor: FAILOVER_WAIT_JITTER_DIVISOR,
            },
            DEFAULT_WAIT_LIMIT_SECONDS,
        ),
        Some(wait) => {
            if wait.base_ms == 0
                || wait.base_ms > MAX_WAIT_BASE_MS
                || wait.max_ms < wait.base_ms
                || wait.max_ms > MAX_WAIT_MAX_MS
                || wait.max_attempts == 0
                || wait.max_attempts > MAX_WAIT_ATTEMPTS
                || wait.limit_seconds <= 0
                || wait.limit_seconds > MAX_WAIT_LIMIT_SECONDS
            {
                return Err(invalid());
            }
            (
                BackoffPolicy {
                    base_ms: wait.base_ms,
                    max_ms: wait.max_ms,
                    max_attempts: wait.max_attempts,
                    jitter_divisor: FAILOVER_WAIT_JITTER_DIVISOR,
                },
                wait.limit_seconds,
            )
        }
    };
    let mut routes: Vec<FailoverRouteConfig> = Vec::with_capacity(raw.routes.len());
    for route in raw.routes {
        validate_production_route(
            &route.base_url,
            &route.model,
            &route.model_version,
            &route.account_id,
            &route.credential_ref,
        )
        .map_err(|_| invalid())?;
        let same_as_primary = route.account_id == primary_account
            && route.model == primary_model
            && route.model_version == primary_model_version;
        // The runner resolves a handover target by model, so two failover
        // routes must not share a model.
        let duplicate = routes.iter().any(|earlier| earlier.model == route.model);
        if same_as_primary || duplicate {
            return Err(invalid());
        }
        routes.push(FailoverRouteConfig {
            base_url: route.base_url,
            model: route.model,
            model_version: route.model_version,
            account_id: route.account_id,
            credential_ref: route.credential_ref,
            fallback_billed: route.fallback_billed,
        });
    }
    let config = FailoverConfig {
        routes,
        paid_fallback_authorized: raw.paid_fallback_authorized,
        wait_policy,
        wait_limit_seconds,
    };
    // Run the runner's own `failover_config` rules before any store opens.
    let runner_routes = failover_runner_routes(&config);
    let candidates = failover_candidates(&config, |_| false);
    let requirements = failover_requirements(&config);
    let failover = runner_failover(&config, &candidates, &requirements, &runner_routes);
    validate_production_failover(&failover, primary_account, primary_model)
        .map_err(|_| invalid())?;
    Ok(config)
}

/// Route table of the runner failover configuration, in route-file order.
pub(crate) fn failover_runner_routes(config: &FailoverConfig) -> Vec<RunnerFailoverRoute<'_>> {
    config
        .routes
        .iter()
        .map(|route| RunnerFailoverRoute {
            provider: ProviderKind::OpenAiCompatible,
            account_id: &route.account_id,
            model: &route.model,
            model_version: &route.model_version,
            base_url: &route.base_url,
            credential_ref: &route.credential_ref,
        })
        .collect()
}

/// One `RouteCandidate` per failover route (the exhausted primary is the
/// failure source, not a candidate). `consented` comes from the caller (the
/// WP03 capability registry consent decision); availability, breaker,
/// persistent-fault and quota state are left to the durable overlay. Equal
/// ranking fields keep route-file order as the operator preference.
pub(crate) fn failover_candidates(
    config: &FailoverConfig,
    consented: impl Fn(&FailoverRouteConfig) -> bool,
) -> Vec<RouteCandidate> {
    config
        .routes
        .iter()
        .map(|route| RouteCandidate {
            provider: ProviderKind::OpenAiCompatible,
            account_id: route.account_id.clone(),
            model: route.model.clone(),
            model_version: route.model_version.clone(),
            effort: None,
            route_class: RouteClass::Official,
            experimental_opted_in: false,
            external: true,
            consented: consented(route),
            manual_selected: false,
            supports_tools: true,
            supports_structured: false,
            context_tokens: FAILOVER_CANDIDATE_CONTEXT_TOKENS,
            quality_tier: FAILOVER_CANDIDATE_QUALITY_TIER,
            subscription: false,
            available: true,
            breaker_open: false,
            persistent_fault: false,
            quota: QuotaState::unknown(),
            cost_micros: 0,
            fallback_billed: route.fallback_billed,
            disclosure_refused: false,
        })
        .collect()
}

/// Consent of one failover route from the WP03 runtime gate (the capability
/// registry): only a stored `Enabled` decision counts as consented.
pub(crate) fn failover_candidates_from_gate(
    config: &FailoverConfig,
    gate: &dyn ProviderRuntimeGate,
) -> Vec<RouteCandidate> {
    failover_candidates(config, |route| {
        gate.is_model_enabled(
            ProviderKind::OpenAiCompatible,
            &route.account_id,
            &route.model,
            &route.model_version,
        )
    })
}

/// Route requirements from the route file only: the explicit paid-fallback
/// authorization, tools required and the default policy otherwise.
pub(crate) fn failover_requirements(config: &FailoverConfig) -> RouteRequirements {
    RouteRequirements {
        requires_tools: true,
        paid_fallback_authorized: config.paid_fallback_authorized,
        ..RouteRequirements::default()
    }
}

/// Builds the bounded runner failover configuration with the fixed CLI
/// constants.
pub(crate) fn runner_failover<'a>(
    config: &'a FailoverConfig,
    candidates: &'a [RouteCandidate],
    requirements: &'a RouteRequirements,
    routes: &'a [RunnerFailoverRoute<'a>],
) -> RunnerFailover<'a> {
    RunnerFailover {
        source_provider: ProviderKind::OpenAiCompatible,
        source_session: FAILOVER_SOURCE_SESSION,
        target_session: FAILOVER_TARGET_SESSION,
        actor: FAILOVER_ACTOR,
        decision_note: FAILOVER_DECISION_NOTE,
        candidates,
        requirements,
        require_paid_fallback_opt_in: true,
        routes,
        breaker_failure_threshold: FAILOVER_BREAKER_FAILURE_THRESHOLD,
        breaker_open_duration_s: FAILOVER_BREAKER_OPEN_DURATION_S,
        wait_policy: &config.wait_policy,
        wait_attempt: 0,
        wait_limit_seconds: config.wait_limit_seconds,
        wait_resume_policy: ResumePolicy::Auto,
        rotation_tokens_before: FAILOVER_ROTATION_TOKENS_BEFORE,
        rotation_tokens_after: FAILOVER_ROTATION_TOKENS_AFTER,
        target_context_tokens: FAILOVER_TARGET_CONTEXT_TOKENS,
    }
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
    // Shared content rule with `impkeeper vault` (runner contract 21, ADR 0139).
    let passphrase =
        validate_passphrase_text(&content).ok_or_else(|| provider_route_error(command))?;
    Ok(passphrase.to_string())
}

/// Latest emergency-stop activation in the state database, read afresh so a
/// stop made by another process counts (ADR 0197).
fn stop_watermark(state_db: &Path) -> Result<Option<i64>, BrokerError> {
    let read = || -> Option<Option<i64>> {
        let conn = Connection::open_with_flags(state_db, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        conn.busy_timeout(Duration::from_secs(5)).ok()?;
        let state = read_emergency_stop_state(&conn).ok()?;
        Some(state.and_then(|state| state.activated_at))
    };
    read().ok_or(BrokerError::GrantStore)
}

/// Opens the vault, broker audit log, durable grant store, WP03 capability
/// registry and HTTPS transport, unlocks the vault and returns the accepted
/// production broker provider auth. Every failure is fail-closed and does not
/// echo the passphrase or vault secret.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_provider_auth(
    config: &ProviderRouteConfig,
    state_db: &Path,
    command: &str,
    passphrase: &str,
    extra_audit_secrets: &[String],
    clock: Arc<dyn Clock>,
    redactor: Redactor,
    approvals: Option<Arc<ApprovalStore>>,
    injected_quota_request: Option<u32>,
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
    let state_db = state_db.to_path_buf();
    let broker = broker.with_stop_watermark(move || stop_watermark(&state_db));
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
            impkeeper_providers::contract::MAX_RESPONSE_BYTES,
        ),
        None => LiveHttpsTransport::from_native_roots(TRANSPORT_TIMEOUT_MS),
    }
    .map_err(|_| -> Box<dyn std::error::Error> { "provider trust roots failed".into() })?;
    let transport = match injected_quota_request {
        Some(request) => {
            let injection =
                QuotaInjection::new(request).ok_or_else(|| -> Box<dyn std::error::Error> {
                    format!("invalid {command} input: inject_quota_at_request").into()
                })?;
            transport.with_quota_injection(injection)
        }
        None => transport,
    };
    Ok(RunnerProviderAuth::BrokerHttps {
        broker,
        gate,
        account_id: config.account_id.clone(),
        credential_ref: config.credential_ref.clone(),
        transport,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    const DOC: &str = include_str!("../../../docs/runbooks/live-smoke.md");

    fn documented_seed_bash_blocks() -> Vec<String> {
        let heading = "## Seed a live provider route for `run` and `serve`";
        let start = DOC.find(heading).expect("seed runbook heading");
        let rest = &DOC[start..];
        let end = rest[heading.len()..]
            .find("\n## ")
            .map(|offset| heading.len() + offset)
            .unwrap_or(rest.len());
        let section = &rest[..end];
        let mut blocks = Vec::new();
        let mut current: Option<Vec<String>> = None;
        for line in section.lines() {
            let trimmed = line.trim_start();
            if current.is_none() {
                if trimmed == "```bash" {
                    current = Some(Vec::new());
                }
            } else if trimmed == "```" {
                blocks.push(current.take().expect("open block").join("\n"));
            } else {
                current
                    .as_mut()
                    .expect("open block")
                    .push(trimmed.to_string());
            }
        }
        assert!(current.is_none(), "unterminated bash block in seed runbook");
        blocks
    }

    #[test]
    fn documented_v2_route_json_passes_route_file_validation() {
        let dir = tempfile::tempdir().unwrap();
        let route_dir = dir.path().join("live-route");
        fs::create_dir(&route_dir).unwrap();
        fs::set_permissions(&route_dir, fs::Permissions::from_mode(0o700)).unwrap();
        let shims = dir.path().join("shims");
        fs::create_dir(&shims).unwrap();
        let shim = shims.join("impkeeper");
        fs::write(&shim, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o700)).unwrap();

        let vault = dir.path().join("provider.vault");
        let passphrase = dir.path().join("vault.passphrase");
        let capability = dir.path().join("capability.sqlite");
        for path in [&vault, &passphrase, &capability] {
            fs::write(path, b"placeholder\n").unwrap();
        }
        let audit = dir.path().join("operator-audit.sqlite");
        let grants = dir.path().join("grants.sqlite");
        let block = documented_seed_bash_blocks()
            .into_iter()
            .find(|block| block.contains("route-v2.json") && block.contains("version:2"))
            .expect("documented version-2 route block");
        let script = format!("set -euo pipefail\numask 077\n{block}");
        let out = Command::new("bash")
            .arg("-c")
            .arg(&script)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", shims.display()))
            .env("ROUTE", &route_dir)
            .env("V", &vault)
            .env("P", &passphrase)
            .env("A", &audit)
            .env("C", &capability)
            .env("G", &grants)
            .env("DEEPSEEK_BASE", "https://api.deepseek.com/v1")
            .env("MISTRAL_BASE", "https://api.mistral.ai/v1")
            .env("DEEPSEEK_MODEL", "deepseek-chat")
            .env("DEEPSEEK_VERSION", "v1")
            .env("MISTRAL_MODEL", "mistral-small")
            .env("MISTRAL_VERSION", "v1")
            .output()
            .expect("bash");
        assert!(
            out.status.success(),
            "block 5 failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );

        let route_path = route_dir.join("route-v2.json");
        let config = load_provider_route(&route_path, "run").expect("documented route validates");
        assert_eq!(config.base_url, "https://api.deepseek.com/v1");
        assert_eq!(config.model, "deepseek-chat");
        assert_eq!(config.model_version, "v1");
        assert_eq!(config.account_id, "deepseek-api");
        assert_eq!(config.credential_ref, "deepseek-key");
        assert_eq!(config.vault_file, vault);
        assert_eq!(config.vault_passphrase_file, passphrase);
        assert_eq!(config.grant_store_file, grants);
        assert_eq!(config.broker_audit_db, audit);
        assert_eq!(config.capability_db, capability);
        assert_eq!(config.ca_certificate_file, None);
        let failover = config
            .failover
            .as_ref()
            .expect("documented failover object");
        assert!(!failover.paid_fallback_authorized);
        assert_eq!(failover.routes.len(), 1);
        let route = &failover.routes[0];
        assert_eq!(route.base_url, "https://api.mistral.ai/v1");
        assert_eq!(route.model, "mistral-small");
        assert_eq!(route.model_version, "v1");
        assert_eq!(route.account_id, "mistral-api");
        assert_eq!(route.credential_ref, "mistral-key");
        assert!(route.fallback_billed);

        // Exercise the runner failover validation directly on the built config.
        let runner_routes = failover_runner_routes(failover);
        let candidates = failover_candidates(failover, |_| false);
        let requirements = failover_requirements(failover);
        let runner = runner_failover(failover, &candidates, &requirements, &runner_routes);
        validate_production_failover(&runner, &config.account_id, &config.model)
            .expect("runner failover validation");
        validate_provider_route_paths(&config, &dir.path().join("orchestrator.sqlite"), "run")
            .expect("route store paths are distinct");
    }
}
