//! `impkeeper provider-consent catalog|grant|revoke|list`: operator catalog
//! and consent seeding of the WP03 capability registry used by the
//! `--provider-route` file (runner contract version 21, ADR 0139).

use std::path::PathBuf;
use std::sync::Arc;

use clap::{Args, Subcommand};
use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_providers::capability::{
    CapabilityRegistry, ConsentDecision, ModelCapabilities, ModelDescriptor,
    validate_disclosure_profile,
};
use impkeeper_providers::contract::{Modality, ProviderKind};
use impkeeper_security::audit::{AuditAction, AuditInput, AuditLog};
use impkeeper_security::disclosure::{DisclosureProfile, UNKNOWN};
use serde_json::{Value, json};

use crate::provider_route::valid_cli_path;
use crate::vault_command::{
    creatable_or_regular, existing_regular, separate_store_paths, valid_token,
};

/// The only provider kind an operator route file accepts.
const PROVIDER: ProviderKind = ProviderKind::OpenAiCompatible;
const MAX_MODEL_BYTES: usize = 128;
const MAX_NOTE_CHARS: usize = 256;
/// Largest capability database the read and consent paths open.
const MAX_CAPABILITY_DB_BYTES: u64 = 256 * 1024 * 1024;
const CATALOG_SOURCE: &str = "operator-catalog";
const ROUTE_PERMISSION_STATUS: &str = "operator_catalogued";
const AUDIT_TARGET: &str = "provider_consent";

#[derive(Debug, Args)]
pub struct ProviderConsentArgs {
    #[command(subcommand)]
    pub command: ProviderConsentCommand,
}

#[derive(Debug, Subcommand)]
pub enum ProviderConsentCommand {
    /// Register the official `openai_compatible` account route and catalog one model.
    Catalog(ConsentChangeArgs),
    /// Record consent `enabled` for a catalogued model.
    Grant(ConsentChangeArgs),
    /// Record consent `declined` for a model.
    Revoke(ConsentChangeArgs),
    /// Record the sourced terms of a catalogued model; what is omitted is `unknown`.
    Disclose(DisclosureArgs),
    /// List catalogued models and recorded consent decisions.
    List(ConsentListArgs),
}

#[derive(Debug, Args)]
pub struct DisclosureArgs {
    #[command(flatten)]
    pub route: ConsentChangeArgs,
    /// Region or residency of processing.
    #[arg(long, default_value = UNKNOWN)]
    pub region: String,
    /// Retention of requests and replies.
    #[arg(long, default_value = UNKNOWN)]
    pub retention: String,
    /// Training use: `none`, `used` or `unknown`.
    #[arg(long, default_value = UNKNOWN)]
    pub training_use: String,
    /// Where the terms were read.
    #[arg(long, default_value = UNKNOWN)]
    pub source: String,
    /// Date of the source, `YYYY-MM-DD`.
    #[arg(long, default_value = UNKNOWN)]
    pub source_date: String,
}

#[derive(Debug, Args)]
pub struct ConsentChangeArgs {
    /// WP03 capability registry SQLite file (`catalog` creates it when absent).
    #[arg(long)]
    pub capability_db: PathBuf,
    /// Hash-chained audit SQLite database (created when absent).
    #[arg(long)]
    pub audit_db: PathBuf,
    /// Provider account id of the route file (`account_id`).
    #[arg(long)]
    pub account_id: String,
    /// Model id of the route file (`model`).
    #[arg(long)]
    pub model: String,
    /// Model version of the route file (`model_version`).
    #[arg(long)]
    pub model_version: String,
    /// Operator identifier recorded in the audit row.
    #[arg(long)]
    pub actor: String,
    /// Bounded operator note recorded in the audit row.
    #[arg(long)]
    pub note: String,
}

#[derive(Debug, Args)]
pub struct ConsentListArgs {
    /// Existing WP03 capability registry SQLite file.
    #[arg(long)]
    pub capability_db: PathBuf,
}

type CliResult<T> = Result<T, Box<dyn std::error::Error>>;

fn invalid(field: &str) -> Box<dyn std::error::Error> {
    format!("invalid provider-consent input: {field}").into()
}

fn fixed(label: &'static str) -> Box<dyn std::error::Error> {
    label.into()
}

/// Model id/version rule shared with the runner: 1..=128 bytes without
/// whitespace or control characters.
fn valid_model_text(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_MODEL_BYTES
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn valid_note(note: &str) -> bool {
    !note.trim().is_empty()
        && note.chars().count() <= MAX_NOTE_CHARS
        && !note.chars().any(char::is_control)
}

fn clock() -> Arc<dyn Clock> {
    Arc::new(SystemClock)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Catalog,
    Grant,
    Revoke,
}

impl Change {
    fn audit_change(self) -> &'static str {
        match self {
            Self::Catalog => "provider_catalog_requested",
            Self::Grant => "model_consent_grant_requested",
            Self::Revoke => "model_consent_revoke_requested",
        }
    }
}

pub fn run(args: &ProviderConsentArgs) -> CliResult<Value> {
    match &args.command {
        ProviderConsentCommand::Catalog(change) => run_change(change, Change::Catalog),
        ProviderConsentCommand::Grant(change) => run_change(change, Change::Grant),
        ProviderConsentCommand::Revoke(change) => run_change(change, Change::Revoke),
        ProviderConsentCommand::Disclose(disclose) => run_disclose(disclose),
        ProviderConsentCommand::List(list) => run_list(list),
    }
}

fn validate_change(args: &ConsentChangeArgs, change: Change) -> CliResult<()> {
    let capability_ok = match change {
        Change::Catalog => {
            creatable_or_regular(&args.capability_db)
                && (!args.capability_db.exists()
                    || existing_regular(&args.capability_db, MAX_CAPABILITY_DB_BYTES))
        }
        Change::Grant | Change::Revoke => {
            existing_regular(&args.capability_db, MAX_CAPABILITY_DB_BYTES)
        }
    };
    if !capability_ok {
        return Err(invalid("capability_db"));
    }
    if !creatable_or_regular(&args.audit_db) {
        return Err(invalid("audit_db"));
    }
    if let Err(field) = separate_store_paths(
        &[],
        &[
            ("capability_db", &args.capability_db),
            ("audit_db", &args.audit_db),
        ],
    ) {
        return Err(invalid(field));
    }
    if !valid_token(&args.account_id) {
        return Err(invalid("account_id"));
    }
    if !valid_model_text(&args.model) {
        return Err(invalid("model"));
    }
    if !valid_model_text(&args.model_version) {
        return Err(invalid("model_version"));
    }
    if !valid_token(&args.actor) {
        return Err(invalid("actor"));
    }
    if !valid_note(&args.note) {
        return Err(invalid("note"));
    }
    Ok(())
}

fn entry(args: &ConsentChangeArgs, catalogued: bool, consent: Option<ConsentDecision>) -> Value {
    json!({
        "provider": PROVIDER.as_str(),
        "account_id": args.account_id,
        "model": args.model,
        "model_version": args.model_version,
        "catalogued": catalogued,
        "consent": consent.map(ConsentDecision::as_str),
    })
}

/// Audit-first with in-transaction chain verification: a failed or broken
/// audit leaves the registry unchanged.
fn audit_intent(args: &ConsentChangeArgs, detail: Value) -> CliResult<()> {
    let audit = AuditLog::open(&args.audit_db, clock())
        .map_err(|_| fixed("provider consent audit failed"))?;
    audit
        .append_verified_excluding(
            AuditInput {
                project_id: None,
                actor: args.actor.clone(),
                action: AuditAction::PolicyChange,
                target: AUDIT_TARGET.into(),
                outcome: "intent".into(),
                detail,
            },
            &[],
        )
        .map(drop)
        .map_err(|_| fixed("provider consent audit failed"))
}

fn run_disclose(args: &DisclosureArgs) -> CliResult<Value> {
    let route = &args.route;
    validate_change(route, Change::Grant)?;
    let profile = DisclosureProfile {
        region: args.region.clone(),
        retention: args.retention.clone(),
        training_use: args.training_use.clone(),
        source: args.source.clone(),
        source_date: args.source_date.clone(),
    };
    validate_disclosure_profile(&profile).map_err(invalid)?;
    // Field names only: the values stay out of the audit row.
    let known: Vec<&str> = [
        ("region", &profile.region),
        ("retention", &profile.retention),
        ("training_use", &profile.training_use),
        ("source", &profile.source),
        ("source_date", &profile.source_date),
    ]
    .into_iter()
    .filter(|(_, value)| value.as_str() != UNKNOWN)
    .map(|(field, _)| field)
    .collect();
    audit_intent(
        route,
        json!({
            "change": "disclosure_profile_requested",
            "provider": PROVIDER.as_str(),
            "account_id": route.account_id,
            "model_id": route.model,
            "model_version": route.model_version,
            "known_fields": known,
            "note": route.note,
        }),
    )?;
    let registry_failed = |_| {
        fixed(
            "provider consent registry write not confirmed; inspect current state before retrying",
        )
    };
    let recorded = CapabilityRegistry::open_existing(&route.capability_db, clock())
        .map_err(registry_failed)?
        .record_disclosure_profile(
            PROVIDER,
            &route.account_id,
            &route.model,
            &route.model_version,
            &profile,
        )
        .map_err(registry_failed)?;
    if !recorded {
        return Err(fixed("provider consent model not catalogued"));
    }
    Ok(json!({
        "provider": PROVIDER.as_str(),
        "account_id": route.account_id,
        "model": route.model,
        "model_version": route.model_version,
        "known_fields": known,
    }))
}

fn run_change(args: &ConsentChangeArgs, change: Change) -> CliResult<Value> {
    // Every input is validated before any file is opened or created.
    validate_change(args, change)?;
    let detail = json!({
        "change": change.audit_change(),
        "provider": PROVIDER.as_str(),
        "account_id": args.account_id,
        "model_id": args.model,
        "model_version": args.model_version,
        "note": args.note,
    });
    audit_intent(args, detail)?;
    let registry_failed = |_| {
        fixed(
            "provider consent registry write not confirmed; inspect current state before retrying",
        )
    };
    let registry = match change {
        Change::Catalog => CapabilityRegistry::open(&args.capability_db, clock()),
        Change::Grant | Change::Revoke => {
            CapabilityRegistry::open_existing(&args.capability_db, clock())
        }
    }
    .map_err(registry_failed)?;
    match change {
        Change::Catalog => {
            let consent = registry
                .catalog_operator_model(
                    &ModelDescriptor {
                        provider: PROVIDER,
                        account_id: args.account_id.clone(),
                        model_id: args.model.clone(),
                        model_version: args.model_version.clone(),
                        capabilities: ModelCapabilities {
                            streaming: true,
                            tools: true,
                            modalities: vec![Modality::Text],
                            ..ModelCapabilities::default()
                        },
                    },
                    CATALOG_SOURCE,
                    ROUTE_PERMISSION_STATUS,
                )
                .map_err(registry_failed)?;
            Ok(entry(args, true, consent))
        }
        Change::Grant | Change::Revoke => {
            let decision = if change == Change::Grant {
                ConsentDecision::Enabled
            } else {
                ConsentDecision::Declined
            };
            let record = registry
                .decide_operator_consent(
                    PROVIDER,
                    &args.account_id,
                    &args.model,
                    &args.model_version,
                    decision,
                )
                .map_err(registry_failed)?
                .ok_or_else(|| fixed("provider consent model not catalogued"))?;
            Ok(entry(args, record.catalogued, record.consent))
        }
    }
}

fn run_list(args: &ConsentListArgs) -> CliResult<Value> {
    if !valid_cli_path(&args.capability_db)
        || !existing_regular(&args.capability_db, MAX_CAPABILITY_DB_BYTES)
    {
        return Err(invalid("capability_db"));
    }
    if let Err(field) = separate_store_paths(&[], &[("capability_db", &args.capability_db)]) {
        return Err(invalid(field));
    }
    let registry = CapabilityRegistry::open_read_only(&args.capability_db, clock())
        .map_err(|_| fixed("provider consent registry failed"))?;
    let models: Vec<Value> = registry
        .consent_overview()
        .map_err(|_| fixed("provider consent registry failed"))?
        .into_iter()
        .map(|record| {
            json!({
                "provider": record.provider.as_str(),
                "account_id": record.account_id,
                "model": record.model_id,
                "model_version": record.model_version,
                "catalogued": record.catalogued,
                "consent": record.consent.map(ConsentDecision::as_str),
                "decided_at": record.decided_at,
            })
        })
        .collect();
    Ok(json!({ "models": models }))
}
