use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;
#[cfg(test)]
use std::sync::MutexGuard;
use std::sync::{Arc, Mutex};

use impkeeper_core::clock::Clock;
use impkeeper_security::disclosure::DisclosureProfile;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::contract::{
    Effort, Modality, ProviderKind, ProviderRequest, RequestValidationError, ResponseFormat,
    RouteClass,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    Documented,
    Advertised,
    Tested,
    Observed,
    Overridden,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructuredOutputSupport {
    None,
    JsonObject,
    JsonSchema,
}

impl StructuredOutputSupport {
    fn supports(self, required: Self) -> bool {
        match required {
            Self::None => true,
            Self::JsonObject => matches!(self, Self::JsonObject | Self::JsonSchema),
            Self::JsonSchema => matches!(self, Self::JsonSchema),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelCapabilities {
    pub streaming: bool,
    pub tools: bool,
    pub structured_outputs: StructuredOutputSupport,
    pub modalities: Vec<Modality>,
    pub effort_levels: Vec<Effort>,
    pub context_tokens: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub caching: bool,
    pub usage_reporting: bool,
    pub quota_reporting: bool,
    pub input_price_per_million: Option<f64>,
    pub output_price_per_million: Option<f64>,
    pub price_currency: Option<String>,
    pub experimental: bool,
    pub lifecycle: Option<String>,
    #[serde(default)]
    pub provenance: BTreeMap<String, Provenance>,
}

impl Default for ModelCapabilities {
    fn default() -> Self {
        Self {
            streaming: false,
            tools: false,
            structured_outputs: StructuredOutputSupport::None,
            modalities: Vec::new(),
            effort_levels: Vec::new(),
            context_tokens: None,
            max_output_tokens: None,
            caching: false,
            usage_reporting: false,
            quota_reporting: false,
            input_price_per_million: None,
            output_price_per_million: None,
            price_currency: None,
            experimental: false,
            lifecycle: None,
            provenance: BTreeMap::new(),
        }
    }
}

impl ModelCapabilities {
    pub fn provenance_of(&self, field: &str) -> Provenance {
        self.provenance
            .get(field)
            .copied()
            .unwrap_or(Provenance::Unknown)
    }

    pub fn with_provenance(mut self, field: &str, provenance: Provenance) -> Self {
        self.provenance.insert(field.to_string(), provenance);
        self
    }

    pub fn with_all_provenance(mut self, provenance: Provenance) -> Self {
        for field in [
            "streaming",
            "tools",
            "structured_outputs",
            "modalities",
            "effort_levels",
            "context_tokens",
            "max_output_tokens",
            "caching",
            "usage_reporting",
            "quota_reporting",
            "price",
            "experimental",
            "lifecycle",
        ] {
            self.provenance.insert(field.to_string(), provenance);
        }
        self
    }

    /// Fixture baseline derived from the WP00 provider matrix. Model-specific
    /// limits and price stay unknown until a catalog snapshot or probe fills
    /// them.
    pub fn fixture_for(provider: ProviderKind) -> Self {
        let all_efforts = vec![
            Effort::Minimal,
            Effort::Low,
            Effort::Medium,
            Effort::High,
            Effort::ExtraHigh,
            Effort::Adaptive,
        ];
        let mut caps = match provider {
            ProviderKind::OpenAi => Self {
                streaming: true,
                tools: true,
                structured_outputs: StructuredOutputSupport::JsonSchema,
                modalities: vec![Modality::Text, Modality::Image],
                effort_levels: all_efforts,
                caching: true,
                usage_reporting: true,
                quota_reporting: true,
                ..Self::default()
            },
            ProviderKind::Anthropic => Self {
                streaming: true,
                tools: true,
                structured_outputs: StructuredOutputSupport::JsonSchema,
                modalities: vec![Modality::Text, Modality::Image],
                effort_levels: all_efforts,
                caching: true,
                usage_reporting: true,
                quota_reporting: true,
                ..Self::default()
            },
            ProviderKind::Gemini => Self {
                streaming: true,
                tools: true,
                structured_outputs: StructuredOutputSupport::JsonSchema,
                modalities: vec![
                    Modality::Text,
                    Modality::Image,
                    Modality::Audio,
                    Modality::Video,
                ],
                effort_levels: all_efforts,
                caching: true,
                usage_reporting: true,
                quota_reporting: true,
                ..Self::default()
            },
            ProviderKind::Mistral => Self {
                streaming: true,
                tools: true,
                structured_outputs: StructuredOutputSupport::JsonSchema,
                modalities: vec![Modality::Text],
                effort_levels: all_efforts,
                caching: true,
                usage_reporting: true,
                quota_reporting: true,
                ..Self::default()
            },
            ProviderKind::Kimi => Self {
                streaming: true,
                tools: true,
                structured_outputs: StructuredOutputSupport::JsonSchema,
                modalities: vec![Modality::Text],
                effort_levels: all_efforts,
                caching: true,
                usage_reporting: true,
                quota_reporting: true,
                ..Self::default()
            },
            ProviderKind::DeepSeek => Self {
                streaming: true,
                tools: true,
                structured_outputs: StructuredOutputSupport::JsonObject,
                modalities: vec![Modality::Text],
                effort_levels: all_efforts,
                caching: true,
                usage_reporting: true,
                quota_reporting: true,
                ..Self::default()
            },
            ProviderKind::OllamaLocal => Self {
                streaming: true,
                tools: true,
                structured_outputs: StructuredOutputSupport::JsonSchema,
                modalities: vec![Modality::Text],
                effort_levels: all_efforts,
                caching: false,
                usage_reporting: true,
                quota_reporting: false,
                ..Self::default()
            },
            ProviderKind::OpenAiCompatible => Self::default(),
            ProviderKind::GeminiExperimental => Self {
                streaming: true,
                tools: true,
                structured_outputs: StructuredOutputSupport::JsonSchema,
                modalities: vec![Modality::Text],
                effort_levels: all_efforts,
                caching: false,
                usage_reporting: true,
                quota_reporting: false,
                experimental: true,
                ..Self::default()
            },
            ProviderKind::Laya | ProviderKind::Jev => Self {
                structured_outputs: StructuredOutputSupport::JsonObject,
                modalities: vec![Modality::Text],
                usage_reporting: true,
                quota_reporting: true,
                ..Self::default()
            },
        };
        caps = caps.with_all_provenance(Provenance::Documented);
        // Effort wire mapping is a normalized fixture contract to verify live.
        caps = caps.with_provenance("effort_levels", Provenance::Advertised);
        // Model-specific limits/prices remain unknown rather than invented.
        for field in ["context_tokens", "max_output_tokens", "price", "lifecycle"] {
            caps = caps.with_provenance(field, Provenance::Unknown);
        }
        if provider == ProviderKind::OpenAiCompatible {
            caps = ModelCapabilities {
                provenance: BTreeMap::from([("all".to_string(), Provenance::Unknown)]),
                ..caps
            };
        }
        if provider == ProviderKind::GeminiExperimental {
            caps = caps.with_provenance("experimental", Provenance::Advertised);
        }
        caps
    }

    /// Merge declared and probed capabilities. Only fields explicitly labelled
    /// by the probe override the declared snapshot, and they become Observed.
    pub fn merge_probed(&self, probed: &ModelCapabilities) -> Self {
        let mut out = self.clone();
        let apply = |field: &str, out: &mut ModelCapabilities| {
            if probed.provenance.contains_key(field) {
                let provenance = match probed.provenance_of(field) {
                    Provenance::Tested => Provenance::Tested,
                    _ => Provenance::Observed,
                };
                out.provenance.insert(field.to_string(), provenance);
                true
            } else {
                false
            }
        };
        if apply("streaming", &mut out) {
            out.streaming = probed.streaming;
        }
        if apply("tools", &mut out) {
            out.tools = probed.tools;
        }
        if apply("structured_outputs", &mut out) {
            out.structured_outputs = probed.structured_outputs;
        }
        if apply("modalities", &mut out) {
            out.modalities = probed.modalities.clone();
        }
        if apply("effort_levels", &mut out) {
            out.effort_levels = probed.effort_levels.clone();
        }
        if apply("context_tokens", &mut out) {
            out.context_tokens = probed.context_tokens;
        }
        if apply("max_output_tokens", &mut out) {
            out.max_output_tokens = probed.max_output_tokens;
        }
        if apply("caching", &mut out) {
            out.caching = probed.caching;
        }
        if apply("usage_reporting", &mut out) {
            out.usage_reporting = probed.usage_reporting;
        }
        if apply("quota_reporting", &mut out) {
            out.quota_reporting = probed.quota_reporting;
        }
        if apply("price", &mut out) {
            out.input_price_per_million = probed.input_price_per_million;
            out.output_price_per_million = probed.output_price_per_million;
            out.price_currency = probed.price_currency.clone();
        }
        if apply("experimental", &mut out) {
            out.experimental = probed.experimental;
        }
        if apply("lifecycle", &mut out) {
            out.lifecycle = probed.lifecycle.clone();
        }
        out
    }

    /// Validate a normalized request against this capability snapshot before
    /// any credential or network access.
    pub fn validate_request(
        &self,
        request: &ProviderRequest,
    ) -> Result<(), RequestValidationError> {
        if request.stream && !self.streaming {
            return Err(RequestValidationError::UnsupportedFeature(
                "streaming".into(),
            ));
        }
        if !request.tools.is_empty() && !self.tools {
            return Err(RequestValidationError::UnsupportedFeature("tools".into()));
        }
        match &request.response_format {
            ResponseFormat::Text => {}
            ResponseFormat::JsonObject => {
                if !self
                    .structured_outputs
                    .supports(StructuredOutputSupport::JsonObject)
                {
                    return Err(RequestValidationError::UnsupportedFeature(
                        "structured_outputs:json_object".into(),
                    ));
                }
            }
            ResponseFormat::JsonSchema { .. } => {
                if !self
                    .structured_outputs
                    .supports(StructuredOutputSupport::JsonSchema)
                {
                    return Err(RequestValidationError::UnsupportedFeature(
                        "structured_outputs:json_schema".into(),
                    ));
                }
            }
        }
        if let Some(effort) = request.effort
            && !self.effort_levels.contains(&effort)
        {
            return Err(RequestValidationError::UnsupportedEffort);
        }
        for modality in &request.modalities {
            if *modality != Modality::Text && !self.modalities.contains(modality) {
                return Err(RequestValidationError::UnsupportedFeature(format!(
                    "modality:{}",
                    match modality {
                        Modality::Text => "text",
                        Modality::Image => "image",
                        Modality::Audio => "audio",
                        Modality::Video => "video",
                    }
                )));
            }
        }
        if let (Some(requested), Some(limit)) = (request.max_output_tokens, self.max_output_tokens)
            && u64::from(requested) > limit
        {
            return Err(RequestValidationError::UnsupportedFeature(
                "max_output_tokens limit exceeded".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelDescriptor {
    pub provider: ProviderKind,
    pub account_id: String,
    pub model_id: String,
    pub model_version: String,
    pub capabilities: ModelCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelNotification {
    pub provider: ProviderKind,
    pub account_id: String,
    pub model_id: String,
    pub model_version: String,
    pub source: String,
    pub price_known: bool,
    pub experimental: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshOutcome {
    pub failed_reason: Option<String>,
    pub snapshots_recorded: usize,
    pub new_notifications: Vec<ModelNotification>,
    pub catalog_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentDecision {
    Enabled,
    NotNow,
    Declined,
}

impl ConsentDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::NotNow => "not_now",
            Self::Declined => "declined",
        }
    }
}

impl FromStr for ConsentDecision {
    type Err = RegistryError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "enabled" => Ok(Self::Enabled),
            "not_now" => Ok(Self::NotNow),
            "declined" => Ok(Self::Declined),
            other => Err(RegistryError::InvalidValue(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectConstraints {
    pub project_id: String,
    pub local_only: bool,
    pub allowed_providers: Option<Vec<ProviderKind>>,
    pub pinned_model_id: Option<String>,
    pub pinned_model_version: Option<String>,
    pub spending_limit_eur: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRouteRecord {
    pub provider: ProviderKind,
    pub account_id: String,
    pub route_class: RouteClass,
    pub experimental_opt_in: bool,
    pub permission_status: String,
    pub recorded_at: i64,
}

/// Runtime gate used by the provider client. Every failure path returns a
/// deny/false/None result so callers fail closed.
pub trait ProviderRuntimeGate: Send + Sync {
    fn is_model_enabled(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> bool;
    fn experimental_opt_in(&self, provider: ProviderKind, account_id: &str) -> bool;
    fn project_constraints(&self, project_id: &str) -> Option<ProjectConstraints>;
    /// The recorded terms of a route model. `None` carries no project data.
    fn disclosure_profile(
        &self,
        _provider: ProviderKind,
        _account_id: &str,
        _model_id: &str,
        _model_version: &str,
    ) -> Option<DisclosureProfile> {
        None
    }
}

#[derive(Debug, Default)]
pub struct DenyAllGate;

impl ProviderRuntimeGate for DenyAllGate {
    fn is_model_enabled(
        &self,
        _provider: ProviderKind,
        _account_id: &str,
        _model_id: &str,
        _model_version: &str,
    ) -> bool {
        false
    }

    fn experimental_opt_in(&self, _provider: ProviderKind, _account_id: &str) -> bool {
        false
    }

    fn project_constraints(&self, _project_id: &str) -> Option<ProjectConstraints> {
        None
    }
}

#[derive(Debug, Error)]
pub enum RegistryError {
    #[error("provider registry storage error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("provider registry migration error: {0}")]
    Migration(String),
    #[error("provider registry serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("invalid registry value: {0}")]
    InvalidValue(String),
}

/// Bounds a profile and refuses values shaped like a credential. The error is
/// the name of the refused field.
pub fn validate_disclosure_profile(profile: &DisclosureProfile) -> Result<(), &'static str> {
    profile.validate()?;
    for (field, value) in [
        ("region", &profile.region),
        ("retention", &profile.retention),
        ("source", &profile.source),
    ] {
        impkeeper_storage::registry::screen(value).map_err(|_| field)?;
    }
    Ok(())
}

pub struct CapabilityRegistry {
    conn: Mutex<Connection>,
    clock: Arc<dyn Clock>,
}

impl CapabilityRegistry {
    pub fn open(path: &Path, clock: Arc<dyn Clock>) -> Result<Self, RegistryError> {
        Self::open_writable(path, clock, true)
    }

    /// Migrate an existing registry without creating a database if absent.
    pub fn open_existing(path: &Path, clock: Arc<dyn Clock>) -> Result<Self, RegistryError> {
        Self::open_writable(path, clock, false)
    }

    fn open_writable(
        path: &Path,
        clock: Arc<dyn Clock>,
        create: bool,
    ) -> Result<Self, RegistryError> {
        use rusqlite::OpenFlags;
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let mut conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        impkeeper_storage::migrations::apply(&mut conn, clock.as_ref())
            .map_err(|err| RegistryError::Migration(err.to_string()))?;
        Ok(Self {
            conn: Mutex::new(conn),
            clock,
        })
    }

    /// Inspect an existing current-schema registry without running migrations
    /// or creating SQLite files. Operator registries use rollback journaling;
    /// the default SQLite VFS may create coordination files for a WAL database
    /// even when the main database opens read-only, so refuse that mode first.
    pub fn open_read_only(path: &Path, clock: Arc<dyn Clock>) -> Result<Self, RegistryError> {
        use rusqlite::OpenFlags;
        use std::io::Read;
        let invalid =
            || RegistryError::Migration("expected an existing rollback-journal registry".into());
        let mut file =
            impkeeper_security::secret_input::open_regular_nofollow(path).map_err(|_| invalid())?;
        let mut header = [0; 20];
        file.read_exact(&mut header).map_err(|_| invalid())?;
        // SQLite header bytes 18 and 19 are the write/read format versions.
        if &header[..16] != b"SQLite format 3\0" || header[18..] != [1, 1] {
            return Err(invalid());
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mut stmt =
            conn.prepare("SELECT version, name FROM schema_migrations ORDER BY version")?;
        let recorded = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let expected = impkeeper_storage::migrations::MIGRATIONS
            .iter()
            .map(|m| (m.version, m.name));
        if !recorded
            .iter()
            .map(|(version, name)| (*version, name.as_str()))
            .eq(expected)
        {
            return Err(RegistryError::Migration(
                "registry schema is not current".into(),
            ));
        }
        drop(stmt);
        Ok(Self {
            conn: Mutex::new(conn),
            clock,
        })
    }

    #[cfg(test)]
    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().expect("registry lock")
    }

    pub fn apply_refresh(
        &self,
        provider: ProviderKind,
        account_id: &str,
        source: &str,
        result: Result<Vec<ModelDescriptor>, String>,
    ) -> Result<RefreshOutcome, RegistryError> {
        let now = self.clock.now_unix_seconds();
        let models = match result {
            Ok(models) => models,
            Err(reason) => {
                return Ok(RefreshOutcome {
                    failed_reason: Some(reason),
                    snapshots_recorded: 0,
                    new_notifications: Vec::new(),
                    catalog_count: self.latest_snapshot_count()?,
                });
            }
        };
        let mut conn = self.conn.lock().expect("registry lock");
        let tx = conn.transaction()?;
        let mut new_notifications = Vec::new();
        let mut snapshots_recorded = 0usize;
        for model in &models {
            if model.provider != provider || model.account_id != account_id {
                return Err(RegistryError::InvalidValue(format!(
                    "descriptor {}/{} does not match refresh {}/{}",
                    model.provider, model.account_id, provider, account_id
                )));
            }
            if Self::insert_snapshot(&tx, model, source, now)? {
                new_notifications.push(ModelNotification {
                    provider,
                    account_id: account_id.to_string(),
                    model_id: model.model_id.clone(),
                    model_version: model.model_version.clone(),
                    source: source.to_string(),
                    price_known: model.capabilities.input_price_per_million.is_some(),
                    experimental: model.capabilities.experimental,
                });
            }
            snapshots_recorded += 1;
        }
        tx.commit()?;
        drop(conn);
        let catalog_count = self.latest_snapshot_count()?;
        Ok(RefreshOutcome {
            failed_reason: None,
            snapshots_recorded,
            new_notifications,
            catalog_count,
        })
    }

    fn insert_snapshot(
        conn: &Connection,
        model: &ModelDescriptor,
        source: &str,
        now: i64,
    ) -> Result<bool, RegistryError> {
        let provider = model.provider;
        let account_id = &model.account_id;
        let caps_json = serde_json::to_string(&model.capabilities)?;
        conn.execute(
                "INSERT INTO provider_catalog_snapshots
                    (provider, account_id, model_id, model_version, source, fetched_at, capabilities_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    provider.as_str(),
                    account_id,
                    model.model_id,
                    model.model_version,
                    source,
                    now,
                    caps_json
                ],
            )?;
        if Self::read_consent(
            conn,
            provider,
            account_id,
            &model.model_id,
            &model.model_version,
        )?
        .is_some()
        {
            return Ok(false);
        }
        let inserted = conn.execute(
            "INSERT OR IGNORE INTO model_notifications
                        (provider, account_id, model_id, model_version, first_notified_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                provider.as_str(),
                account_id,
                model.model_id,
                model.model_version,
                now
            ],
        )?;
        Ok(inserted == 1)
    }

    /// Register the official operator route and its snapshot in one commit.
    /// Return the consent observed in that commit, not a later read.
    pub fn catalog_operator_model(
        &self,
        model: &ModelDescriptor,
        source: &str,
        permission_status: &str,
    ) -> Result<Option<ConsentDecision>, RegistryError> {
        let now = self.clock.now_unix_seconds();
        let mut conn = self.conn.lock().expect("registry lock");
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        Self::write_account_route(
            &tx,
            model.provider,
            &model.account_id,
            RouteClass::Official,
            false,
            permission_status,
            now,
        )?;
        Self::insert_snapshot(&tx, model, source, now)?;
        let consent = Self::read_consent(
            &tx,
            model.provider,
            &model.account_id,
            &model.model_id,
            &model.model_version,
        )?;
        tx.commit()?;
        Ok(consent)
    }

    /// Apply one operator decision and return its committed view. Enabled
    /// consent requires a catalogued model in the same transaction.
    pub fn decide_operator_consent(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
        decision: ConsentDecision,
    ) -> Result<Option<ConsentOverviewRecord>, RegistryError> {
        let now = self.clock.now_unix_seconds();
        let mut conn = self.conn.lock().expect("registry lock");
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let catalogued = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM provider_catalog_snapshots WHERE provider = ?1 AND account_id = ?2 AND model_id = ?3 AND model_version = ?4)",
            params![provider.as_str(), account_id, model_id, model_version], |row| row.get::<_, bool>(0),
        )?;
        if decision == ConsentDecision::Enabled && !catalogued {
            return Ok(None);
        }
        Self::write_consent(
            &tx,
            provider,
            account_id,
            model_id,
            model_version,
            decision,
            now,
        )?;
        tx.commit()?;
        Ok(Some(ConsentOverviewRecord {
            provider,
            account_id: account_id.into(),
            model_id: model_id.into(),
            model_version: model_version.into(),
            catalogued,
            consent: Some(decision),
            decided_at: Some(now),
        }))
    }

    pub fn latest_snapshots(
        &self,
        provider: ProviderKind,
        account_id: &str,
    ) -> Result<Vec<ModelDescriptor>, RegistryError> {
        let conn = self.conn.lock().expect("registry lock");
        let mut stmt = conn.prepare(
            "SELECT provider, account_id, model_id, model_version, capabilities_json
             FROM provider_catalog_snapshots
             WHERE id IN (
                 SELECT MAX(id) FROM provider_catalog_snapshots
                 WHERE provider = ?1 AND account_id = ?2
                 GROUP BY model_id, model_version
             )
             ORDER BY model_id, model_version",
        )?;
        let rows = stmt.query_map(params![provider.as_str(), account_id], |row| {
            let provider: String = row.get(0)?;
            let account_id: String = row.get(1)?;
            let model_id: String = row.get(2)?;
            let model_version: String = row.get(3)?;
            let caps_json: String = row.get(4)?;
            Ok((provider, account_id, model_id, model_version, caps_json))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (provider_str, account_id, model_id, model_version, caps_json) = row?;
            let provider = ProviderKind::from_str(&provider_str)
                .map_err(|_| RegistryError::InvalidValue(provider_str))?;
            let capabilities: ModelCapabilities = serde_json::from_str(&caps_json)?;
            out.push(ModelDescriptor {
                provider,
                account_id,
                model_id,
                model_version,
                capabilities,
            });
        }
        Ok(out)
    }

    pub fn latest_snapshot_count(&self) -> Result<usize, RegistryError> {
        let conn = self.conn.lock().expect("registry lock");
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM (
                SELECT MAX(id) FROM provider_catalog_snapshots
                GROUP BY provider, account_id, model_id, model_version
             )",
            [],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    pub fn latest_model(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> Result<Option<ModelDescriptor>, RegistryError> {
        let snapshots = self.latest_snapshots(provider, account_id)?;
        Ok(snapshots
            .into_iter()
            .find(|model| model.model_id == model_id && model.model_version == model_version))
    }

    pub fn decide_consent(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
        decision: ConsentDecision,
    ) -> Result<(), RegistryError> {
        let now = self.clock.now_unix_seconds();
        let conn = self.conn.lock().expect("registry lock");
        Self::write_consent(
            &conn,
            provider,
            account_id,
            model_id,
            model_version,
            decision,
            now,
        )
    }

    fn write_consent(
        conn: &Connection,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
        decision: ConsentDecision,
        now: i64,
    ) -> Result<(), RegistryError> {
        conn.execute(
            "INSERT INTO model_consent
                (provider, account_id, model_id, model_version, decision, decided_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(provider, account_id, model_id, model_version)
             DO UPDATE SET decision = excluded.decision, decided_at = excluded.decided_at",
            params![
                provider.as_str(),
                account_id,
                model_id,
                model_version,
                decision.as_str(),
                now
            ],
        )?;
        Ok(())
    }

    /// Records what an operator sourced about a catalogued route model,
    /// replacing an earlier profile. `false` means the model is not
    /// catalogued and nothing was written.
    pub fn record_disclosure_profile(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
        profile: &DisclosureProfile,
    ) -> Result<bool, RegistryError> {
        validate_disclosure_profile(profile)
            .map_err(|field| RegistryError::InvalidValue(format!("disclosure {field}")))?;
        let now = self.clock.now_unix_seconds();
        let conn = self.conn.lock().expect("registry lock");
        let written = conn.execute(
            "INSERT OR REPLACE INTO provider_disclosure_profiles
                (provider, account_id, model_id, model_version, region, retention,
                 training_use, source, source_date, recorded_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
             WHERE EXISTS(SELECT 1 FROM provider_catalog_snapshots
                 WHERE provider = ?1 AND account_id = ?2 AND model_id = ?3
                   AND model_version = ?4)",
            params![
                provider.as_str(),
                account_id,
                model_id,
                model_version,
                profile.region,
                profile.retention,
                profile.training_use,
                profile.source,
                profile.source_date,
                now
            ],
        )?;
        Ok(written == 1)
    }

    pub fn recorded_disclosure(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> Result<Option<DisclosureProfile>, RegistryError> {
        let conn = self.conn.lock().expect("registry lock");
        Ok(conn
            .query_row(
                "SELECT region, retention, training_use, source, source_date
                 FROM provider_disclosure_profiles
                 WHERE provider = ?1 AND account_id = ?2 AND model_id = ?3 AND model_version = ?4",
                params![provider.as_str(), account_id, model_id, model_version],
                |row| {
                    Ok(DisclosureProfile {
                        region: row.get(0)?,
                        retention: row.get(1)?,
                        training_use: row.get(2)?,
                        source: row.get(3)?,
                        source_date: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn consent_decision(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> Result<Option<ConsentDecision>, RegistryError> {
        let conn = self.conn.lock().expect("registry lock");
        Self::read_consent(&conn, provider, account_id, model_id, model_version)
    }

    fn read_consent(
        conn: &Connection,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> Result<Option<ConsentDecision>, RegistryError> {
        let raw: Option<String> = conn
            .query_row(
                "SELECT decision FROM model_consent
                 WHERE provider = ?1 AND account_id = ?2 AND model_id = ?3 AND model_version = ?4",
                params![provider.as_str(), account_id, model_id, model_version],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|value| ConsentDecision::from_str(&value))
            .transpose()
    }

    /// Read-only operator listing (runner contract version 21, ADR 0139):
    /// every catalogued model and every recorded consent decision, one row
    /// per `(provider, account, model, version)` ordered by those fields.
    pub fn consent_overview(&self) -> Result<Vec<ConsentOverviewRecord>, RegistryError> {
        let conn = self.conn.lock().expect("registry lock");
        let mut stmt = conn.prepare(
            "SELECT keys.provider, keys.account_id, keys.model_id, keys.model_version,
                    EXISTS (
                        SELECT 1 FROM provider_catalog_snapshots s
                        WHERE s.provider = keys.provider AND s.account_id = keys.account_id
                          AND s.model_id = keys.model_id AND s.model_version = keys.model_version
                    ),
                    c.decision, c.decided_at
             FROM (
                 SELECT provider, account_id, model_id, model_version FROM provider_catalog_snapshots
                 UNION
                 SELECT provider, account_id, model_id, model_version FROM model_consent
             ) AS keys
             LEFT JOIN model_consent c
               ON c.provider = keys.provider AND c.account_id = keys.account_id
              AND c.model_id = keys.model_id AND c.model_version = keys.model_version
             ORDER BY keys.provider, keys.account_id, keys.model_id, keys.model_version",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<i64>>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (provider, account_id, model_id, model_version, catalogued, decision, decided_at) =
                row?;
            let provider = ProviderKind::from_str(&provider)
                .map_err(|_| RegistryError::InvalidValue(provider))?;
            let consent = decision
                .as_deref()
                .map(ConsentDecision::from_str)
                .transpose()?;
            out.push(ConsentOverviewRecord {
                provider,
                account_id,
                model_id,
                model_version,
                catalogued: catalogued != 0,
                consent,
                decided_at,
            });
        }
        Ok(out)
    }

    pub fn register_account_route(
        &self,
        provider: ProviderKind,
        account_id: &str,
        route_class: RouteClass,
        experimental_opt_in: bool,
        permission_status: &str,
    ) -> Result<(), RegistryError> {
        let now = self.clock.now_unix_seconds();
        let conn = self.conn.lock().expect("registry lock");
        Self::write_account_route(
            &conn,
            provider,
            account_id,
            route_class,
            experimental_opt_in,
            permission_status,
            now,
        )
    }

    fn write_account_route(
        conn: &Connection,
        provider: ProviderKind,
        account_id: &str,
        route_class: RouteClass,
        experimental_opt_in: bool,
        permission_status: &str,
        now: i64,
    ) -> Result<(), RegistryError> {
        conn.execute(
            "INSERT INTO provider_account_routes
                (provider, account_id, route_class, experimental_opt_in, permission_status, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(provider, account_id, route_class)
             DO UPDATE SET experimental_opt_in = excluded.experimental_opt_in,
                           permission_status = excluded.permission_status,
                           recorded_at = excluded.recorded_at",
            params![
                provider.as_str(),
                account_id,
                route_class.as_str(),
                i64::from(experimental_opt_in),
                permission_status,
                now
            ],
        )?;
        Ok(())
    }

    pub fn set_experimental_opt_in(
        &self,
        provider: ProviderKind,
        account_id: &str,
        route_class: RouteClass,
        opt_in: bool,
    ) -> Result<(), RegistryError> {
        let now = self.clock.now_unix_seconds();
        let conn = self.conn.lock().expect("registry lock");
        let updated = conn.execute(
            "UPDATE provider_account_routes
             SET experimental_opt_in = ?1, recorded_at = ?2
             WHERE provider = ?3 AND account_id = ?4 AND route_class = ?5",
            params![
                i64::from(opt_in),
                now,
                provider.as_str(),
                account_id,
                route_class.as_str()
            ],
        )?;
        if updated == 0 {
            return Err(RegistryError::InvalidValue(
                "account route not registered".into(),
            ));
        }
        Ok(())
    }

    pub fn account_route(
        &self,
        provider: ProviderKind,
        account_id: &str,
        route_class: RouteClass,
    ) -> Result<Option<AccountRouteRecord>, RegistryError> {
        let conn = self.conn.lock().expect("registry lock");
        let row = conn
            .query_row(
                "SELECT provider, account_id, route_class, experimental_opt_in, permission_status, recorded_at
                 FROM provider_account_routes
                 WHERE provider = ?1 AND account_id = ?2 AND route_class = ?3",
                params![provider.as_str(), account_id, route_class.as_str()],
                |row| {
                    let provider: String = row.get(0)?;
                    let account_id: String = row.get(1)?;
                    let route_class: String = row.get(2)?;
                    let opt_in: i64 = row.get(3)?;
                    let permission_status: String = row.get(4)?;
                    let recorded_at: i64 = row.get(5)?;
                    Ok((
                        provider,
                        account_id,
                        route_class,
                        opt_in,
                        permission_status,
                        recorded_at,
                    ))
                },
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((
                provider_str,
                account_id,
                route_class_str,
                opt_in,
                permission_status,
                recorded_at,
            )) => {
                let provider = ProviderKind::from_str(&provider_str)
                    .map_err(|_| RegistryError::InvalidValue(provider_str))?;
                let route_class = match route_class_str.as_str() {
                    "official" => RouteClass::Official,
                    "experimental" => RouteClass::Experimental,
                    other => return Err(RegistryError::InvalidValue(other.to_string())),
                };
                Ok(Some(AccountRouteRecord {
                    provider,
                    account_id,
                    route_class,
                    experimental_opt_in: opt_in != 0,
                    permission_status,
                    recorded_at,
                }))
            }
        }
    }

    pub fn set_project_constraints(
        &self,
        constraints: &ProjectConstraints,
    ) -> Result<(), RegistryError> {
        let now = self.clock.now_unix_seconds();
        let allowed = constraints
            .allowed_providers
            .as_ref()
            .map(|providers| {
                providers
                    .iter()
                    .map(|provider| provider.as_str())
                    .collect::<Vec<_>>()
            })
            .map(|providers| serde_json::to_string(&providers))
            .transpose()?;
        let conn = self.conn.lock().expect("registry lock");
        conn.execute(
            "INSERT INTO project_provider_constraints
                (project_id, local_only, allowed_providers_json, pinned_model_id, pinned_model_version, spending_limit_eur, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(project_id) DO UPDATE SET
                local_only = excluded.local_only,
                allowed_providers_json = excluded.allowed_providers_json,
                pinned_model_id = excluded.pinned_model_id,
                pinned_model_version = excluded.pinned_model_version,
                spending_limit_eur = excluded.spending_limit_eur,
                updated_at = excluded.updated_at",
            params![
                constraints.project_id,
                i64::from(constraints.local_only),
                allowed,
                constraints.pinned_model_id,
                constraints.pinned_model_version,
                constraints.spending_limit_eur,
                now
            ],
        )?;
        Ok(())
    }

    pub fn project_constraints(
        &self,
        project_id: &str,
    ) -> Result<Option<ProjectConstraints>, RegistryError> {
        let conn = self.conn.lock().expect("registry lock");
        let row = conn
            .query_row(
                "SELECT project_id, local_only, allowed_providers_json, pinned_model_id, pinned_model_version, spending_limit_eur
                 FROM project_provider_constraints WHERE project_id = ?1",
                params![project_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<f64>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            project_id,
            local_only,
            allowed_json,
            pinned_model_id,
            pinned_model_version,
            spending_limit_eur,
        )) = row
        else {
            return Ok(None);
        };
        let allowed_providers = allowed_json
            .as_deref()
            .map(serde_json::from_str::<Vec<String>>)
            .transpose()?
            .map(|providers| {
                providers
                    .into_iter()
                    .map(|provider| {
                        ProviderKind::from_str(&provider)
                            .map_err(|_| RegistryError::InvalidValue(provider))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        Ok(Some(ProjectConstraints {
            project_id,
            local_only: local_only != 0,
            allowed_providers,
            pinned_model_id,
            pinned_model_version,
            spending_limit_eur,
        }))
    }
}

/// One catalogued model or recorded consent decision (operator listing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentOverviewRecord {
    pub provider: ProviderKind,
    pub account_id: String,
    pub model_id: String,
    pub model_version: String,
    pub catalogued: bool,
    pub consent: Option<ConsentDecision>,
    pub decided_at: Option<i64>,
}

impl ProviderRuntimeGate for CapabilityRegistry {
    fn is_model_enabled(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> bool {
        matches!(
            self.consent_decision(provider, account_id, model_id, model_version),
            Ok(Some(ConsentDecision::Enabled))
        )
    }

    fn experimental_opt_in(&self, provider: ProviderKind, account_id: &str) -> bool {
        matches!(
            self.account_route(provider, account_id, RouteClass::Experimental),
            Ok(Some(record)) if record.experimental_opt_in
        )
    }

    fn project_constraints(&self, project_id: &str) -> Option<ProjectConstraints> {
        self.project_constraints(project_id).ok().flatten()
    }

    fn disclosure_profile(
        &self,
        provider: ProviderKind,
        account_id: &str,
        model_id: &str,
        model_version: &str,
    ) -> Option<DisclosureProfile> {
        self.recorded_disclosure(provider, account_id, model_id, model_version)
            .ok()
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::clock::FixedClock;
    use serde_json::json;
    use tempfile::tempdir;

    fn descriptor(provider: ProviderKind, model_id: &str, version: &str) -> ModelDescriptor {
        ModelDescriptor {
            provider,
            account_id: "acct-1".into(),
            model_id: model_id.into(),
            model_version: version.into(),
            capabilities: ModelCapabilities::fixture_for(provider),
        }
    }

    #[test]
    fn consent_overview_lists_catalogued_models_with_their_decisions() {
        let dir = tempdir().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(500));
        let registry = CapabilityRegistry::open(&dir.path().join("cap.db"), clock).unwrap();
        assert!(registry.consent_overview().unwrap().is_empty());
        registry
            .apply_refresh(
                ProviderKind::OpenAiCompatible,
                "acct-1",
                "operator-catalog",
                Ok(vec![
                    descriptor(ProviderKind::OpenAiCompatible, "model-b", "1"),
                    descriptor(ProviderKind::OpenAiCompatible, "model-a", "2"),
                ]),
            )
            .unwrap();
        registry
            .decide_consent(
                ProviderKind::OpenAiCompatible,
                "acct-1",
                "model-a",
                "2",
                ConsentDecision::Enabled,
            )
            .unwrap();
        // A decision for a model that was never catalogued is listed too.
        registry
            .decide_consent(
                ProviderKind::OpenAiCompatible,
                "acct-2",
                "model-z",
                "1",
                ConsentDecision::Declined,
            )
            .unwrap();
        let overview = registry.consent_overview().unwrap();
        type Row = (
            String,
            String,
            String,
            bool,
            Option<ConsentDecision>,
            Option<i64>,
        );
        let rows: Vec<Row> = overview
            .iter()
            .map(|row| {
                (
                    row.account_id.clone(),
                    row.model_id.clone(),
                    row.model_version.clone(),
                    row.catalogued,
                    row.consent,
                    row.decided_at,
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "acct-1".into(),
                    "model-a".into(),
                    "2".into(),
                    true,
                    Some(ConsentDecision::Enabled),
                    Some(500)
                ),
                (
                    "acct-1".into(),
                    "model-b".into(),
                    "1".into(),
                    true,
                    None,
                    None
                ),
                (
                    "acct-2".into(),
                    "model-z".into(),
                    "1".into(),
                    false,
                    Some(ConsentDecision::Declined),
                    Some(500)
                ),
            ]
        );
        assert!(
            overview
                .iter()
                .all(|row| row.provider == ProviderKind::OpenAiCompatible)
        );
    }

    #[test]
    fn provenance_labels_and_probe_merge_stay_distinct() {
        let declared = ModelCapabilities::fixture_for(ProviderKind::OpenAi)
            .with_provenance("tools", Provenance::Documented)
            .with_provenance("context_tokens", Provenance::Advertised);
        assert_eq!(declared.provenance_of("tools"), Provenance::Documented);
        assert_eq!(
            declared.provenance_of("context_tokens"),
            Provenance::Advertised
        );
        assert_eq!(declared.provenance_of("lifecycle"), Provenance::Unknown);

        let probed = ModelCapabilities {
            streaming: true,
            tools: false,
            context_tokens: Some(32_000),
            ..ModelCapabilities::default()
        }
        .with_provenance("tools", Provenance::Observed)
        .with_provenance("context_tokens", Provenance::Tested);
        let merged = declared.merge_probed(&probed);
        assert!(!merged.tools);
        assert_eq!(merged.provenance_of("tools"), Provenance::Observed);
        assert_eq!(merged.context_tokens, Some(32_000));
        assert_eq!(merged.provenance_of("context_tokens"), Provenance::Tested);
        // Unprobed fields keep declared values and provenance.
        assert!(merged.caching);
        assert_eq!(merged.provenance_of("caching"), Provenance::Documented);
    }

    #[test]
    fn capability_validation_blocks_unsupported_features() {
        let mut caps = ModelCapabilities::fixture_for(ProviderKind::DeepSeek);
        caps.modalities = vec![Modality::Text];
        let request = ProviderRequest {
            project_id: "p".into(),
            task_id: "t".into(),
            model_id: "deepseek-chat".into(),
            model_version: "1".into(),
            messages: vec![crate::contract::Message::new(
                crate::contract::Role::User,
                "hi",
            )],
            tools: vec![],
            response_format: ResponseFormat::JsonSchema {
                name: "schema".into(),
                schema: json!({"type": "object"}),
            },
            modalities: vec![Modality::Text],
            max_output_tokens: None,
            stream: true,
            effort: None,
            metadata: BTreeMap::new(),
        };
        assert_eq!(
            caps.validate_request(&request),
            Err(RequestValidationError::UnsupportedFeature(
                "structured_outputs:json_schema".into()
            ))
        );
        let mut image = request.clone();
        image.response_format = ResponseFormat::Text;
        image.modalities = vec![Modality::Image];
        assert!(matches!(
            caps.validate_request(&image),
            Err(RequestValidationError::UnsupportedFeature(feature)) if feature == "modality:image"
        ));
        caps.effort_levels = vec![Effort::Medium];
        let mut minimal = image;
        minimal.modalities = vec![Modality::Text];
        minimal.effort = Some(Effort::Minimal);
        assert_eq!(
            caps.validate_request(&minimal),
            Err(RequestValidationError::UnsupportedEffort)
        );
    }

    #[test]
    fn refresh_deduplicates_notifications_and_failed_refresh_keeps_catalog() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("catalog.db");
        let clock = Arc::new(FixedClock::new(1_000));
        let registry = CapabilityRegistry::open(&db, clock.clone()).unwrap();
        let mut model = descriptor(ProviderKind::OpenAi, "gpt-test", "2026-01");
        model.capabilities.input_price_per_million = Some(1.25);
        let models = vec![model];

        let first = registry
            .apply_refresh(
                ProviderKind::OpenAi,
                "acct-1",
                "fixture",
                Ok(models.clone()),
            )
            .unwrap();
        assert_eq!(first.new_notifications.len(), 1);
        assert!(first.new_notifications[0].price_known);
        assert_eq!(first.catalog_count, 1);

        let second = registry
            .apply_refresh(
                ProviderKind::OpenAi,
                "acct-1",
                "fixture",
                Ok(models.clone()),
            )
            .unwrap();
        assert!(second.new_notifications.is_empty());
        assert_eq!(second.snapshots_recorded, 1);

        let failed = registry
            .apply_refresh(
                ProviderKind::OpenAi,
                "acct-1",
                "fixture",
                Err("network unavailable".into()),
            )
            .unwrap();
        assert_eq!(failed.failed_reason.as_deref(), Some("network unavailable"));
        assert_eq!(failed.catalog_count, 1);
        let snapshots = registry
            .latest_snapshots(ProviderKind::OpenAi, "acct-1")
            .unwrap();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].model_id, "gpt-test");

        // Reopen proves notification dedupe and catalog persistence survive restart.
        drop(registry);
        let reopened = CapabilityRegistry::open(&db, clock).unwrap();
        let third = reopened
            .apply_refresh(ProviderKind::OpenAi, "acct-1", "fixture", Ok(models))
            .unwrap();
        assert!(third.new_notifications.is_empty());
    }

    #[test]
    fn consent_decisions_persist_and_new_version_needs_new_decision() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("catalog.db");
        let clock = Arc::new(FixedClock::new(2_000));
        let registry = CapabilityRegistry::open(&db, clock.clone()).unwrap();
        let models = vec![descriptor(ProviderKind::Anthropic, "claude-test", "v1")];
        registry
            .apply_refresh(ProviderKind::Anthropic, "acct-1", "fixture", Ok(models))
            .unwrap();
        assert!(!registry.is_model_enabled(ProviderKind::Anthropic, "acct-1", "claude-test", "v1"));
        registry
            .decide_consent(
                ProviderKind::Anthropic,
                "acct-1",
                "claude-test",
                "v1",
                ConsentDecision::Declined,
            )
            .unwrap();
        drop(registry);

        let reopened = CapabilityRegistry::open(&db, clock).unwrap();
        assert_eq!(
            reopened
                .consent_decision(ProviderKind::Anthropic, "acct-1", "claude-test", "v1")
                .unwrap(),
            Some(ConsentDecision::Declined)
        );
        assert!(!reopened.is_model_enabled(ProviderKind::Anthropic, "acct-1", "claude-test", "v1"));

        // A newly identified replacement version needs its own decision.
        let new_version = vec![descriptor(ProviderKind::Anthropic, "claude-test", "v2")];
        let outcome = reopened
            .apply_refresh(
                ProviderKind::Anthropic,
                "acct-1",
                "fixture",
                Ok(new_version),
            )
            .unwrap();
        assert_eq!(outcome.new_notifications.len(), 1);
        assert_eq!(outcome.new_notifications[0].model_version, "v2");
        assert!(!reopened.is_model_enabled(ProviderKind::Anthropic, "acct-1", "claude-test", "v2"));

        // Later opt-in works and is scoped to that model version only.
        reopened
            .decide_consent(
                ProviderKind::Anthropic,
                "acct-1",
                "claude-test",
                "v2",
                ConsentDecision::Enabled,
            )
            .unwrap();
        assert!(reopened.is_model_enabled(ProviderKind::Anthropic, "acct-1", "claude-test", "v2"));
        assert!(!reopened.is_model_enabled(ProviderKind::Anthropic, "acct-1", "claude-test", "v1"));
    }

    #[test]
    fn account_route_opt_in_and_project_constraints_persist() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("catalog.db");
        let clock = Arc::new(FixedClock::new(3_000));
        let registry = CapabilityRegistry::open(&db, clock.clone()).unwrap();
        registry
            .register_account_route(
                ProviderKind::GeminiExperimental,
                "acct-1",
                RouteClass::Experimental,
                false,
                "prohibited_for_third_party_without_written_authorization",
            )
            .unwrap();
        assert!(!registry.experimental_opt_in(ProviderKind::GeminiExperimental, "acct-1"));
        registry
            .set_experimental_opt_in(
                ProviderKind::GeminiExperimental,
                "acct-1",
                RouteClass::Experimental,
                true,
            )
            .unwrap();
        let record = registry
            .account_route(
                ProviderKind::GeminiExperimental,
                "acct-1",
                RouteClass::Experimental,
            )
            .unwrap()
            .unwrap();
        assert!(record.experimental_opt_in);
        assert!(record.permission_status.contains("prohibited"));

        let constraints = ProjectConstraints {
            project_id: "project-a".into(),
            local_only: false,
            allowed_providers: Some(vec![ProviderKind::OpenAi, ProviderKind::Anthropic]),
            pinned_model_id: Some("gpt-test".into()),
            pinned_model_version: Some("2026-01".into()),
            spending_limit_eur: Some(5.0),
        };
        registry.set_project_constraints(&constraints).unwrap();
        drop(registry);
        let reopened = CapabilityRegistry::open(&db, clock).unwrap();
        assert_eq!(
            reopened.project_constraints("project-a").unwrap(),
            Some(constraints)
        );
        assert!(reopened.experimental_opt_in(ProviderKind::GeminiExperimental, "acct-1"));
    }

    #[test]
    fn sqlite_tables_exist_after_open() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("catalog.db");
        let registry = CapabilityRegistry::open(&db, Arc::new(FixedClock::new(4_000))).unwrap();
        // Migration 0003 makes these tables queryable; empty results are valid.
        assert!(
            registry
                .latest_snapshots(ProviderKind::OpenAi, "none")
                .unwrap()
                .is_empty()
        );
        let conn = registry.connection();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN
                 ('provider_catalog_snapshots','model_consent','model_notifications',
                  'provider_account_routes','project_provider_constraints')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 5);
    }
}
