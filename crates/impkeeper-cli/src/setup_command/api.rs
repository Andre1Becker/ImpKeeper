//! The product API's setup writes (ADR 0194): the CLI's plan and step code
//! behind the [`ProductSetupSource`] boundary. A draft is the manifest as a
//! JSON object. Refusals carry a fixed label only, never an error text.

use std::path::{Path, PathBuf};

use impkeeper_security::product_api::{ProductSetupError, ProductSetupSource};
use impkeeper_storage::setup::{SETUP_STEPS, SetupRecord};
use serde_json::{Value, json};

use super::{Failure, MAX_MANIFEST_BYTES, Plan, lock, stored_record};

/// Setup of the served state database.
pub struct ApiSetup {
    db: PathBuf,
    audit_db: PathBuf,
    /// The service's own files; no project root may reach them.
    reserved: Vec<PathBuf>,
}

impl ApiSetup {
    pub fn new(db: PathBuf, audit_db: PathBuf, reserved: Vec<PathBuf>) -> Self {
        // Project roots are compared as absolute paths.
        let reserved = reserved
            .into_iter()
            .map(|path| std::path::absolute(&path).unwrap_or(path))
            .collect();
        Self {
            db,
            audit_db,
            reserved,
        }
    }

    /// The draft goes through the manifest parser and every check of it.
    fn plan(&self, manifest: &Value) -> Result<Plan, Failure> {
        let db = std::path::absolute(&self.db)?;
        let base = db.parent().unwrap_or(Path::new("/"));
        let text = || {
            let table = toml::Value::try_from(manifest).map_err(|_| "invalid_manifest")?;
            let text = toml::to_string(&table).map_err(|_| "invalid_manifest")?;
            if text.len() as u64 > MAX_MANIFEST_BYTES {
                return Err("invalid_manifest: too large".into());
            }
            Ok(text)
        };
        Plan::validate(text, base, &db, &self.audit_db, None, &self.reserved)
    }

    /// The record, refused once it is activated.
    fn open_record(&self) -> Result<Option<SetupRecord>, Failure> {
        let record = stored_record(&self.db)?;
        if record.as_ref().is_some_and(|r| r.activated_at.is_some()) {
            return Err("already_activated".into());
        }
        Ok(record)
    }

    /// One write under the setup lock. `step` is `None` for the activation.
    fn apply(
        &self,
        step: Option<&str>,
        expected_revision: u64,
        manifest: &Value,
    ) -> Result<Value, Failure> {
        let _lock = lock(&self.db)?;
        let record = self.open_record()?;
        if revision(record.as_ref()) != expected_revision {
            return Err("version_conflict".into());
        }
        let plan = self.plan(manifest)?;
        let missing = record.map_or_else(|| SETUP_STEPS.to_vec(), |r| r.missing_steps());
        let mut incomplete = Vec::new();
        match step {
            Some(step) => {
                let next = missing
                    .first()
                    .filter(|next| **next == step)
                    .ok_or("step_out_of_order")?;
                let (mut db, audit) = plan.open_stores()?;
                plan.apply_step(&mut db, &audit, next, &mut incomplete)?;
            }
            None => {
                if let Some(first) = missing.first() {
                    return Err(format!("missing_step: {first}").into());
                }
                let (mut db, audit) = plan.open_stores()?;
                plan.activate(&mut db, &audit, &mut incomplete)?;
            }
        }
        let record = stored_record(&self.db)?.ok_or("setup_record_unavailable")?;
        let missing = record.missing_steps();
        let done: Vec<&str> = SETUP_STEPS
            .into_iter()
            .filter(|step| !missing.contains(step))
            .collect();
        let phase = match (record.activated_at, missing.is_empty()) {
            (Some(_), _) => "activated",
            (None, true) => "awaiting_activation",
            (None, false) => "partial",
        };
        Ok(json!({
            "revision": revision(Some(&record)),
            "phase": phase,
            "done_steps": done,
            "missing_steps": missing,
            "audit_incomplete": !incomplete.is_empty(),
        }))
    }
}

/// Steps are only added, so their number is the record's revision.
fn revision(record: Option<&SetupRecord>) -> u64 {
    record.map_or(0, |r| r.steps.len() as u64)
}

impl ProductSetupSource for ApiSetup {
    fn review(&self, manifest: &Value) -> Result<Value, ProductSetupError> {
        let review = || -> Result<Value, Failure> {
            let record = self.open_record()?;
            let plan = self.plan(manifest)?;
            Ok(json!({"revision": revision(record.as_ref()), "review": plan.preview()}))
        };
        review().map_err(refusal)
    }

    fn write(
        &self,
        step: Option<&str>,
        expected_revision: u64,
        manifest: &Value,
    ) -> Result<Value, ProductSetupError> {
        self.apply(step, expected_revision, manifest)
            .map_err(refusal)
    }
}

/// Only the documented labels pass; any other error text stays on the host.
fn refusal(error: Failure) -> ProductSetupError {
    let text = error.to_string();
    let (label, detail) = match text.split_once(": ") {
        Some((label, detail)) => (label, Some(detail)),
        None => (text.as_str(), None),
    };
    // Field, step and slug names.
    let plain = detail.is_none_or(|detail| {
        detail.len() <= 128
            && detail
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" _-.".contains(&b))
    });
    let status = match label {
        "already_activated"
        | "version_conflict"
        | "step_out_of_order"
        | "setup_in_progress"
        | "setup_conflict"
        | "setup_invalid"
        | "missing_step"
        | "already_exists"
        | "unknown_agent_profile"
        | "project_has_state" => 409,
        "unsupported_manifest_version"
        | "unsupported_unlock_mode"
        | "activation_not_confirmed"
        | "secret_in_manifest"
        | "secret_in_record"
        | "consent_required" => 400,
        _ if label.starts_with("invalid_")
            && label.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') =>
        {
            400
        }
        _ => return ProductSetupError::unavailable(),
    };
    if !plain {
        return ProductSetupError::unavailable();
    }
    // The manifest line and the unlock mode hint mean nothing to a client.
    let label = match label {
        "invalid_manifest" => "invalid_manifest".to_string(),
        "unsupported_unlock_mode" => "unsupported_unlock_mode".to_string(),
        _ => text,
    };
    ProductSetupError { status, label }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_documented_labels_leave_the_host() {
        let labelled = |text: &str| {
            let error = refusal(text.into());
            (error.status, error.label)
        };
        assert_eq!(
            labelled("invalid_manifest: line 3"),
            (400, "invalid_manifest".into())
        );
        assert_eq!(
            labelled("setup_conflict: route scope app"),
            (409, "setup_conflict: route scope app".into())
        );
        assert_eq!(
            labelled("secret_in_record"),
            (400, "secret_in_record".into())
        );
        for hidden in [
            "vault init failed for /srv/secret",
            "setup_conflict: /srv/secret",
            "invalid service input: provider_route",
            "state database unavailable",
        ] {
            assert_eq!(
                labelled(hidden),
                (503, "source_unavailable".into()),
                "{hidden}"
            );
        }
    }
}
