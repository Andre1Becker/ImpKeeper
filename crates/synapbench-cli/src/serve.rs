use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::Args;
use serde::Serialize;
use synapbench_core::clock::{Clock, SystemClock};
use synapbench_core::ids::SystemRandom;
use synapbench_core::redaction::Redactor;
use synapbench_orchestrator::runner::{RUNNER_CONTRACT_VERSION, RunnerProviderAuth, RunnerRoute};
use synapbench_orchestrator::service::{
    ServeRequest, ServeSeed, ServeTick, serve_loop, validate_serve_request,
};
use synapbench_orchestrator::{Orchestrator, TaskRevalidation};
use synapbench_security::approvals::ApprovalStore;
use synapbench_security::audit::AuditLog;
use synapbench_security::product_api::{
    ApprovalStoreSource, ProductApprovalSource, ProductControlSource, ProductDataSource,
    StorageProductControl, StorageProductData,
};
use synapbench_security::remote::{
    BindMode, RemoteConfig, TlsConfig, start_server_with_product_api,
    start_server_with_product_data,
};
use synapbench_storage::Database;

use crate::provider_route::{
    ArcClock, ProviderRouteConfig, failover_candidates_from_gate, failover_requirements,
    failover_runner_routes, load_provider_route, prepare_provider_auth, read_passphrase_file,
    runner_failover, same_path, validate_provider_route_paths,
};
use crate::run::{report_job, report_worker_binary};

const MAX_API_ORIGIN_BYTES: usize = 128;
const MIN_API_SECRET_BYTES: usize = 16;
const MAX_API_SECRET_BYTES: usize = 512;
const MAX_API_PATH_CHARS: usize = 1024;
const PRODUCT_API_READY_KIND: &str = "product_api_ready";

/// Long-running single-project worker loop over the durable queue on an
/// explicit loopback openai-compatible provider route, with optional product-API
/// exposure on an explicit loopback remote boundary (read-only by default, write
/// and control routes behind `--api-write`) or on an explicit LAN TLS remote
/// boundary when `--api-tls-cert` and `--api-tls-key` are given.
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// SQLite database path (opened and migrated).
    #[arg(long)]
    pub db: PathBuf,
    /// Project that owns the tasks.
    #[arg(long)]
    pub project: String,
    /// Project root holding the bound test report.
    #[arg(long)]
    pub project_root: PathBuf,
    /// Relative report name inside the project root.
    #[arg(long)]
    pub report: String,
    /// Loopback http base URL of the openai-compatible fixture route (or use --provider-route).
    #[arg(long)]
    pub base_url: Option<String>,
    /// Model id sent on the loopback route (or use --provider-route).
    #[arg(long)]
    pub model: Option<String>,
    /// Model version sent on the loopback route (or use --provider-route).
    #[arg(long)]
    pub model_version: Option<String>,
    /// Operator provider route file selecting the production HTTPS broker route.
    #[arg(long)]
    pub provider_route: Option<PathBuf>,
    /// Lease owner name.
    #[arg(long, default_value = "headless-serve")]
    pub owner: String,
    /// Lease duration in seconds (1..3600).
    #[arg(long, default_value_t = 60)]
    pub lease_seconds: u32,
    /// Tool dispatch deadline in seconds.
    #[arg(long, default_value_t = 30)]
    pub tool_timeout_seconds: u32,
    /// Maximum output tokens requested from the route.
    #[arg(long, default_value_t = 256)]
    pub max_output_tokens: u32,
    /// Owner approval for the exact one-time read scope; without it the task waits.
    #[arg(long)]
    pub approve_read: bool,
    /// Report worker binary; defaults to `synapbench-report-worker` beside this binary.
    #[arg(long)]
    pub worker: Option<PathBuf>,
    /// Seed task id submitted once when the queue has no candidate (requires --goal).
    #[arg(long)]
    pub task: Option<String>,
    /// Seed task goal submitted with --task (requires --task).
    #[arg(long)]
    pub goal: Option<String>,
    /// Poll interval in milliseconds between idle or busy ticks (0..=60000).
    #[arg(long, default_value_t = 1000)]
    pub poll_millis: u64,
    /// Stop after this many ticks (0 is refused); absent runs until the stop file or a fail-closed stop.
    #[arg(long)]
    pub max_ticks: Option<u32>,
    /// Graceful stop request file; the loop stops before the next tick when it exists.
    #[arg(long)]
    pub stop_file: Option<PathBuf>,
    /// Socket address of the product API: loopback only for the plain-HTTP default, any unicast address with the TLS pair (e.g. 127.0.0.1:0 or 192.0.2.10:8443).
    #[arg(long)]
    pub api_addr: Option<String>,
    /// Allowed browser Origin for product-API stream subscriptions (repeatable; at least one).
    #[arg(long = "api-allowed-origin")]
    pub api_allowed_origins: Vec<String>,
    /// Audit database path of the product-API remote boundary.
    #[arg(long)]
    pub api_audit_db: Option<PathBuf>,
    /// File holding the one-time device enrollment token.
    #[arg(long)]
    pub api_enrollment_token_file: Option<PathBuf>,
    /// File holding the owner re-authentication secret.
    #[arg(long)]
    pub api_owner_reauth_file: Option<PathBuf>,
    /// Enable the write/control product API surface (requires the API flag group).
    #[arg(long)]
    pub api_write: bool,
    /// TLS certificate PEM file for the LAN product API (requires --api-tls-key).
    #[arg(long)]
    pub api_tls_cert: Option<PathBuf>,
    /// TLS private key PEM file for the LAN product API (requires --api-tls-cert).
    #[arg(long)]
    pub api_tls_key: Option<PathBuf>,
}

struct ProductApiOptions {
    addr: SocketAddr,
    allowed_origins: Vec<String>,
    audit_db: PathBuf,
    enrollment_token: String,
    owner_reauth_secret: String,
    write_enabled: bool,
    tls: Option<TlsConfig>,
}

#[derive(Serialize)]
struct ProductApiReadyLine {
    contract_version: u32,
    kind: &'static str,
    address: String,
}

fn invalid_api_input(label: &'static str) -> Box<dyn std::error::Error> {
    format!("invalid service input: {label}").into()
}

fn valid_origin(origin: &str) -> bool {
    if origin.is_empty() || origin.len() > MAX_API_ORIGIN_BYTES {
        return false;
    }
    let Some(rest) = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
    else {
        return false;
    };
    if rest.is_empty()
        || rest
            .bytes()
            .any(|b| !(0x21..=0x7e).contains(&b) || matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\'))
    {
        return false;
    }
    if let Some(after_bracket) = rest.strip_prefix('[') {
        let Some(end) = after_bracket.find(']') else {
            return false;
        };
        let host = &after_bracket[..end];
        if host.is_empty()
            || host
                .bytes()
                .any(|b| !(b.is_ascii_hexdigit() || b == b':' || b == b'.'))
        {
            return false;
        }
        let tail = &after_bracket[end + 1..];
        tail.is_empty()
            || (tail.starts_with(':')
                && tail.len() > 1
                && tail[1..].bytes().all(|b| b.is_ascii_digit())
                && tail[1..].parse::<u16>().is_ok())
    } else {
        match rest.split_once(':') {
            None => true,
            Some((host, port)) => {
                !host.is_empty()
                    && !port.is_empty()
                    && port.bytes().all(|b| b.is_ascii_digit())
                    && port.parse::<u16>().is_ok()
            }
        }
    }
}

fn read_secret_file(
    path: &Path,
    label: &'static str,
) -> Result<String, Box<dyn std::error::Error>> {
    let content = std::fs::read_to_string(path).map_err(|_| invalid_api_input(label))?;
    let trimmed = content
        .strip_suffix("\r\n")
        .or_else(|| content.strip_suffix('\n'))
        .unwrap_or(&content);
    if trimmed.len() < MIN_API_SECRET_BYTES
        || trimmed.len() > MAX_API_SECRET_BYTES
        || !trimmed.bytes().all(|b| (0x21..=0x7e).contains(&b))
    {
        return Err(invalid_api_input(label));
    }
    Ok(trimmed.to_string())
}

/// True for the IPv4 unspecified address and for the IPv4-mapped IPv6
/// unspecified address (`::ffff:0.0.0.0`), which binds every IPv4 interface.
fn unspecified_bind(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_unspecified(),
        std::net::IpAddr::V6(v6) => {
            v6.is_unspecified()
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| mapped.is_unspecified())
        }
    }
}

/// True for multicast and IPv4 broadcast addresses, which are not unicast
/// LAN bind targets.
fn multicast_or_broadcast(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_multicast() || v4.is_broadcast(),
        std::net::IpAddr::V6(v6) => v6.is_multicast(),
    }
}

fn validate_tls_pem_path(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let text = path.to_str().ok_or_else(|| invalid_api_input("api_tls"))?;
    if text.is_empty() || text.len() > MAX_API_PATH_CHARS || text.chars().any(char::is_control) {
        return Err(invalid_api_input("api_tls"));
    }
    let metadata = std::fs::symlink_metadata(path).map_err(|_| invalid_api_input("api_tls"))?;
    if !metadata.file_type().is_file() {
        return Err(invalid_api_input("api_tls"));
    }
    std::fs::File::open(path).map_err(|_| invalid_api_input("api_tls"))?;
    Ok(())
}

fn validate_product_api_args(
    args: &ServeArgs,
) -> Result<Option<ProductApiOptions>, Box<dyn std::error::Error>> {
    let group_present = args.api_addr.is_some()
        || !args.api_allowed_origins.is_empty()
        || args.api_audit_db.is_some()
        || args.api_enrollment_token_file.is_some()
        || args.api_owner_reauth_file.is_some()
        || args.api_write
        || args.api_tls_cert.is_some()
        || args.api_tls_key.is_some();
    if !group_present {
        return Ok(None);
    }
    let complete = args.api_addr.is_some()
        && !args.api_allowed_origins.is_empty()
        && args.api_audit_db.is_some()
        && args.api_enrollment_token_file.is_some()
        && args.api_owner_reauth_file.is_some();
    if !complete {
        return Err(invalid_api_input("api_flags"));
    }
    let tls = match (args.api_tls_cert.as_deref(), args.api_tls_key.as_deref()) {
        (None, None) => None,
        (Some(cert_pem), Some(key_pem)) => {
            validate_tls_pem_path(cert_pem)?;
            validate_tls_pem_path(key_pem)?;
            Some(TlsConfig {
                cert_pem: cert_pem.to_path_buf(),
                key_pem: key_pem.to_path_buf(),
            })
        }
        _ => return Err(invalid_api_input("api_tls")),
    };
    let addr_text = args.api_addr.as_deref().unwrap_or_default();
    let addr: SocketAddr = addr_text
        .parse()
        .map_err(|_| invalid_api_input("api_addr"))?;
    if tls.is_some() {
        // LAN TLS mode binds a unicast address only: the wildcard form
        // (including the IPv4-mapped IPv6 `::ffff:0.0.0.0`), multicast and
        // broadcast addresses are refused up front.
        if unspecified_bind(addr.ip()) || multicast_or_broadcast(addr.ip()) {
            return Err(invalid_api_input("api_addr"));
        }
    } else if !addr.ip().is_loopback() {
        return Err(invalid_api_input("api_addr"));
    }
    for origin in &args.api_allowed_origins {
        if !valid_origin(origin) {
            return Err(invalid_api_input("api_allowed_origin"));
        }
    }
    let audit_db = args.api_audit_db.clone().unwrap_or_default();
    let audit_text = audit_db
        .to_str()
        .ok_or_else(|| invalid_api_input("api_audit_db"))?;
    if audit_text.is_empty()
        || audit_text.len() > MAX_API_PATH_CHARS
        || audit_text.chars().any(char::is_control)
        || same_path(&audit_db, &args.db)
    {
        return Err(invalid_api_input("api_audit_db"));
    }
    let enrollment_token = read_secret_file(
        args.api_enrollment_token_file
            .as_deref()
            .unwrap_or_else(|| Path::new("")),
        "api_enrollment_token_file",
    )?;
    let owner_reauth_secret = read_secret_file(
        args.api_owner_reauth_file
            .as_deref()
            .unwrap_or_else(|| Path::new("")),
        "api_owner_reauth_file",
    )?;
    Ok(Some(ProductApiOptions {
        addr,
        allowed_origins: args.api_allowed_origins.clone(),
        audit_db,
        enrollment_token,
        owner_reauth_secret,
        write_enabled: args.api_write,
        tls,
    }))
}

/// With a provider route file every configured store, database, secret and PEM
/// path must be pairwise distinct, including the optional product-API paths.
fn validate_combined_paths(
    args: &ServeArgs,
    provider: &ProviderRouteConfig,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut paths: Vec<&Path> = vec![
        &args.db,
        &provider.vault_file,
        &provider.vault_passphrase_file,
        &provider.grant_store_file,
        &provider.broker_audit_db,
        &provider.capability_db,
    ];
    if let Some(ca) = &provider.ca_certificate_file {
        paths.push(ca);
    }
    for path in [
        &args.api_audit_db,
        &args.api_enrollment_token_file,
        &args.api_owner_reauth_file,
        &args.api_tls_cert,
        &args.api_tls_key,
    ]
    .into_iter()
    .flatten()
    {
        paths.push(path);
    }
    for (index, left) in paths.iter().enumerate() {
        for right in &paths[index + 1..] {
            if same_path(left, right) {
                return Err("invalid service input: provider_route".into());
            }
        }
    }
    Ok(())
}

pub fn serve_command(args: &ServeArgs) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let seed = match (&args.task, &args.goal) {
        (None, None) => None,
        (Some(task_id), Some(goal)) => Some(ServeSeed { task_id, goal }),
        _ => return Err("seed: --task and --goal must be given together".into()),
    };
    if !args.project_root.is_dir() {
        return Err("project root is not a directory".into());
    }
    let project_root = std::fs::canonicalize(&args.project_root)?;
    let worker = report_worker_binary(args.worker.as_ref())?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let provider_config = match (
        &args.provider_route,
        &args.base_url,
        &args.model,
        &args.model_version,
    ) {
        (Some(route_file), None, None, None) => {
            let config = load_provider_route(route_file, "service")?;
            validate_provider_route_paths(&config, &args.db, "service")?;
            Some(config)
        }
        (None, Some(_), Some(_), Some(_)) => None,
        _ => return Err("invalid service input: provider_route".into()),
    };
    let route_fields = match &provider_config {
        Some(config) => (
            config.base_url.clone(),
            config.model.clone(),
            config.model_version.clone(),
        ),
        None => (
            args.base_url.clone().unwrap_or_default(),
            args.model.clone().unwrap_or_default(),
            args.model_version.clone().unwrap_or_default(),
        ),
    };
    {
        // Validate every bounded service input before the API flags or any store/credential open.
        let placeholder = "http://127.0.0.1:1";
        let provisional = ServeRequest {
            project_id: &args.project,
            project_root: &project_root,
            report: &args.report,
            owner: &args.owner,
            lease_seconds: args.lease_seconds,
            tool_deadline_seconds: Some(args.tool_timeout_seconds),
            approve_read: args.approve_read,
            route: RunnerRoute {
                base_url: if provider_config.is_some() {
                    placeholder
                } else {
                    &route_fields.0
                },
                model_id: &route_fields.1,
                model_version: &route_fields.2,
                max_output_tokens: Some(args.max_output_tokens),
            },
            provider_auth: RunnerProviderAuth::LoopbackFixture,
            failover: None,
            approvals: None,
            seed: seed.clone(),
            poll_interval_millis: args.poll_millis,
            max_ticks: args.max_ticks,
            stop_file: args.stop_file.as_deref(),
            waiting_revalidation: Some(TaskRevalidation::all_clear()),
        };
        validate_serve_request(&provisional).map_err(|err| -> Box<dyn std::error::Error> {
            format!("invalid service input: {}", err.label()).into()
        })?;
    }
    let product_api = validate_product_api_args(args)?;
    if let Some(config) = &provider_config {
        validate_combined_paths(args, config)?;
    }
    // The write-capable service shares one process-local approval store between
    // the service loop (runner invocations) and the product-API approval routes.
    let approvals: Option<Arc<ApprovalStore>> = match &product_api {
        Some(options) if options.write_enabled => Some(Arc::new(ApprovalStore::new(Box::new(
            ArcClock(clock.clone()),
        )))),
        _ => None,
    };
    let route_passphrase = match &provider_config {
        Some(config) => Some(read_passphrase_file(
            &config.vault_passphrase_file,
            "service",
        )?),
        None => None,
    };
    let api_secret_values: Vec<String> = match &product_api {
        Some(options) => vec![
            options.enrollment_token.clone(),
            options.owner_reauth_secret.clone(),
        ],
        None => Vec::new(),
    };
    let mut redaction_secrets = api_secret_values.clone();
    if let Some(passphrase) = &route_passphrase {
        redaction_secrets.push(passphrase.clone());
    }
    let redactor = if redaction_secrets.is_empty() {
        Redactor::empty()
    } else {
        Redactor::new(redaction_secrets).map_err(|_| -> Box<dyn std::error::Error> {
            "invalid configured secret".to_string().into()
        })?
    };
    let api_audit = match &product_api {
        Some(options) => {
            let mut audit = AuditLog::open(&options.audit_db, clock.clone())
                .map_err(|err| format!("product API audit log failed: {err}"))?;
            audit.deny_secret_value(options.enrollment_token.clone());
            audit.deny_secret_value(options.owner_reauth_secret.clone());
            if let Some(passphrase) = &route_passphrase {
                audit.deny_secret_value(passphrase.clone());
            }
            Some(Arc::new(audit))
        }
        None => None,
    };
    let provider_auth = match &provider_config {
        Some(config) => prepare_provider_auth(
            config,
            route_passphrase.as_deref().unwrap_or_default(),
            &api_secret_values,
            clock.clone(),
            redactor.clone(),
            approvals.clone(),
        )?,
        None => RunnerProviderAuth::LoopbackFixture,
    };
    // A version-2 route file adds the operator failover routes, forwarded to
    // every tick and to the revalidated wake of due `waiting_for_quota` tasks.
    let failover_config = provider_config
        .as_ref()
        .and_then(|config| config.failover.as_ref());
    let failover_routes = failover_config
        .map(failover_runner_routes)
        .unwrap_or_default();
    let failover_candidates = match (failover_config, &provider_auth) {
        (Some(config), RunnerProviderAuth::BrokerHttps { gate, .. }) => {
            failover_candidates_from_gate(config, gate.as_ref())
        }
        _ => Vec::new(),
    };
    let route_requirements = failover_config
        .map(failover_requirements)
        .unwrap_or_default();
    let failover = failover_config.map(|config| {
        runner_failover(
            config,
            &failover_candidates,
            &route_requirements,
            &failover_routes,
        )
    });
    let mut request = ServeRequest {
        project_id: &args.project,
        project_root: &project_root,
        report: &args.report,
        owner: &args.owner,
        lease_seconds: args.lease_seconds,
        tool_deadline_seconds: Some(args.tool_timeout_seconds),
        approve_read: args.approve_read,
        route: RunnerRoute {
            base_url: &route_fields.0,
            model_id: &route_fields.1,
            model_version: &route_fields.2,
            max_output_tokens: Some(args.max_output_tokens),
        },
        provider_auth,
        failover,
        approvals: None,
        seed,
        poll_interval_millis: args.poll_millis,
        max_ticks: args.max_ticks,
        stop_file: args.stop_file.as_deref(),
        waiting_revalidation: Some(TaskRevalidation::all_clear()),
    };
    request.approvals = approvals.as_deref();
    // Reject every invalid input and unbound project root before opening or migrating the database.
    validate_serve_request(&request).map_err(|err| -> Box<dyn std::error::Error> {
        format!("invalid service input: {}", err.label()).into()
    })?;
    let mut random = SystemRandom;
    let mut orch = Orchestrator::open(&args.db, clock.as_ref(), &mut random)?;
    // The write-capable service attaches the durable SQLite-backed approval
    // store over the same migrated database before any request or tick, so
    // pending approvals and owner decisions survive a full service restart.
    if let Some(store) = approvals.as_ref() {
        store.attach_durable(&args.db, redactor.clone()).map_err(
            |err| -> Box<dyn std::error::Error> {
                format!("product API approval store failed: {}", err.label()).into()
            },
        )?;
    }
    let mut api_server = match (&product_api, api_audit) {
        (Some(options), Some(audit)) => {
            let product_db = Database::open_migrated(&args.db, clock.as_ref(), &mut random)?;
            let product: Arc<dyn ProductDataSource> = Arc::new(StorageProductData::new(product_db));
            let config = RemoteConfig {
                mode: Some(if options.tls.is_some() {
                    BindMode::Lan
                } else {
                    BindMode::Loopback
                }),
                bind_addr: Some(options.addr),
                tls: options.tls.clone(),
                trusted_proxies: vec![],
                allowed_hosts: vec![],
                allowed_origins: options.allowed_origins.clone(),
                allowed_projects: vec![args.project.clone()],
                product_read_only: !options.write_enabled,
                socket_path: None,
                allow_wildcard_with_tls: false,
            };
            let server = if options.write_enabled {
                let control_db = Database::open_migrated(&args.db, clock.as_ref(), &mut random)?;
                let mut control =
                    StorageProductControl::new(control_db, clock.clone(), redactor.clone());
                if let Some(store) = approvals.as_ref() {
                    control = control.with_approvals(Arc::clone(store));
                }
                let control: Arc<dyn ProductControlSource> = Arc::new(control);
                start_server_with_product_api(
                    config,
                    clock.clone(),
                    audit,
                    redactor.clone(),
                    options.owner_reauth_secret.clone(),
                    options.enrollment_token.clone(),
                    product,
                    Some(control),
                    approvals.as_ref().map(|store| {
                        Arc::new(ApprovalStoreSource::new(Arc::clone(store)))
                            as Arc<dyn ProductApprovalSource>
                    }),
                )
            } else {
                start_server_with_product_data(
                    config,
                    clock.clone(),
                    audit,
                    redactor.clone(),
                    options.owner_reauth_secret.clone(),
                    options.enrollment_token.clone(),
                    product,
                )
            }
            .map_err(|err| format!("product API startup failed: {err}"))?;
            let address = server.address().map(|addr| addr.to_string()).ok_or_else(
                || -> Box<dyn std::error::Error> {
                    "product API address unavailable".to_string().into()
                },
            )?;
            let ready = ProductApiReadyLine {
                contract_version: RUNNER_CONTRACT_VERSION,
                kind: PRODUCT_API_READY_KIND,
                address,
            };
            println!("{}", serde_json::to_string(&ready)?);
            Some(server)
        }
        _ => None,
    };
    let mut job_factory = || report_job(&worker, &project_root, &args.report);
    let sink_failed = std::cell::Cell::new(false);
    let mut on_tick = |current: &ServeTick| match serde_json::to_string(current) {
        Ok(line) => println!("{line}"),
        Err(_) => sink_failed.set(true),
    };
    let loop_result = serve_loop(
        &mut orch,
        &request,
        &mut job_factory,
        clock.clone(),
        &redactor,
        &mut on_tick,
    );
    if let Some(server) = api_server.take() {
        server.shutdown();
    }
    let summary = loop_result.map_err(|err| -> Box<dyn std::error::Error> {
        format!("service loop failed: {}", err.label()).into()
    })?;
    if sink_failed.get() {
        return Err("tick serialization failed".into());
    }
    println!("{}", serde_json::to_string(&summary)?);
    Ok(match summary.stop_reason {
        "tick_limit" | "stop_requested" => ExitCode::SUCCESS,
        _ => ExitCode::from(1),
    })
}
