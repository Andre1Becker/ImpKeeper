//! The optional `[provider]` manifest section (setup contracts): one
//! `openai_compatible` primary route. Every write goes through the path of the
//! operator command (`vault put`, `provider-consent`, `broker-grant`); the
//! route file is written last and never replaced. Nothing here connects to the
//! provider.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use impkeeper_core::clock::{Clock, SystemClock};
use impkeeper_orchestrator::runner::validate_production_route;
use impkeeper_providers::adapters::ProviderAdapter;
use impkeeper_providers::capability::{CapabilityRegistry, ConsentDecision};
use impkeeper_providers::contract::{MAX_RESPONSE_BYTES, ProviderKind};
use impkeeper_providers::live_transport::LiveHttpsTransport;
use impkeeper_security::broker::{Broker, Grant, GrantStore, TargetRule};
use impkeeper_security::secret_input::read_owner_only_credential_file;
use impkeeper_security::vault::VaultPath;
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{ACTOR, Failure, beside, owner_only};
use crate::broker_grant;
use crate::provider_consent::{
    self, ConsentChangeArgs, ProviderConsentArgs, ProviderConsentCommand,
};
use crate::provider_route::{load_provider_route, readable_regular_file};
use crate::vault_command::{self, VaultPutArgs, valid_token};

/// The vault credential and broker grant this section owns.
const CREDENTIAL_REF: &str = "setup-provider";
const GRANT_ID: &str = "setup-provider";
/// The agent, tool and operation the runner asks the broker for.
const GRANT_AGENT: &str = "synapbench-runner";
const GRANT_TOOL: &str = "provider";
const GRANT_OPERATION: &str = "generate";
const CONSENT_NOTE: &str = "setup manifest consent";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProviderSection {
    base_url: String,
    model: String,
    model_version: String,
    account_id: String,
    /// Slug of a project of this manifest; the credential and grant are its.
    project: String,
    credential_file: String,
    #[serde(default)]
    consent: bool,
    #[serde(default)]
    ca_certificate_file: Option<String>,
}

pub(super) struct Provider {
    base_url: String,
    model: String,
    model_version: String,
    account_id: String,
    pub(super) project: String,
    pub(super) credential_file: PathBuf,
    ca_certificate_file: Option<PathBuf>,
    pub(super) route_file: PathBuf,
    pub(super) capability_db: PathBuf,
    pub(super) grant_store: PathBuf,
    pub(super) credential: Zeroizing<String>,
    /// What is already stored.
    credential_stored: bool,
    consented: bool,
    granted: bool,
    route_written: bool,
}

/// The files of this installation a route refers to.
pub(super) struct Installation<'a> {
    pub(super) vault_file: &'a Path,
    pub(super) passphrase_file: &'a Path,
    pub(super) audit_db: &'a Path,
}

impl Provider {
    /// Validates the section and reads the credential; `file` resolves a
    /// manifest path.
    pub(super) fn read(
        section: ProviderSection,
        db: &Path,
        file: impl Fn(&str, &str) -> Result<PathBuf, Failure>,
    ) -> Result<Self, Failure> {
        if !section.consent {
            return Err("consent_required".into());
        }
        validate_production_route(
            &section.base_url,
            &section.model,
            &section.model_version,
            &section.account_id,
            CREDENTIAL_REF,
        )
        .map_err(|error| format!("invalid_provider: {}", error.label()))?;
        if !valid_token(&section.account_id) {
            return Err("invalid_provider: account_id".into());
        }
        if !valid_token(&section.project) {
            return Err("invalid_provider: project".into());
        }
        let credential_file = file(&section.credential_file, "credential_file")?;
        let credential = read_owner_only_credential_file(&credential_file)
            .map_err(|_| "invalid_path: credential_file")?;
        let ca_certificate_file = section
            .ca_certificate_file
            .map(|path| file(&path, "ca_certificate_file"))
            .transpose()?;
        if let Some(ca) = &ca_certificate_file {
            // The rule `load_provider_route` applies, checked before any write;
            // it also keeps a FIFO from blocking the read.
            if !readable_regular_file(ca)
                || LiveHttpsTransport::from_pem_file(ca, 1, MAX_RESPONSE_BYTES).is_err()
            {
                return Err("invalid_path: ca_certificate_file".into());
            }
        }
        Ok(Self {
            base_url: section.base_url,
            model: section.model,
            model_version: section.model_version,
            account_id: section.account_id,
            project: section.project,
            credential_file,
            ca_certificate_file,
            route_file: beside(db, ".provider-route.json"),
            capability_db: beside(db, ".provider-capability.sqlite"),
            grant_store: beside(db, ".provider-grants.sqlite"),
            credential,
            credential_stored: false,
            consented: false,
            granted: false,
            route_written: false,
        })
    }

    pub(super) fn ca_certificate_file(&self) -> Option<&Path> {
        self.ca_certificate_file.as_deref()
    }

    /// The non-secret values, recorded with the `projects` step.
    pub(super) fn detail(&self) -> Value {
        json!({
            "base_url": self.base_url,
            "model": self.model,
            "model_version": self.model_version,
            "account_id": self.account_id,
            "project": self.project,
            "credential_file": self.credential_file,
            "ca_certificate_file": self.ca_certificate_file,
            "route_file": self.route_file,
            "consent": true,
        })
    }

    /// Reads what is already stored, without writing. A value that differs from
    /// the manifest, a revocation or a foreign file is a conflict.
    pub(super) fn inspect(
        &mut self,
        installation: &Installation<'_>,
        passphrase: &str,
        vault_exists: bool,
    ) -> Result<(), Failure> {
        // A grant the broker would refuse stops the run before the first write.
        Broker::add_grant(self.grant()?).map_err(|_| "invalid_provider: base_url")?;
        if vault_exists {
            self.credential_stored = self.stored_credential(installation, passphrase)?;
        }
        if present(&self.capability_db) {
            self.consented = self.stored_consent()?;
        }
        if present(&self.grant_store) {
            self.granted = self.stored_grant()?;
        }
        if std::fs::symlink_metadata(&self.route_file).is_ok() {
            let same = owner_only(&self.route_file)
                && std::fs::read(&self.route_file)
                    .is_ok_and(|bytes| self.route(installation).is_ok_and(|r| r == bytes));
            if !same {
                return Err("setup_conflict: provider route".into());
            }
            self.route_written = true;
        }
        Ok(())
    }

    pub(super) fn complete(&self) -> bool {
        self.credential_stored && self.consented && self.granted && self.route_written
    }

    fn stored_credential(
        &self,
        installation: &Installation<'_>,
        passphrase: &str,
    ) -> Result<bool, Failure> {
        const REFUSED: &str = "setup_invalid: vault";
        let target = VaultPath::bind(installation.vault_file).map_err(|_| REFUSED)?;
        let mut vault = target.open(Arc::new(SystemClock)).map_err(|_| REFUSED)?;
        vault.unlock(passphrase.as_bytes()).map_err(|_| REFUSED)?;
        let exists = vault
            .secret_records()
            .iter()
            .any(|r| r.project_id == self.project && r.id == CREDENTIAL_REF);
        if !exists {
            return Ok(false);
        }
        let (_, value) = vault
            .get_secret(&self.project, CREDENTIAL_REF)
            .map_err(|_| REFUSED)?;
        if value.expose() != self.credential.as_bytes() {
            return Err("setup_conflict: provider credential".into());
        }
        Ok(true)
    }

    fn stored_consent(&self) -> Result<bool, Failure> {
        const REFUSED: &str = "setup_conflict: provider consent";
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let records = CapabilityRegistry::open_read_only(&self.capability_db, clock)
            .and_then(|registry| registry.consent_overview())
            .map_err(|_| REFUSED)?;
        let found = records.iter().find(|r| {
            r.provider == ProviderKind::OpenAiCompatible
                && r.account_id == self.account_id
                && r.model_id == self.model
                && r.model_version == self.model_version
        });
        match found.and_then(|r| r.consent) {
            // A recorded refusal is the operator's; setup does not override it.
            Some(ConsentDecision::Declined) => Err(REFUSED.into()),
            Some(ConsentDecision::Enabled) => Ok(found.is_some_and(|r| r.catalogued)),
            _ => Ok(false),
        }
    }

    fn grant(&self) -> Result<Grant, Failure> {
        // The host and port the provider client will ask the broker for.
        let endpoint = ProviderAdapter::openai_compatible(self.base_url.as_str())
            .endpoint_for(&self.model, true)
            .map_err(|_| "invalid_provider: base_url")?;
        Ok(Grant {
            id: GRANT_ID.into(),
            credential_ref: CREDENTIAL_REF.into(),
            project_id: self.project.clone(),
            agent: GRANT_AGENT.into(),
            tool: GRANT_TOOL.into(),
            operation: GRANT_OPERATION.into(),
            target: TargetRule {
                allowed_hosts: vec![endpoint.host.clone()],
                allowed_ports: vec![endpoint.port],
                allowed_path_prefix: Some("/".into()),
                allowed_resolved_ips: vec![endpoint.host],
            },
            task_id: None,
            workflow: None,
            expires_at: None,
            one_time: false,
            approval_id: None,
            created_at: SystemClock.now_unix_seconds(),
            revoked: false,
            consumed: false,
        })
    }

    fn stored_grant(&self) -> Result<bool, Failure> {
        const REFUSED: &str = "setup_conflict: provider grant";
        let found = GrantStore::open_read_only(&self.grant_store)
            .and_then(|store| store.get(GRANT_ID))
            .map_err(|_| REFUSED)?;
        let Some(found) = found else {
            return Ok(false);
        };
        let mut wanted = self.grant()?;
        wanted.created_at = found.created_at;
        // A revoked grant differs: setup does not restore authority.
        if serde_json::to_value(&found)? != serde_json::to_value(&wanted)? {
            return Err(REFUSED.into());
        }
        Ok(true)
    }

    /// The version 1 route file: one route, no failover.
    fn route(&self, installation: &Installation<'_>) -> Result<Vec<u8>, Failure> {
        let mut route = json!({
            "version": 1,
            "provider": ProviderKind::OpenAiCompatible.as_str(),
            "base_url": self.base_url,
            "model": self.model,
            "model_version": self.model_version,
            "account_id": self.account_id,
            "credential_ref": CREDENTIAL_REF,
            "vault_file": installation.vault_file,
            "vault_passphrase_file": installation.passphrase_file,
            "grant_store_file": self.grant_store,
            "broker_audit_db": installation.audit_db,
            "capability_db": self.capability_db,
        });
        if let Some(ca) = &self.ca_certificate_file {
            route["ca_certificate_file"] = json!(ca);
        }
        Ok(serde_json::to_vec_pretty(&route)?)
    }

    /// Writes what [`Self::inspect`] did not find.
    pub(super) fn apply(&self, installation: &Installation<'_>) -> Result<(), Failure> {
        if !self.credential_stored {
            vault_command::put_credential(
                &VaultPutArgs {
                    vault_file: installation.vault_file.to_path_buf(),
                    passphrase_file: installation.passphrase_file.to_path_buf(),
                    audit_db: installation.audit_db.to_path_buf(),
                    actor: ACTOR.into(),
                    project: self.project.clone(),
                    credential_ref: CREDENTIAL_REF.into(),
                    kind: None,
                    label: None,
                    replace: false,
                },
                self.credential.as_bytes(),
            )?;
        }
        if !self.consented {
            let change = || ConsentChangeArgs {
                capability_db: self.capability_db.clone(),
                audit_db: installation.audit_db.to_path_buf(),
                account_id: self.account_id.clone(),
                model: self.model.clone(),
                model_version: self.model_version.clone(),
                actor: ACTOR.into(),
                note: CONSENT_NOTE.into(),
            };
            for command in [
                ProviderConsentCommand::Catalog(change()),
                ProviderConsentCommand::Grant(change()),
            ] {
                provider_consent::run(&ProviderConsentArgs { command })?;
            }
        }
        if !self.granted {
            broker_grant::add(&self.grant_store, installation.audit_db, self.grant()?)?;
        }
        if !self.route_written {
            publish(&self.route_file, &self.route(installation)?)?;
        }
        // What `serve` and `run` will accept.
        load_provider_route(&self.route_file, "setup")?;
        Ok(())
    }
}

/// An existing store; an empty file is what an interrupted create leaves.
fn present(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file() || meta.len() > 0)
}

/// Creates `path` (mode 0600) complete or not at all, never replacing a file.
fn publish(path: &Path, content: &[u8]) -> Result<(), Failure> {
    let staged = beside(path, &format!(".{}.tmp", std::process::id()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .and_then(|mut file| {
            // Only a file created here is removed again.
            let written = file
                .write_all(content)
                .and_then(|()| file.sync_all())
                .and_then(|()| std::fs::hard_link(&staged, path));
            let _ = std::fs::remove_file(&staged);
            written
        });
    written
        .and_then(|()| {
            let parent = path.parent().unwrap_or(Path::new("/"));
            std::fs::File::open(parent)?.sync_all()
        })
        .map_err(|_| "invalid_path: provider route".into())
}
