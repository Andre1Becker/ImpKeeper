//! The optional `[privacy]` and `[budget]` manifest sections (setup
//! contracts). Both values are recorded with the `projects` step, also when the
//! section is omitted. Only what an existing store enforces is written: a
//! project route-scope row. Setup writes no spending limit (the capability
//! registry has an unenforced column for one), so the only budget is zero.

use impkeeper_core::clock::SystemClock;
use impkeeper_core::quota::{ProjectPolicy, RouteMode, RouteScopeKind};
use impkeeper_security::audit::AuditLog;
use impkeeper_storage::db::Database;
use impkeeper_storage::registry::DEFAULT_DATA_CLASS;
use impkeeper_storage::route_policy::RouteScopeSettingDraft;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Failure, record};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrivacySection {
    #[serde(default)]
    local_only: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BudgetSection {
    #[serde(default)]
    paid_budget_eur: i64,
    #[serde(default)]
    paid_fallback: bool,
}

pub(super) struct Defaults {
    local_only: bool,
    privacy_given: bool,
    budget_given: bool,
}

impl Defaults {
    pub(super) fn read(
        privacy: Option<PrivacySection>,
        budget: Option<BudgetSection>,
        has_provider: bool,
    ) -> Result<Self, Failure> {
        let privacy_given = privacy.is_some();
        let budget_given = budget.is_some();
        let local_only = privacy.unwrap_or_default().local_only;
        // The only provider section there is sends content off the machine.
        if local_only && has_provider {
            return Err("invalid_privacy: local_only".into());
        }
        let budget = budget.unwrap_or_default();
        if budget.paid_budget_eur != 0 {
            return Err("invalid_budget: paid_budget_eur".into());
        }
        if budget.paid_fallback {
            return Err("invalid_budget: paid_fallback".into());
        }
        Ok(Self {
            local_only,
            privacy_given,
            budget_given,
        })
    }

    pub(super) fn privacy(&self) -> Value {
        json!({
            "data_class": DEFAULT_DATA_CLASS,
            "local_only": self.local_only,
            "source": source(self.privacy_given),
        })
    }

    pub(super) fn budget(&self) -> Value {
        json!({
            "paid_budget_eur": 0,
            "paid_fallback": false,
            "source": source(self.budget_given),
        })
    }

    /// The project route-scope row these values need, if any.
    fn row(&self, slug: &str) -> Option<RouteScopeSettingDraft> {
        (self.local_only || self.budget_given).then(|| RouteScopeSettingDraft {
            project_id: slug.into(),
            scope: RouteScopeKind::Project,
            scope_ref: slug.into(),
            route_mode: RouteMode::Automatic,
            policy: if self.local_only {
                ProjectPolicy::LocalOnly
            } else {
                ProjectPolicy::Standard
            },
            local_only: self.local_only,
            allowed_providers: None,
            pinned_provider: None,
            pinned_model: None,
            paid_fallback_authorized: self.budget_given.then_some(false),
            pin_change_approved: false,
        })
    }

    /// Whether the row of `slug` is already stored, without writing. Another
    /// row is the owner's and is not replaced.
    pub(super) fn stored(&self, db: &Database, slug: &str) -> Result<bool, Failure> {
        let Some(wanted) = self.row(slug) else {
            return Ok(false);
        };
        if !db.has_route_policy_schema()? {
            return Ok(false);
        }
        let Some(found) = db.route_scope_setting(slug, RouteScopeKind::Project, slug)? else {
            return Ok(false);
        };
        let same = found.route_mode == wanted.route_mode
            && found.policy == wanted.policy
            && found.local_only == wanted.local_only
            && found.allowed_providers.is_none()
            && found.pinned_provider.is_none()
            && found.pinned_model.is_none()
            && found.paid_fallback_authorized == wanted.paid_fallback_authorized;
        if !same {
            return Err(format!("setup_conflict: route scope {slug}").into());
        }
        Ok(true)
    }

    /// Whether these values need a row at all.
    pub(super) fn writes_rows(&self) -> bool {
        self.local_only || self.budget_given
    }

    pub(super) fn write(
        &self,
        db: &mut Database,
        audit: &AuditLog,
        slug: &str,
        incomplete: &mut Vec<String>,
    ) -> Result<(), Failure> {
        let Some(row) = self.row(slug) else {
            return Ok(());
        };
        let target = "setup route scope";
        let detail = json!({
            "scope": "project",
            "local_only": row.local_only,
            "paid_fallback_authorized": row.paid_fallback_authorized,
        });
        record(audit, target, Some(slug), "started", &detail)?;
        db.set_route_scope_setting(&row, &SystemClock)?;
        if record(audit, target, Some(slug), "allowed", &detail).is_err() {
            incomplete.push(format!("{target} {slug}"));
        }
        Ok(())
    }
}

fn source(given: bool) -> &'static str {
    if given { "manifest" } else { "default" }
}

/// The Q299 skip default. Setup has no extension section and installs or
/// activates nothing.
pub(super) fn extensions() -> Value {
    json!({"enabled": [], "source": source(false)})
}

/// A `projects` record written before these values existed has the defaults.
pub(super) fn same_detail(step: &str, recorded: &Value, wanted: &Value) -> bool {
    let mut recorded = recorded.clone();
    if step == "projects"
        && let Some(recorded) = recorded.as_object_mut()
    {
        let omitted = Defaults {
            local_only: false,
            privacy_given: false,
            budget_given: false,
        };
        recorded
            .entry("privacy")
            .or_insert_with(|| omitted.privacy());
        recorded.entry("budget").or_insert_with(|| omitted.budget());
        recorded.entry("extensions").or_insert_with(extensions);
    }
    recorded == *wanted
}
