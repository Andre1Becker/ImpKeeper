//! WP06 integration boundary at the orchestrator: pre-request admission over
//! live WP02 authority and durable quota/breaker state, post-request
//! settlement, post-failure classification/failover with atomic decision and
//! action application, and revalidated quota-wait resume. No provider, model,
//! worker or network call happens here.

use impkeeper_context::{RotationReason, RotationResource};
use impkeeper_core::clock::Clock;
use impkeeper_core::ids::RandomSource;
use impkeeper_core::quota::{
    FailureClass, LimitScope, MAX_FAILOVER_EXCLUSIONS, ProjectPolicy, QuotaLabel, QuotaWindow,
    RouteScopeKind, ThresholdStage,
};
use impkeeper_core::redaction::PayloadRedactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::contract::{ErrorKind, ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{
    ExclusionReason, QuotaState, RouteCandidate, RouteDecision, RouteRequirements, RouteScopeEntry,
    RouteSelection, classify_error, evaluate_quota, evaluate_routes, plan_quota_wait,
    request_scope_entry, resolve_route_policy,
};
use impkeeper_storage::registry::Project;
use impkeeper_storage::{
    BreakerState, ContextEntryDraft, Database, DecisionExclusionDraft, FailoverActionDraft,
    FailoverAppliedAction, FailoverApplyDraft, FailoverContextBuildDraft, FailoverDecision,
    FailoverDecisionDraft, FailoverHandoverDraft, HandoverOutcome, LeaseProof,
    QuotaReservationLine, QuotaReserveDraft, QuotaSnapshot, StorageError, Task,
};
use serde::Serialize;

use crate::route_policy::route_entry_from_setting;
use crate::{
    AuthorityStores, Orchestrator, OrchestratorError, TaskAuthorityRefs, evaluate_authority,
};

/// Effective gate time: `max(raw clock, durable clock watermark)` when the
/// schema-17 health/clock tables exist, otherwise the previous raw clock.
pub(crate) fn gate_now(
    db: &impkeeper_storage::Database,
    clock: &dyn Clock,
) -> Result<i64, StorageError> {
    if db.has_health_clock_schema()? {
        db.effective_now(clock)
    } else {
        Ok(clock.now_unix_seconds())
    }
}

/// Deterministic breaker key for one provider route candidate.
pub fn route_breaker_key(provider: ProviderKind, account_id: &str, model: &str) -> String {
    format!(
        "provider:{}:account:{}:model:{}",
        provider.as_str(),
        account_id,
        model
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRequestDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub proof: impkeeper_storage::LeaseProof<'a>,
    pub reservation_id: &'a str,
    pub lines: &'a [impkeeper_storage::QuotaLineDraft<'a>],
    pub candidates: &'a [RouteCandidate],
    pub requirements: &'a RouteRequirements,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderRequestAdmission {
    pub route: RouteSelection,
    pub decision: RouteDecision,
    pub reservation: Vec<QuotaReservationLine>,
    pub threshold_stage: ThresholdStage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderFailureInput {
    Normalized(ErrorKind),
    Classified(FailureClass),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverHandoverFields<'a> {
    pub source_provider: &'a str,
    pub source_model: &'a str,
    pub source_session: &'a str,
    pub target_session: &'a str,
    pub checkpoint_version: u32,
    pub context_version: u32,
    pub target_context_tokens: Option<u64>,
    pub actor: &'a str,
    pub note: &'a str,
    pub build: Option<FailoverHandoverBuildFields<'a>>,
}

/// Inputs for building the canonical provider-neutral snapshot and one
/// `provider_change` rotation inside the atomic failover handover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailoverHandoverBuildFields<'a> {
    pub rotation_reason: RotationReason,
    pub resource: RotationResource,
    pub authority_entries: &'a [ContextEntryDraft<'a>],
    pub semantic_entries: &'a [ContextEntryDraft<'a>],
    pub loss_notes: &'a [&'a str],
}

pub struct ProviderFailureDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub failure: ProviderFailureInput,
    pub breaker_key: &'a str,
    pub breaker_failure_threshold: u32,
    pub breaker_open_duration_s: i64,
    pub quota_reset_at: Option<i64>,
    pub wait_attempt: u32,
    pub wait_policy: &'a BackoffPolicy,
    pub wait_limit_seconds: i64,
    pub wait_resume_policy: ResumePolicy,
    pub candidates: &'a [RouteCandidate],
    pub requirements: &'a RouteRequirements,
    pub handover: Option<&'a FailoverHandoverFields<'a>>,
    pub decision_note: &'a str,
    pub authority: Option<&'a AuthorityStores<'a>>,
    pub authority_refs: &'a TaskAuthorityRefs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailoverResolution {
    Recorded(FailoverDecision),
    WaitExhausted(FailoverDecision),
    Waiting {
        decision: FailoverDecision,
        task: Task,
    },
    Handover {
        decision: FailoverDecision,
        outcome: Box<HandoverOutcome>,
    },
}

pub struct QuotaResumeDraft<'a> {
    pub project_id: &'a str,
    pub task_id: &'a str,
    pub expected_task_version: u32,
    pub authority: Option<&'a AuthorityStores<'a>>,
    pub authority_refs: &'a TaskAuthorityRefs,
    pub candidates: &'a [RouteCandidate],
    pub requirements: &'a RouteRequirements,
}

fn stage_rank(stage: ThresholdStage) -> u8 {
    match stage {
        ThresholdStage::Normal => 0,
        ThresholdStage::PrepareAlternatives => 1,
        ThresholdStage::PrepareCheckpoint => 2,
        ThresholdStage::MoveNewWork => 3,
        ThresholdStage::Exhausted => 4,
    }
}

const QUOTA_WINDOWS: [QuotaWindow; 9] = [
    QuotaWindow::Request,
    QuotaWindow::Token,
    QuotaWindow::Concurrency,
    QuotaWindow::Model,
    QuotaWindow::Account,
    QuotaWindow::Daily,
    QuotaWindow::Session,
    QuotaWindow::Weekly,
    QuotaWindow::Subscription,
];

fn latest_candidate_snapshots(
    db: &Database,
    project_id: &str,
    candidate: &RouteCandidate,
) -> Result<Vec<QuotaSnapshot>, StorageError> {
    let mut rows = Vec::new();
    for (scope, scope_ref) in [
        (LimitScope::Provider, candidate.provider.as_str()),
        (LimitScope::Account, candidate.account_id.as_str()),
    ] {
        for window in QUOTA_WINDOWS {
            if let Some(row) = db.latest_quota_snapshot(project_id, scope, scope_ref, window)? {
                rows.push(row);
            }
        }
    }
    Ok(rows)
}

fn breaker_key_is_token(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

pub(crate) fn overlay_candidates(
    db: &Database,
    project_id: &str,
    candidates: &[RouteCandidate],
    now: i64,
) -> Result<Vec<RouteCandidate>, StorageError> {
    let mut prepared = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let mut state = QuotaState::unknown();
        let mut has_state = false;
        let mut best_rank = 0u8;
        let mut best_percent = 0u32;
        for snapshot in latest_candidate_snapshots(db, project_id, candidate)? {
            let candidate_state = QuotaState {
                label: snapshot.label,
                limit: snapshot.limit_value,
                used: snapshot.used_value,
                reset_at: snapshot.reset_at,
            };
            let evaluation = evaluate_quota(&candidate_state);
            let rank = stage_rank(evaluation.stage);
            let percent = evaluation.percent_used.unwrap_or(0);
            let candidate_known = candidate_state.label != QuotaLabel::Unknown;
            let current_known = has_state && state.label != QuotaLabel::Unknown;
            let better_known = percent == best_percent && candidate_known && !current_known;
            if !has_state
                || rank > best_rank
                || (rank == best_rank && percent > best_percent)
                || (rank == best_rank && better_known)
            {
                has_state = true;
                best_rank = rank;
                best_percent = percent;
                state = candidate_state;
            }
        }
        let key = route_breaker_key(candidate.provider, &candidate.account_id, &candidate.model);
        let breaker_open = if breaker_key_is_token(&key) {
            let record = db.read_breaker_state(project_id, &key)?;
            record.state == BreakerState::Open && record.open_until.is_some_and(|until| until > now)
        } else {
            false
        };
        let persistent_fault = if breaker_key_is_token(&key) && db.has_health_clock_schema()? {
            db.persistent_fault_open(project_id, &key)?
        } else {
            false
        };
        let mut route = candidate.clone();
        route.quota = state;
        route.breaker_open = breaker_open;
        route.persistent_fault = persistent_fault;
        prepared.push(route);
    }
    Ok(prepared)
}

fn max_stage(candidates: &[RouteCandidate]) -> ThresholdStage {
    candidates
        .iter()
        .map(|candidate| evaluate_quota(&candidate.quota).stage)
        .max_by_key(|stage| stage_rank(*stage))
        .unwrap_or(ThresholdStage::Normal)
}

fn authority_gate(
    db: &impkeeper_storage::Database,
    authority: Option<&AuthorityStores<'_>>,
    refs: &TaskAuthorityRefs,
    project_id: &str,
    task_id: &str,
    now: i64,
) -> Result<Option<&'static str>, StorageError> {
    let has_refs =
        !refs.approval_ids.is_empty() || !refs.grant_ids.is_empty() || refs.credential_id.is_some();
    match authority {
        None if has_refs => Ok(Some("authority_missing")),
        None => Ok(None),
        Some(stores) => evaluate_authority(db, stores, project_id, task_id, refs, now),
    }
}

fn scope_identity_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':'))
}

/// Applies stored route-scope settings (global, project, task) as narrowing
/// input around the caller's request scope. Previous-schema databases without
/// the route-policy tables keep the pre-migration behavior unchanged.
pub(crate) fn effective_route_requirements(
    db: &Database,
    project_id: &str,
    task_id: &str,
    request: &RouteRequirements,
    require_paid_fallback_opt_in: bool,
) -> Result<RouteRequirements, OrchestratorError> {
    if !db.has_route_policy_schema()? {
        return Ok(request.clone());
    }
    let mut stored: Vec<RouteScopeEntry> = Vec::new();
    if let Some(setting) = db.route_scope_setting("", RouteScopeKind::Global, "")? {
        stored.push(route_entry_from_setting(&setting)?);
    }
    if scope_identity_token(project_id) {
        if let Some(setting) =
            db.route_scope_setting(project_id, RouteScopeKind::Project, project_id)?
        {
            stored.push(route_entry_from_setting(&setting)?);
        }
        if scope_identity_token(task_id)
            && let Some(setting) =
                db.route_scope_setting(project_id, RouteScopeKind::Task, task_id)?
        {
            stored.push(route_entry_from_setting(&setting)?);
        }
    }
    let mut request_entry = request_scope_entry(request);
    if require_paid_fallback_opt_in {
        // A file opt-in is necessary, but stored policy can still deny it.
        // Other hosts keep the adapter's existing request-scope precedence.
        let stored_allows = stored
            .iter()
            .rev()
            .find_map(|entry| entry.paid_fallback_authorized)
            .unwrap_or(true);
        request_entry.paid_fallback_authorized =
            Some(request.paid_fallback_authorized && stored_allows);
    }
    let resolved = resolve_route_policy(&stored, &request_entry, request)
        .map_err(OrchestratorError::Failover)?;
    Ok(resolved.requirements)
}

/// Refusal or store failure of the shared route gate that chat replies and
/// conversation-linked tasks use before a provider call or dispatch.
pub(crate) enum RouteGateError {
    PolicyDenied,
    NewWorkMoved,
    NoEligibleRoute,
    Storage(StorageError),
}

/// Evaluates the route gate of one conversation-scoped request: the registry
/// project preset and the stored route scope narrow the request, durable quota,
/// breaker and fault state overlay the single active candidate, and the quota
/// threshold excludes new work. Read-only: nothing is reserved or written.
#[allow(clippy::too_many_arguments)]
pub(crate) fn route_gate(
    db: &Database,
    project: &Project,
    scope_id: &str,
    account_id: &str,
    model_id: &str,
    model_version: &str,
    chosen: bool,
    now: i64,
) -> Result<(), RouteGateError> {
    // `restricted` has no rules of its own yet, so it is at least as narrow
    // as `approved_providers`.
    let approved_only = matches!(
        project.policy_preset.as_str(),
        "approved_providers" | "restricted"
    );
    let request = RouteRequirements {
        // Approved providers come from the stored route-scope lists.
        policy: match project.policy_preset.as_str() {
            "standard" | "approved_providers" | "restricted" => ProjectPolicy::Standard,
            "local_only" => ProjectPolicy::LocalOnly,
            _ => return Err(RouteGateError::PolicyDenied),
        },
        local_only: project.policy_preset == "local_only",
        ..RouteRequirements::default()
    };
    let requirements = effective_route_requirements(db, &project.slug, scope_id, &request, false)
        .map_err(|error| match error {
        OrchestratorError::Storage(error) => RouteGateError::Storage(error),
        _ => RouteGateError::PolicyDenied,
    })?;
    if approved_only && requirements.allowed_providers.is_empty() {
        return Err(RouteGateError::PolicyDenied);
    }
    let provider = ProviderKind::OpenAiCompatible;
    let candidate = RouteCandidate {
        provider,
        account_id: account_id.to_string(),
        model: model_id.to_string(),
        model_version: model_version.to_string(),
        effort: None,
        route_class: RouteClass::Official,
        experimental_opted_in: false,
        external: !provider.is_local(),
        // The provider client asks the consent gate itself.
        consented: true,
        manual_selected: chosen,
        supports_tools: false,
        supports_structured: false,
        context_tokens: u64::MAX,
        quality_tier: 1,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::unknown(),
        cost_micros: 0,
        fallback_billed: false,
        disclosure_refused: false,
    };
    let prepared = overlay_candidates(db, &project.slug, &[candidate], now)
        .map_err(RouteGateError::Storage)?;
    let decision = evaluate_routes(&prepared, &requirements);
    let policy_excluded = decision
        .evaluations
        .iter()
        .flat_map(|evaluation| &evaluation.reasons)
        .any(|reason| {
            [
                ExclusionReason::PolicyLocalOnly,
                ExclusionReason::ProviderNotAllowed,
            ]
            .iter()
            .any(|policy| reason == policy.as_str())
        });
    match decision.selected {
        Some(selected)
            if !matches!(
                selected.quota_stage,
                ThresholdStage::MoveNewWork | ThresholdStage::Exhausted
            ) =>
        {
            Ok(())
        }
        Some(_) => Err(RouteGateError::NewWorkMoved),
        None if policy_excluded => Err(RouteGateError::PolicyDenied),
        None => Err(RouteGateError::NoEligibleRoute),
    }
}

fn apply_failover_with_proof(
    db: &mut Database,
    draft: FailoverApplyDraft<'_>,
    proof: Option<LeaseProof<'_>>,
    clock: &dyn Clock,
    redactor: &dyn PayloadRedactor,
) -> Result<impkeeper_storage::FailoverApplication, StorageError> {
    match proof {
        Some(proof) => db.apply_failover_fenced(draft, proof, clock, redactor),
        None => db.apply_failover(draft, clock, redactor),
    }
}

impl Orchestrator {
    /// Trusted-host pre-request gate. Reads durable labelled quota snapshots
    /// and breaker state (unknown/closed when absent), evaluates routes over
    /// the supplied catalogue/requirements, enforces the 65/80/90/100 %
    /// threshold rule for new work and reserves the multi-line quota bundle
    /// atomically. No provider call is made and a refusal writes no row.
    #[allow(clippy::too_many_arguments)]
    pub fn admit_provider_request(
        &mut self,
        draft: ProviderRequestDraft<'_>,
        stores: Option<&AuthorityStores<'_>>,
        refs: &TaskAuthorityRefs,
        clock: &dyn Clock,
    ) -> Result<ProviderRequestAdmission, OrchestratorError> {
        self.db.ensure_quota_failover_schema()?;
        if self.db.emergency_stop_state()?.active {
            return Err(OrchestratorError::Failover("emergency_stop_active"));
        }
        let now = gate_now(&self.db, clock)?;
        let task = self.db.get_task(draft.project_id, draft.task_id)?;
        if task.version != draft.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: draft.expected_task_version,
                found: task.version,
            }
            .into());
        }
        if let Some(label) = self
            .db
            .emergency_stop_task_gate(draft.project_id, draft.task_id)?
        {
            return Err(OrchestratorError::Failover(label));
        }
        if !matches!(
            task.status,
            TaskStatus::Planning | TaskStatus::Running | TaskStatus::Verifying
        ) {
            return Err(OrchestratorError::Failover("task_not_executing"));
        }
        let Some(lease) = self.db.get_lease(draft.project_id, draft.task_id)? else {
            return Err(OrchestratorError::Failover("lease_not_found"));
        };
        if lease.expires_at <= now {
            return Err(OrchestratorError::Failover("lease_expired"));
        }
        if lease.owner != draft.proof.owner || lease.lease_epoch != draft.proof.lease_epoch {
            return Err(OrchestratorError::Failover("stale_lease"));
        }
        if let Some(label) =
            authority_gate(&self.db, stores, refs, draft.project_id, draft.task_id, now)?
        {
            return Err(OrchestratorError::Failover(label));
        }
        let requirements = effective_route_requirements(
            &self.db,
            draft.project_id,
            draft.task_id,
            draft.requirements,
            false,
        )?;
        let prepared = overlay_candidates(&self.db, draft.project_id, draft.candidates, now)?;
        let decision = evaluate_routes(&prepared, &requirements);
        let Some(selection) = decision.selected.clone() else {
            return Err(OrchestratorError::Failover("no_eligible_route"));
        };
        match selection.quota_stage {
            ThresholdStage::MoveNewWork | ThresholdStage::Exhausted => {
                return Err(OrchestratorError::Failover("new_work_moved"));
            }
            ThresholdStage::PrepareCheckpoint
                if self
                    .db
                    .latest_checkpoint_version(draft.project_id, draft.task_id)?
                    .is_none() =>
            {
                return Err(OrchestratorError::Failover("missing_checkpoint"));
            }
            _ => {}
        }
        let reservation = self.db.reserve_quota(
            QuotaReserveDraft {
                project_id: draft.project_id,
                reservation_id: draft.reservation_id,
                lines: draft.lines,
            },
            clock,
        )?;
        Ok(ProviderRequestAdmission {
            threshold_stage: selection.quota_stage,
            route: selection,
            decision,
            reservation,
        })
    }

    /// Post-request settlement: reconciles actual usage against the reserved
    /// multi-line bundle. Refusals and rollbacks debit nothing.
    pub fn complete_provider_request(
        &mut self,
        project_id: &str,
        reservation_id: &str,
        actuals: &[u64],
        clock: &dyn Clock,
    ) -> Result<Vec<QuotaReservationLine>, OrchestratorError> {
        Ok(self
            .db
            .settle_quota(project_id, reservation_id, actuals, clock)?)
    }

    /// Post-failure handler: classifies the normalized failure, updates the
    /// durable breaker for transient classes, blocks on uncertain effects or
    /// failing live authority, evaluates alternative routes from durable
    /// state, and atomically records the decision with a quota wait, a
    /// provider-neutral failover handover, or no action. No provider or model
    /// call is made; permissions, grants, approvals or budget are never
    /// granted or spent.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_provider_failure(
        &mut self,
        draft: ProviderFailureDraft<'_>,
        clock: &dyn Clock,
        random: &mut dyn RandomSource,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FailoverResolution, OrchestratorError> {
        self.handle_provider_failure_with_billing_policy(draft, false, clock, random, redactor)
    }

    /// Lease-fenced provider-failure handler: validates the supplied lease
    /// proof inside the failover application transaction before any decision,
    /// wait, handover, task or event row is written.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_provider_failure_fenced(
        &mut self,
        draft: ProviderFailureDraft<'_>,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        random: &mut dyn RandomSource,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FailoverResolution, OrchestratorError> {
        self.handle_provider_failure_with_billing_policy_fenced(
            draft, false, proof, clock, random, redactor,
        )
    }

    /// Lease-fenced provider-failure handler with the explicit paid-fallback
    /// opt-in requirement used by the runner failover route.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_provider_failure_with_billing_policy_fenced(
        &mut self,
        draft: ProviderFailureDraft<'_>,
        require_paid_fallback_opt_in: bool,
        proof: LeaseProof<'_>,
        clock: &dyn Clock,
        random: &mut dyn RandomSource,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FailoverResolution, OrchestratorError> {
        self.handle_provider_failure_with_billing_policy_and_lease(
            draft,
            require_paid_fallback_opt_in,
            Some(proof),
            clock,
            random,
            redactor,
        )
    }

    pub(crate) fn handle_provider_failure_with_billing_policy(
        &mut self,
        draft: ProviderFailureDraft<'_>,
        require_paid_fallback_opt_in: bool,
        clock: &dyn Clock,
        random: &mut dyn RandomSource,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FailoverResolution, OrchestratorError> {
        self.handle_provider_failure_with_billing_policy_and_lease(
            draft,
            require_paid_fallback_opt_in,
            None,
            clock,
            random,
            redactor,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_provider_failure_with_billing_policy_and_lease(
        &mut self,
        draft: ProviderFailureDraft<'_>,
        require_paid_fallback_opt_in: bool,
        proof: Option<LeaseProof<'_>>,
        clock: &dyn Clock,
        random: &mut dyn RandomSource,
        redactor: &dyn PayloadRedactor,
    ) -> Result<FailoverResolution, OrchestratorError> {
        self.db.ensure_quota_failover_schema()?;
        let task = self.db.get_task(draft.project_id, draft.task_id)?;
        if task.version != draft.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: draft.expected_task_version,
                found: task.version,
            }
            .into());
        }
        let failure_class = match draft.failure {
            ProviderFailureInput::Normalized(kind) => {
                classify_error(kind).ok_or(OrchestratorError::Failover("not_a_failure"))?
            }
            ProviderFailureInput::Classified(class) => class,
        };
        if self.db.emergency_stop_state()?.active {
            return Err(OrchestratorError::Failover("emergency_stop_active"));
        }
        if let Some(label) = self
            .db
            .emergency_stop_task_gate(draft.project_id, draft.task_id)?
        {
            return Err(OrchestratorError::Failover(label));
        }
        if let Some(proof) = proof {
            let lease = self
                .db
                .get_lease(draft.project_id, draft.task_id)?
                .ok_or_else(|| StorageError::LeaseNotFound {
                    task_id: draft.task_id.to_string(),
                })?;
            let now = gate_now(&self.db, clock)?;
            if lease.owner != proof.owner || lease.lease_epoch != proof.lease_epoch {
                return Err(StorageError::StaleLease {
                    task_id: draft.task_id.to_string(),
                }
                .into());
            }
            if now >= lease.expires_at {
                return Err(StorageError::LeaseExpired {
                    task_id: draft.task_id.to_string(),
                }
                .into());
            }
        }
        let requirements = effective_route_requirements(
            &self.db,
            draft.project_id,
            draft.task_id,
            draft.requirements,
            require_paid_fallback_opt_in,
        )?;
        let now = gate_now(&self.db, clock)?;
        self.db.record_breaker_failure(
            draft.project_id,
            draft.breaker_key,
            failure_class,
            draft.breaker_failure_threshold,
            draft.breaker_open_duration_s,
            clock,
        )?;
        if self
            .db
            .has_unreconciled_journal(draft.project_id, draft.task_id)?
        {
            return Err(OrchestratorError::ReconciliationRequired);
        }
        if let Some(label) = authority_gate(
            &self.db,
            draft.authority,
            draft.authority_refs,
            draft.project_id,
            draft.task_id,
            now,
        )? {
            return Err(OrchestratorError::Failover(label));
        }
        let prepared = overlay_candidates(&self.db, draft.project_id, draft.candidates, now)?;
        let decision = evaluate_routes(&prepared, &requirements);
        let threshold_stage = decision
            .selected
            .as_ref()
            .map(|selection| selection.quota_stage)
            .unwrap_or_else(|| max_stage(&prepared));

        let mut exclusion_owned: Vec<(String, String, String)> = Vec::new();
        for evaluation in &decision.evaluations {
            if evaluation.eligible {
                continue;
            }
            // Deterministic cap: the decision record keeps the first 16
            // provider/model/reason entries in evaluation and reason order.
            for reason in &evaluation.reasons {
                if exclusion_owned.len() >= MAX_FAILOVER_EXCLUSIONS {
                    break;
                }
                exclusion_owned.push((
                    evaluation.provider.as_str().to_string(),
                    evaluation.model.clone(),
                    reason.clone(),
                ));
            }
        }
        let exclusion_drafts: Vec<DecisionExclusionDraft<'_>> = exclusion_owned
            .iter()
            .map(|(provider, model, reason)| DecisionExclusionDraft {
                provider,
                model,
                reason,
            })
            .collect();

        let has_quota_exclusion = decision.evaluations.iter().any(|evaluation| {
            evaluation
                .reasons
                .iter()
                .any(|reason| reason == "quota_exhausted")
        });
        let has_budget_exclusion = decision.evaluations.iter().any(|evaluation| {
            evaluation
                .reasons
                .iter()
                .any(|reason| reason == "budget_insufficient")
        });

        let selected = decision.selected.clone();
        let selected_provider = selected
            .as_ref()
            .map(|selection| selection.provider.as_str().to_string());
        let selected_model = selected.as_ref().map(|selection| selection.model.clone());
        let selected_effort = selected
            .as_ref()
            .and_then(|selection| selection.effort.map(|effort| effort.as_str().to_string()));
        let paid_fallback_authorized = requirements.paid_fallback_authorized;
        let paid_fallback_billed = decision.paid_fallback_billed;
        let route_mode = requirements.route_mode;
        let policy = requirements.policy;

        let make_decision = || FailoverDecisionDraft {
            project_id: draft.project_id,
            task_id: draft.task_id,
            failure_class,
            route_mode,
            policy,
            selected_provider: selected_provider.as_deref(),
            selected_model: selected_model.as_deref(),
            selected_effort: selected_effort.as_deref(),
            threshold_stage,
            paid_fallback_authorized,
            paid_fallback_billed,
            exclusions: &exclusion_drafts,
            note: draft.decision_note,
        };

        let mut wait_exhausted = false;
        let application = if let Some(selection) = selected.as_ref() {
            let handover = draft
                .handover
                .ok_or(OrchestratorError::Failover("failover_handover_missing"))?;
            let target_provider = selection.provider.as_str().to_string();
            let target_model = selection.model.clone();
            let handover_draft = FailoverHandoverDraft {
                source_provider: handover.source_provider,
                source_model: handover.source_model,
                target_provider: &target_provider,
                target_model: &target_model,
                source_session: handover.source_session,
                target_session: handover.target_session,
                checkpoint_version: handover.checkpoint_version,
                context_version: handover.context_version,
                target_context_tokens: handover.target_context_tokens,
                actor: handover.actor,
                note: handover.note,
                build: handover.build.map(|build| FailoverContextBuildDraft {
                    rotation_reason: build.rotation_reason,
                    resource: build.resource,
                    authority_entries: build.authority_entries,
                    semantic_entries: build.semantic_entries,
                    loss_notes: build.loss_notes,
                }),
            };
            apply_failover_with_proof(
                &mut self.db,
                FailoverApplyDraft {
                    project_id: draft.project_id,
                    task_id: draft.task_id,
                    expected_task_version: draft.expected_task_version,
                    decision: make_decision(),
                    action: FailoverActionDraft::Handover(handover_draft),
                },
                proof,
                clock,
                redactor,
            )?
        } else {
            let wait_reason = if failure_class == FailureClass::Quota || has_quota_exclusion {
                Some(WaitReason::Quota)
            } else if has_budget_exclusion {
                Some(WaitReason::Budget)
            } else {
                None
            };
            if let Some(reason) = wait_reason {
                let plan = plan_quota_wait(
                    draft.quota_reset_at,
                    draft.wait_attempt,
                    draft.wait_policy,
                    now,
                    random,
                    draft.wait_limit_seconds,
                )
                .map_err(OrchestratorError::Failover)?;
                if plan.attempts_exhausted {
                    wait_exhausted = true;
                    apply_failover_with_proof(
                        &mut self.db,
                        FailoverApplyDraft {
                            project_id: draft.project_id,
                            task_id: draft.task_id,
                            expected_task_version: draft.expected_task_version,
                            decision: make_decision(),
                            action: FailoverActionDraft::RecordOnly,
                        },
                        proof,
                        clock,
                        redactor,
                    )?
                } else {
                    let next_eligible_at = plan
                        .next_eligible_at
                        .ok_or(OrchestratorError::Failover("quota_wait_time"))?;
                    apply_failover_with_proof(
                        &mut self.db,
                        FailoverApplyDraft {
                            project_id: draft.project_id,
                            task_id: draft.task_id,
                            expected_task_version: draft.expected_task_version,
                            decision: make_decision(),
                            action: FailoverActionDraft::Wait {
                                reason,
                                resume_policy: draft.wait_resume_policy,
                                next_eligible_at: Some(next_eligible_at),
                                wait_source: plan.source,
                            },
                        },
                        proof,
                        clock,
                        redactor,
                    )?
                }
            } else {
                apply_failover_with_proof(
                    &mut self.db,
                    FailoverApplyDraft {
                        project_id: draft.project_id,
                        task_id: draft.task_id,
                        expected_task_version: draft.expected_task_version,
                        decision: make_decision(),
                        action: FailoverActionDraft::RecordOnly,
                    },
                    proof,
                    clock,
                    redactor,
                )?
            }
        };
        let decision_record = application.decision;
        match application.action {
            FailoverAppliedAction::Handover(outcome) => Ok(FailoverResolution::Handover {
                decision: decision_record,
                outcome,
            }),
            FailoverAppliedAction::Waited { task } => Ok(FailoverResolution::Waiting {
                decision: decision_record,
                task,
            }),
            FailoverAppliedAction::Recorded => {
                if wait_exhausted {
                    Ok(FailoverResolution::WaitExhausted(decision_record))
                } else {
                    Ok(FailoverResolution::Recorded(decision_record))
                }
            }
        }
    }

    /// Explicit revalidated resume of a due `waiting_for_quota` task. Refuses
    /// without mutation when the wait is early, the checkpoint is missing,
    /// live WP02 authority fails or fresh durable quota/route state still
    /// makes the task ineligible. Queues only eligible work.
    pub fn resume_quota_wait(
        &mut self,
        draft: QuotaResumeDraft<'_>,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        self.resume_quota_wait_with_billing_policy(draft, false, clock, redactor)
    }

    pub(crate) fn resume_quota_wait_with_billing_policy(
        &mut self,
        draft: QuotaResumeDraft<'_>,
        require_paid_fallback_opt_in: bool,
        clock: &dyn Clock,
        redactor: &dyn PayloadRedactor,
    ) -> Result<Task, OrchestratorError> {
        self.db.ensure_quota_failover_schema()?;
        if self.db.emergency_stop_state()?.active {
            return Err(OrchestratorError::Failover("emergency_stop_active"));
        }
        let now = gate_now(&self.db, clock)?;
        let task = self.db.get_task(draft.project_id, draft.task_id)?;
        if task.version != draft.expected_task_version {
            return Err(StorageError::VersionConflict {
                task_id: task.task_id.clone(),
                expected: draft.expected_task_version,
                found: task.version,
            }
            .into());
        }
        if task.status != TaskStatus::WaitingForQuota {
            return Err(OrchestratorError::Failover("quota_wait_state"));
        }
        if task.next_eligible_at.is_some_and(|eligible| eligible > now) {
            return Err(StorageError::Quota("quota_wait_not_due").into());
        }
        if self
            .db
            .latest_checkpoint_version(draft.project_id, draft.task_id)?
            .is_none()
        {
            return Err(StorageError::MissingCheckpoint {
                task_id: draft.task_id.to_string(),
            }
            .into());
        }
        if let Some(label) = authority_gate(
            &self.db,
            draft.authority,
            draft.authority_refs,
            draft.project_id,
            draft.task_id,
            now,
        )? {
            return Err(OrchestratorError::Failover(label));
        }
        let requirements = effective_route_requirements(
            &self.db,
            draft.project_id,
            draft.task_id,
            draft.requirements,
            require_paid_fallback_opt_in,
        )?;
        let prepared = overlay_candidates(&self.db, draft.project_id, draft.candidates, now)?;
        let decision = evaluate_routes(&prepared, &requirements);
        let Some(selection) = decision.selected else {
            return Err(OrchestratorError::Failover("quota_still_exhausted"));
        };
        if matches!(
            selection.quota_stage,
            ThresholdStage::MoveNewWork | ThresholdStage::Exhausted
        ) {
            return Err(OrchestratorError::Failover("quota_still_exhausted"));
        }
        Ok(self.db.resume_task(
            draft.project_id,
            draft.task_id,
            draft.expected_task_version,
            clock,
            redactor,
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use impkeeper_core::clock::FixedClock;
    use impkeeper_core::ids::DeterministicRandom;
    use impkeeper_core::quota::{ProjectPolicy, RouteMode};
    use impkeeper_storage::RouteScopeSettingDraft;

    #[test]
    fn legacy_hosts_keep_request_scope_billing_precedence() {
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = FixedClock::new(1_000);
        let mut orch = Orchestrator::open(
            dir.path().join("billing-policy.sqlite"),
            &clock,
            &mut DeterministicRandom::new(1),
        )
        .expect("open orchestrator");
        for stored in [true, false] {
            orch.set_route_scope_setting(
                RouteScopeSettingDraft {
                    project_id: "project".into(),
                    scope: RouteScopeKind::Project,
                    scope_ref: "project".into(),
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    local_only: false,
                    allowed_providers: None,
                    pinned_provider: None,
                    pinned_model: None,
                    paid_fallback_authorized: Some(stored),
                    pin_change_approved: false,
                },
                None,
                &clock,
            )
            .expect("store billing policy");
            for requested in [true, false] {
                let requirements = RouteRequirements {
                    paid_fallback_authorized: requested,
                    ..RouteRequirements::default()
                };
                for (opt_in, expected) in
                    [(false, requested || stored), (true, requested && stored)]
                {
                    let resolved = effective_route_requirements(
                        orch.database(),
                        "project",
                        "task",
                        &requirements,
                        opt_in,
                    )
                    .expect("resolve billing policy");
                    assert_eq!(resolved.paid_fallback_authorized, expected);
                }
            }
        }
    }
}
