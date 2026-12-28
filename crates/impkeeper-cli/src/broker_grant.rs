//! Durable WP02 broker grant administration command (`broker-grant`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Args;
use impkeeper_core::clock::SystemClock;
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{
    Broker, Grant, GrantStore, record_grant_created, record_grant_revoked,
};
use serde_json::{Value, json};

use crate::provider_route::{readable_regular_file, same_path, writable_store_path};

const MAX_GRANT_FILE_BYTES: usize = 16 * 1024;
const GRANT_KEYS: [&str; 15] = [
    "id",
    "credential_ref",
    "project_id",
    "agent",
    "tool",
    "operation",
    "target",
    "task_id",
    "workflow",
    "expires_at",
    "one_time",
    "approval_id",
    "created_at",
    "revoked",
    "consumed",
];
const TARGET_KEYS: [&str; 4] = [
    "allowed_hosts",
    "allowed_ports",
    "allowed_path_prefix",
    "allowed_resolved_ips",
];

#[derive(Debug, Args)]
pub struct BrokerGrantArgs {
    /// Durable grant store SQLite file.
    #[arg(long)]
    pub store: PathBuf,
    /// Broker audit log SQLite file.
    #[arg(long)]
    pub audit_db: PathBuf,
    /// Add one grant from a strict JSON grant file.
    #[arg(long)]
    pub add: Option<PathBuf>,
    /// Revoke a stored grant id.
    #[arg(long)]
    pub revoke: Option<String>,
    /// List the stored grants.
    #[arg(long)]
    pub list: bool,
}

fn invalid(message: &'static str) -> Box<dyn std::error::Error> {
    message.into()
}

fn reject_unknown_keys(
    value: &Value,
    allowed: &[&str],
    label: &'static str,
) -> Result<(), Box<dyn std::error::Error>> {
    let object = value.as_object().ok_or_else(|| invalid(label))?;
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid(label));
    }
    Ok(())
}

fn parse_grant_file(path: &Path) -> Result<Grant, Box<dyn std::error::Error>> {
    if !readable_regular_file(path) {
        return Err(invalid("broker grant file is invalid"));
    }
    let metadata = std::fs::metadata(path).map_err(|_| invalid("broker grant file is invalid"))?;
    if metadata.len() > MAX_GRANT_FILE_BYTES as u64 {
        return Err(invalid("broker grant file is invalid"));
    }
    let raw = std::fs::read_to_string(path).map_err(|_| invalid("broker grant file is invalid"))?;
    let value: Value =
        serde_json::from_str(&raw).map_err(|_| invalid("broker grant file is invalid"))?;
    reject_unknown_keys(&value, &GRANT_KEYS, "broker grant file is invalid")?;
    if let Some(target) = value.get("target") {
        reject_unknown_keys(target, &TARGET_KEYS, "broker grant file is invalid")?;
    }
    let grant: Grant =
        serde_json::from_value(value).map_err(|_| invalid("broker grant file is invalid"))?;
    Broker::add_grant(grant.clone()).map_err(|_| invalid("broker grant is invalid"))?;
    Ok(grant)
}

fn open(
    store: &Path,
    audit_db: &Path,
) -> Result<(AuditLog, GrantStore), Box<dyn std::error::Error>> {
    let clock: Arc<dyn impkeeper_core::clock::Clock> = Arc::new(SystemClock);
    let audit =
        AuditLog::open(audit_db, clock).map_err(|_| invalid("broker grant audit log failed"))?;
    let store = GrantStore::open(store).map_err(|_| invalid("broker grant store failed"))?;
    Ok((audit, store))
}

/// Stores one validated grant; an existing id is refused.
pub(crate) fn add(
    store: &Path,
    audit_db: &Path,
    grant: Grant,
) -> Result<Value, Box<dyn std::error::Error>> {
    let (audit, store) = open(store, audit_db)?;
    if store
        .get(&grant.id)
        .map_err(|_| invalid("broker grant store failed"))?
        .is_some()
    {
        return Err("broker grant id already exists".into());
    }
    // Audit before the durable mutation: an audit failure leaves no new authority.
    record_grant_created(&audit, &grant).map_err(|_| invalid("broker grant audit failed"))?;
    store
        .insert(&grant)
        .map_err(|_| invalid("broker grant store failed"))?;
    Ok(json!({ "grant": grant }))
}

pub fn run(args: &BrokerGrantArgs) -> Result<Value, Box<dyn std::error::Error>> {
    let actions = usize::from(args.add.is_some())
        + usize::from(args.revoke.is_some())
        + usize::from(args.list);
    if actions != 1 {
        return Err("broker-grant: choose exactly one of --add, --revoke or --list".into());
    }
    if !writable_store_path(&args.store)
        || !writable_store_path(&args.audit_db)
        || same_path(&args.store, &args.audit_db)
    {
        return Err(invalid("broker grant store paths are invalid"));
    }
    // Parse and validate the grant file before creating or migrating any store.
    let parsed_grant = match &args.add {
        Some(file) => Some(parse_grant_file(file)?),
        None => None,
    };
    if let Some(grant) = parsed_grant {
        return add(&args.store, &args.audit_db, grant);
    }
    let (audit, store) = open(&args.store, &args.audit_db)?;
    if let Some(id) = &args.revoke {
        if id.is_empty() {
            return Err("broker-grant: --revoke requires a grant id".into());
        }
        let grant = store
            .get(id)
            .map_err(|_| invalid("broker grant store failed"))?
            .ok_or_else(|| invalid("broker grant not found"))?;
        record_grant_revoked(&audit, &grant).map_err(|_| invalid("broker grant audit failed"))?;
        store
            .revoke(id)
            .map_err(|_| invalid("broker grant store failed"))?;
        return Ok(json!({ "revoked": id }));
    }
    let grants = store
        .list()
        .map_err(|_| invalid("broker grant store failed"))?;
    Ok(json!({ "grants": grants }))
}
