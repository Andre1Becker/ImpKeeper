use std::path::{Path, PathBuf};
mod support;
use std::sync::Arc;

use impkeeper_core::clock::{Clock, FixedClock};
use rusqlite::Connection;
use serde_json::json;
use std::str::FromStr;

use impkeeper_core::event::EventType;
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::quota::{
    LimitScope, ProjectPolicy, QuotaLabel, QuotaWindow, RouteMode, RouteScopeKind,
};
use impkeeper_core::redaction::Redactor;
use impkeeper_core::task::{ResumePolicy, TaskStatus, WaitReason};
use impkeeper_orchestrator::{
    CheckpointDraft, FailoverResolution, Orchestrator, OrchestratorError, PinChangeApproval,
    ProviderFailureDraft, ProviderFailureInput, QuotaResumeDraft, RouteExplanationRequest,
    RouteScopeResolveDraft, pin_change_approval_scope,
};
use impkeeper_providers::backoff::BackoffPolicy;
use impkeeper_providers::capability::{CapabilityRegistry, ConsentDecision, ProjectConstraints};
use impkeeper_providers::contract::{Effort, ProviderKind, RouteClass};
use impkeeper_providers::quota_failover::{QuotaState, RouteCandidate, RouteRequirements};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_storage::{
    Database, LeaseProof, MIGRATIONS, QuotaLineDraft, QuotaSnapshotDraft, QuotaWaitDraft,
    ReplayOutcome, RouteExplanationDraft, RouteExplanationEvaluationInput, RouteScopeSettingDraft,
    RouteScopeStackEntryInput, RouteSettingSources, StorageError,
};

const PROJECT: &str = "project";
const OTHER: &str = "other-project";
const NOW: i64 = 1_767_225_600;
const CANARY: &str = "fixture-route-scope-canary-wp06";

struct SharedClock(Arc<FixedClock>);

impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn open_orch(path: &Path, clock: &FixedClock) -> Orchestrator {
    let mut orch = Orchestrator::open(path, clock, &mut DeterministicRandom::new(7))
        .expect("open orchestrator");
    support::activate_orchestrator(&mut orch);
    orch
}

fn create_task(orch: &mut Orchestrator, clock: &FixedClock, task: &str) {
    orch.database_mut()
        .create_task(PROJECT, task, clock, &Redactor::empty())
        .expect("create task");
}

fn draft(project: &str, scope: RouteScopeKind, scope_ref: &str) -> RouteScopeSettingDraft {
    RouteScopeSettingDraft {
        project_id: project.to_string(),
        scope,
        scope_ref: scope_ref.to_string(),
        route_mode: RouteMode::Automatic,
        policy: ProjectPolicy::Standard,
        local_only: false,
        allowed_providers: None,
        pinned_provider: None,
        pinned_model: None,
        paid_fallback_authorized: None,
        pin_change_approved: false,
    }
}

fn candidate(
    provider: ProviderKind,
    account: &str,
    model: &str,
    route_class: RouteClass,
) -> RouteCandidate {
    RouteCandidate {
        provider,
        account_id: account.to_string(),
        model: model.to_string(),
        model_version: "v1".into(),
        effort: Some(Effort::Medium),
        route_class,
        experimental_opted_in: false,
        external: !provider.is_local(),
        consented: true,
        manual_selected: false,
        supports_tools: true,
        supports_structured: true,
        context_tokens: 200_000,
        quality_tier: 3,
        subscription: false,
        available: true,
        breaker_open: false,
        persistent_fault: false,
        quota: QuotaState::unknown(),
        cost_micros: 100,
        fallback_billed: false,
        disclosure_refused: false,
    }
}

fn label<T>(result: Result<T, OrchestratorError>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) => error.label().to_string(),
    }
}

fn open_registry(path: &Path, clock: &Arc<FixedClock>) -> CapabilityRegistry {
    let clock: Arc<dyn Clock> = Arc::new(SharedClock(clock.clone()));
    CapabilityRegistry::open(path, clock).expect("open registry")
}

fn providers(list: &[ProviderKind]) -> Vec<String> {
    list.iter()
        .map(|provider| provider.as_str().to_string())
        .collect()
}

#[test]
fn narrowing_precedence_covers_stored_scopes_and_gates() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("scope.sqlite");
    let registry_path = dir.path().join("registry.sqlite");
    let clock = FixedClock::new(NOW);
    let shared = Arc::new(FixedClock::new(NOW));
    let redactor = Redactor::new([CANARY]).unwrap();
    let mut orch = open_orch(&db_path, &clock);
    let registry = open_registry(&registry_path, &shared);
    create_task(&mut orch, &clock, "scope-task");
    create_task(&mut orch, &clock, "gate-task");
    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-a",
            "gpt",
            "v1",
            ConsentDecision::Enabled,
        )
        .unwrap();
    registry
        .decide_consent(
            ProviderKind::Anthropic,
            "acct-b",
            "claude",
            "v1",
            ConsentDecision::Enabled,
        )
        .unwrap();
    registry
        .decide_consent(
            ProviderKind::OllamaLocal,
            "local",
            "llama",
            "v1",
            ConsentDecision::Enabled,
        )
        .unwrap();

    let mut global = draft("", RouteScopeKind::Global, "");
    global.route_mode = RouteMode::Quality;
    orch.set_route_scope_setting(global, None, &clock).unwrap();
    let mut project = draft(PROJECT, RouteScopeKind::Project, PROJECT);
    project.policy = ProjectPolicy::ApprovedProviders;
    project.allowed_providers = Some(providers(&[ProviderKind::OpenAi]));
    orch.set_route_scope_setting(project, None, &clock).unwrap();
    let mut agent = draft(PROJECT, RouteScopeKind::Agent, "planner");
    agent.route_mode = RouteMode::LocalFirst;
    agent.policy = ProjectPolicy::Restricted;
    agent.allowed_providers = Some(providers(&[
        ProviderKind::OpenAi,
        ProviderKind::Anthropic,
        ProviderKind::OllamaLocal,
    ]));
    orch.set_route_scope_setting(agent, None, &clock).unwrap();
    let mut task = draft(PROJECT, RouteScopeKind::Task, "scope-task");
    task.allowed_providers = Some(providers(&[
        ProviderKind::OpenAi,
        ProviderKind::OllamaLocal,
    ]));
    task.paid_fallback_authorized = Some(true);
    orch.set_route_scope_setting(task, None, &clock).unwrap();

    let openai = candidate(ProviderKind::OpenAi, "acct-a", "gpt", RouteClass::Official);
    let anthropic = candidate(
        ProviderKind::Anthropic,
        "acct-b",
        "claude",
        RouteClass::Official,
    );
    let ollama = candidate(
        ProviderKind::OllamaLocal,
        "local",
        "llama",
        RouteClass::Official,
    );
    let candidates = vec![openai.clone(), anthropic.clone(), ollama.clone()];
    let request = RouteRequirements::default();
    let resolved = orch
        .resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "scope-task",
                agent_id: Some("planner"),
                request: &request,
                candidates: &candidates,
            },
            &registry,
        )
        .expect("resolve");
    assert_eq!(resolved.requirements.route_mode, RouteMode::LocalFirst);
    assert_eq!(resolved.effective.sources.route_mode, RouteScopeKind::Agent);
    assert_eq!(
        resolved.requirements.policy,
        ProjectPolicy::ApprovedProviders
    );
    assert_eq!(resolved.effective.sources.policy, RouteScopeKind::Project);
    assert_eq!(
        resolved.requirements.allowed_providers,
        vec![ProviderKind::OpenAi]
    );
    assert_eq!(
        resolved.effective.sources.allowed_providers,
        RouteScopeKind::Task
    );
    assert!(resolved.requirements.paid_fallback_authorized);
    assert_eq!(
        resolved.effective.sources.paid_fallback_authorized,
        RouteScopeKind::Task
    );
    let selected = resolved.decision.selected.as_ref().expect("selected route");
    assert_eq!(selected.provider, ProviderKind::OpenAi);
    let anthropic_eval = resolved
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.provider == ProviderKind::Anthropic)
        .unwrap();
    assert!(!anthropic_eval.eligible);
    assert!(
        anthropic_eval
            .reasons
            .contains(&"provider_not_allowed".into())
    );
    let ollama_eval = resolved
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.provider == ProviderKind::OllamaLocal)
        .unwrap();
    assert!(!ollama_eval.eligible);

    // A narrower request scope can only narrow, never widen the stored policy.
    let narrowed_request = RouteRequirements {
        route_mode: RouteMode::Manual,
        ..RouteRequirements::default()
    };
    let narrowed = orch
        .resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "scope-task",
                agent_id: Some("planner"),
                request: &narrowed_request,
                candidates: &candidates,
            },
            &registry,
        )
        .unwrap();
    assert_eq!(narrowed.requirements.route_mode, RouteMode::Manual);
    assert_eq!(
        narrowed.effective.sources.route_mode,
        RouteScopeKind::Request
    );
    assert_eq!(
        narrowed.requirements.allowed_providers,
        vec![ProviderKind::OpenAi]
    );
    let widened_request = RouteRequirements {
        policy: ProjectPolicy::Standard,
        allowed_providers: vec![ProviderKind::Anthropic],
        ..RouteRequirements::default()
    };
    let widened = orch
        .resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "scope-task",
                agent_id: Some("planner"),
                request: &widened_request,
                candidates: &candidates,
            },
            &registry,
        )
        .unwrap();
    assert_eq!(
        widened.requirements.policy,
        ProjectPolicy::ApprovedProviders
    );
    assert!(widened.requirements.allowed_providers.is_empty());
    assert!(widened.decision.selected.is_none());
    let local_request = RouteRequirements {
        local_only: true,
        ..RouteRequirements::default()
    };
    let local = orch
        .resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "scope-task",
                agent_id: Some("planner"),
                request: &local_request,
                candidates: &candidates,
            },
            &registry,
        )
        .unwrap();
    assert!(local.requirements.local_only);
    assert_eq!(local.effective.sources.local_only, RouteScopeKind::Request);

    // An explicit allowed-provider list is enforced even under a standard policy.
    let plain = "plain-project";
    orch.database_mut()
        .create_task(plain, "allow-task", &clock, &redactor)
        .unwrap();
    let mut allow_setting = draft(plain, RouteScopeKind::Task, "allow-task");
    allow_setting.allowed_providers = Some(vec!["openai".into()]);
    orch.set_route_scope_setting(allow_setting.clone(), None, &clock)
        .unwrap();
    let allowed = orch
        .resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: plain,
                task_id: "allow-task",
                agent_id: None,
                request: &request,
                candidates: &[openai.clone(), anthropic.clone()],
            },
            &registry,
        )
        .unwrap();
    assert_eq!(
        allowed.requirements.policy,
        ProjectPolicy::ApprovedProviders
    );
    assert_eq!(allowed.effective.sources.policy, RouteScopeKind::Task);
    let excluded = allowed
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.provider == ProviderKind::Anthropic)
        .unwrap();
    assert!(!excluded.eligible);
    assert!(excluded.reasons.contains(&"provider_not_allowed".into()));
    allow_setting.allowed_providers = Some(Vec::new());
    orch.set_route_scope_setting(allow_setting, None, &clock)
        .unwrap();
    let none_allowed = orch
        .resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: plain,
                task_id: "allow-task",
                agent_id: None,
                request: &request,
                candidates: &[openai.clone(), anthropic.clone()],
            },
            &registry,
        )
        .unwrap();
    assert!(none_allowed.decision.selected.is_none());
    assert!(
        none_allowed
            .decision
            .evaluations
            .iter()
            .all(|evaluation| { evaluation.reasons.contains(&"provider_not_allowed".into()) })
    );
    orch.clear_route_scope_setting(plain, RouteScopeKind::Task, "allow-task", None, &clock)
        .unwrap();
    let request_allow = RouteRequirements {
        allowed_providers: vec![ProviderKind::OpenAi],
        ..RouteRequirements::default()
    };
    let request_allowed = orch
        .resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: plain,
                task_id: "allow-task",
                agent_id: None,
                request: &request_allow,
                candidates: &[openai.clone(), anthropic.clone()],
            },
            &registry,
        )
        .unwrap();
    assert_eq!(
        request_allowed.requirements.policy,
        ProjectPolicy::ApprovedProviders
    );
    let excluded = request_allowed
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.provider == ProviderKind::Anthropic)
        .unwrap();
    assert!(!excluded.eligible);
    assert!(excluded.reasons.contains(&"provider_not_allowed".into()));
    // More than 64 candidates fail the resolution cap.
    let many = vec![openai.clone(); 65];
    assert_eq!(
        label(orch.resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: plain,
                task_id: "allow-task",
                agent_id: None,
                request: &request,
                candidates: &many,
            },
            &registry,
        )),
        "route_scope_candidates"
    );

    // Stored settings narrow the admission gate without any explanation write.
    let claimed = orch
        .claim_next("project", "worker", 600, &clock, &Redactor::empty())
        .unwrap()
        .expect("claim gate task");
    let task_version = claimed.task.version;
    let lease_owner = claimed.lease.owner.clone();
    let lease_epoch = claimed.lease.lease_epoch;
    orch.record_quota_snapshot(
        QuotaSnapshotDraft {
            project_id: PROJECT,
            scope: LimitScope::Provider,
            scope_ref: "openai",
            window: QuotaWindow::Request,
            label: QuotaLabel::Reported,
            limit_value: Some(100),
            used_value: Some(10),
            reset_at: None,
            window_label: None,
        },
        &clock,
    )
    .unwrap();
    let lines = [QuotaLineDraft {
        scope: LimitScope::Provider,
        scope_ref: "openai",
        window: QuotaWindow::Request,
        amount: 5,
    }];
    let refused = label(orch.admit_provider_request(
        impkeeper_orchestrator::ProviderRequestDraft {
            project_id: PROJECT,
            task_id: &claimed.task.task_id,
            expected_task_version: task_version,
            proof: LeaseProof {
                owner: &lease_owner,
                lease_epoch,
            },
            reservation_id: "scope-r-refused",
            lines: &lines,
            candidates: std::slice::from_ref(&anthropic),
            requirements: &request,
        },
        None,
        &impkeeper_orchestrator::TaskAuthorityRefs::default(),
        &clock,
    ));
    assert_eq!(refused, "no_eligible_route");
    assert!(matches!(
        orch.database()
            .list_quota_reservation_lines(PROJECT, "scope-r-refused"),
        Err(StorageError::Quota("quota_reservation_missing"))
    ));
    let admitted = orch
        .admit_provider_request(
            impkeeper_orchestrator::ProviderRequestDraft {
                project_id: PROJECT,
                task_id: &claimed.task.task_id,
                expected_task_version: task_version,
                proof: LeaseProof {
                    owner: &lease_owner,
                    lease_epoch,
                },
                reservation_id: "scope-r-ok",
                lines: &lines,
                candidates: std::slice::from_ref(&openai),
                requirements: &request,
            },
            None,
            &impkeeper_orchestrator::TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("admit");
    assert_eq!(admitted.route.provider, ProviderKind::OpenAi);
    assert_eq!(
        admitted.reservation[0].state,
        impkeeper_core::quota::ReservationState::Reserved
    );

    let version_before = orch
        .database()
        .get_task(PROJECT, "scope-task")
        .unwrap()
        .version;
    let canary_note = format!("scope explanation {CANARY}");
    let explanation = orch
        .record_route_explanation(
            RouteExplanationRequest {
                project_id: PROJECT,
                task_id: "scope-task",
                resolved: &resolved,
                note: &canary_note,
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(explanation.seq, 1);
    assert!(!explanation.note.contains(CANARY));
    let stored = orch
        .list_route_selection_explanations(PROJECT, "scope-task")
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].stack.len(), 5);
    assert_eq!(stored[0].stack[0].scope, RouteScopeKind::Global);
    assert_eq!(stored[0].stack[4].scope, RouteScopeKind::Request);
    assert_eq!(stored[0].effective.route_mode, RouteMode::LocalFirst);
    assert_eq!(stored[0].effective.policy, ProjectPolicy::ApprovedProviders);
    assert_eq!(stored[0].effective.allowed_providers, vec!["openai"]);
    assert_eq!(
        stored[0].effective.sources.route_mode,
        RouteScopeKind::Agent
    );
    assert_eq!(
        stored[0].effective.sources.allowed_providers,
        RouteScopeKind::Task
    );
    assert_eq!(stored[0].selected_provider.as_deref(), Some("openai"));
    assert_eq!(stored[0].evaluations.len(), 3);
    assert!(!stored[0].note.contains(CANARY));
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "scope-task")
            .unwrap()
            .version,
        version_before
    );
    let replay = orch.database().replay(PROJECT, "scope-task", None).unwrap();
    let ReplayOutcome::Events(page) = replay else {
        panic!("expected replay events");
    };
    assert!(page.events.iter().any(|event| {
        event.event_type == EventType::RouteSelectionExplained
            && event.payload["seq"] == json!(1)
            && event.payload["effective"]["route_mode"] == json!("local_first")
    }));
    assert_eq!(
        EventType::from_str("route_selection_explained").unwrap(),
        EventType::RouteSelectionExplained
    );

    // A canary in an identity field fails closed before any row is written.
    let fail_closed = RouteExplanationDraft {
        project_id: PROJECT.to_string(),
        task_id: "scope-task".into(),
        stack: vec![RouteScopeStackEntryInput {
            scope: RouteScopeKind::Request,
            scope_ref: String::new(),
            route_mode: RouteMode::Automatic,
            policy: ProjectPolicy::Standard,
            local_only: false,
            allowed_providers: None,
            pinned_provider: None,
            pinned_model: None,
            paid_fallback_authorized: None,
        }],
        effective: impkeeper_storage::EffectiveRoutePolicyInput {
            route_mode: RouteMode::Automatic,
            policy: ProjectPolicy::Standard,
            local_only: false,
            allowed_providers: Vec::new(),
            pinned_provider: None,
            pinned_model: None,
            paid_fallback_authorized: false,
            sources: RouteSettingSources {
                route_mode: RouteScopeKind::Request,
                policy: RouteScopeKind::Request,
                local_only: RouteScopeKind::Request,
                allowed_providers: RouteScopeKind::Request,
                pinned_provider: None,
                pinned_model: None,
                paid_fallback_authorized: RouteScopeKind::Request,
            },
        },
        selected_provider: Some("openai".into()),
        selected_model: Some(CANARY.into()),
        selected_effort: None,
        evaluations: vec![RouteExplanationEvaluationInput {
            provider: "openai".into(),
            account_id: "acct-a".into(),
            model: CANARY.into(),
            eligible: true,
            reasons: Vec::new(),
        }],
        note: "canary selection".into(),
    };
    assert!(matches!(
        orch.database_mut()
            .record_route_selection_explanation(&fail_closed, &clock, &redactor),
        Err(StorageError::RoutePolicy("route_explanation_redaction"))
    ));
    assert_eq!(
        orch.list_route_selection_explanations(PROJECT, "scope-task")
            .unwrap()
            .len(),
        1
    );
    for bytes in [
        std::fs::read(&db_path).unwrap(),
        std::fs::read(db_path.with_extension("sqlite-wal")).unwrap_or_default(),
    ] {
        assert!(
            !bytes
                .windows(CANARY.len())
                .any(|window| window == CANARY.as_bytes())
        );
    }
}

#[test]
fn pin_change_requires_exact_scope_approval() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("pin.sqlite");
    let registry_path = dir.path().join("registry.sqlite");
    let clock = FixedClock::new(NOW);
    let shared = Arc::new(FixedClock::new(NOW));
    let approvals = ApprovalStore::new(Box::new(SharedClock(shared.clone())));
    let mut orch = open_orch(&db_path, &clock);
    let registry = open_registry(&registry_path, &shared);
    create_task(&mut orch, &clock, "pin-task");

    let mut pin = draft(PROJECT, RouteScopeKind::Task, "pin-task");
    pin.pinned_model = Some("gpt".into());
    assert_eq!(
        label(orch.set_route_scope_setting(pin.clone(), None, &clock)),
        "pin_approval_required"
    );
    assert!(
        orch.database()
            .route_scope_setting(PROJECT, RouteScopeKind::Task, "pin-task")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        label(orch.set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: "approval-999999",
            }),
            &clock
        )),
        "pin_approval_missing"
    );

    let expected =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "pin-task", None, Some("gpt"));
    let pending_id = approvals
        .submit(expected.clone(), None, true)
        .expect("submit pending");
    assert_eq!(
        label(orch.set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &pending_id,
            }),
            &clock
        )),
        "pin_approval_pending"
    );
    approvals
        .approve(&pending_id, &expected, "owner", None)
        .expect("approve");

    let wrong =
        pin_change_approval_scope(OTHER, RouteScopeKind::Task, "pin-task", None, Some("gpt"));
    let wrong_id = approvals.submit(wrong.clone(), None, true).unwrap();
    approvals.approve(&wrong_id, &wrong, "owner", None).unwrap();
    assert_eq!(
        label(orch.set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &wrong_id,
            }),
            &clock
        )),
        "pin_approval_mismatch"
    );
    assert!(
        orch.database()
            .route_scope_setting(PROJECT, RouteScopeKind::Task, "pin-task")
            .unwrap()
            .is_none()
    );

    let denied_scope =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "pin-task", None, Some("gpt"));
    let denied_id = approvals.submit(denied_scope.clone(), None, true).unwrap();
    approvals.deny(&denied_id).unwrap();
    assert_eq!(
        label(orch.set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &denied_id,
            }),
            &clock
        )),
        "pin_approval_denied"
    );

    let expiring =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "pin-task", None, Some("gpt"));
    let expiring_id = approvals
        .submit(expiring.clone(), Some(NOW + 10), true)
        .unwrap();
    approvals
        .approve(&expiring_id, &expiring, "owner", None)
        .unwrap();
    shared.set(NOW + 20);
    assert_eq!(
        label(orch.set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &expiring_id,
            }),
            &clock
        )),
        "pin_approval_expired"
    );

    let stored = orch
        .set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &pending_id,
            }),
            &clock,
        )
        .expect("approved pin change");
    assert_eq!(stored.pinned_model.as_deref(), Some("gpt"));
    let claude_scope = pin_change_approval_scope(
        PROJECT,
        RouteScopeKind::Task,
        "pin-task",
        None,
        Some("claude"),
    );
    let claude_id = approvals
        .submit(claude_scope.clone(), None, true)
        .expect("submit claude pin");
    approvals
        .approve(&claude_id, &claude_scope, "owner", None)
        .expect("approve claude pin");
    let claude = orch
        .set_route_scope_setting(
            RouteScopeSettingDraft {
                pinned_model: Some("claude".into()),
                ..pin.clone()
            },
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &claude_id,
            }),
            &clock,
        )
        .expect("approved claude pin change");
    assert_eq!(claude.pinned_model.as_deref(), Some("claude"));
    assert_eq!(
        label(orch.set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &pending_id,
            }),
            &clock
        )),
        "pin_approval_consumed"
    );
    // Non-pin update on the same scope needs no approval.
    let mut mode_change = pin.clone();
    mode_change.route_mode = RouteMode::Economy;
    mode_change.pinned_model = Some("claude".into());
    let updated = orch
        .set_route_scope_setting(mode_change, None, &clock)
        .expect("mode change keeps pin");
    assert_eq!(updated.route_mode, RouteMode::Economy);
    assert_eq!(updated.pinned_model.as_deref(), Some("claude"));

    // A request pin conflicting with the stored pin fails closed.
    let request_conflict = RouteRequirements {
        pinned_model: Some("gpt".into()),
        ..RouteRequirements::default()
    };
    let openai = candidate(ProviderKind::OpenAi, "acct-a", "gpt", RouteClass::Official);
    assert_eq!(
        label(orch.resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "pin-task",
                agent_id: None,
                request: &request_conflict,
                candidates: std::slice::from_ref(&openai),
            },
            &registry,
        )),
        "pin_conflict"
    );

    let not_once_scope =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "pin-task", None, Some("gpt"));
    let not_once_id = approvals
        .submit(not_once_scope.clone(), None, false)
        .unwrap();
    approvals
        .approve(&not_once_id, &not_once_scope, "owner", None)
        .unwrap();
    assert_eq!(
        label(orch.set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &not_once_id,
            }),
            &clock
        )),
        "pin_approval_not_one_time"
    );
    let still_claude = orch
        .database()
        .route_scope_setting(PROJECT, RouteScopeKind::Task, "pin-task")
        .unwrap()
        .unwrap();
    assert_eq!(still_claude.pinned_model.as_deref(), Some("claude"));
    assert!(matches!(
        approvals.get(&not_once_id).unwrap().status,
        impkeeper_security::approvals::ApprovalStatus::Approved { .. }
    ));

    assert_eq!(
        label(orch.clear_route_scope_setting(
            PROJECT,
            RouteScopeKind::Task,
            "pin-task",
            None,
            &clock
        )),
        "pin_approval_required"
    );
    let clear_scope =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "pin-task", None, None);
    let clear_id = approvals.submit(clear_scope.clone(), None, true).unwrap();
    approvals
        .approve(&clear_id, &clear_scope, "owner", None)
        .unwrap();
    let cleared = orch
        .clear_route_scope_setting(
            PROJECT,
            RouteScopeKind::Task,
            "pin-task",
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &clear_id,
            }),
            &clock,
        )
        .expect("clear pin");
    assert!(cleared.is_some());
    assert!(
        orch.database()
            .route_scope_setting(PROJECT, RouteScopeKind::Task, "pin-task")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        label(orch.clear_route_scope_setting(
            PROJECT,
            RouteScopeKind::Task,
            "pin-task",
            None,
            &clock
        )),
        "ok"
    );
}

#[test]
fn registry_consent_and_constraints_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("registry-scope.sqlite");
    let registry_path = dir.path().join("registry.sqlite");
    let clock = FixedClock::new(NOW);
    let shared = Arc::new(FixedClock::new(NOW));
    let mut orch = open_orch(&db_path, &clock);
    let registry = open_registry(&registry_path, &shared);
    create_task(&mut orch, &clock, "registry-task");
    let request = RouteRequirements::default();
    let openai = candidate(ProviderKind::OpenAi, "acct-a", "gpt", RouteClass::Official);
    let anthropic = candidate(
        ProviderKind::Anthropic,
        "acct-b",
        "claude",
        RouteClass::Experimental,
    );
    let ollama = candidate(
        ProviderKind::OllamaLocal,
        "local",
        "llama",
        RouteClass::Official,
    );

    let resolve = |candidates: &[RouteCandidate]| {
        orch.resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "registry-task",
                agent_id: None,
                request: &request,
                candidates,
            },
            &registry,
        )
    };

    let unconsented = resolve(std::slice::from_ref(&openai)).unwrap();
    assert!(
        unconsented.decision.evaluations[0]
            .reasons
            .contains(&"consent_required".into())
    );
    assert!(unconsented.decision.selected.is_none());

    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-a",
            "gpt",
            "v1",
            ConsentDecision::Enabled,
        )
        .unwrap();
    let consented = resolve(std::slice::from_ref(&openai)).unwrap();
    assert_eq!(
        consented.decision.selected.as_ref().unwrap().provider,
        ProviderKind::OpenAi
    );

    let mut other_version = openai.clone();
    other_version.model_version = "v2".into();
    let version_mismatch = resolve(&[other_version]).unwrap();
    assert!(
        version_mismatch.decision.evaluations[0]
            .reasons
            .contains(&"consent_required".into())
    );

    registry
        .decide_consent(
            ProviderKind::Anthropic,
            "acct-b",
            "claude",
            "v1",
            ConsentDecision::Enabled,
        )
        .unwrap();
    let mut experimental = anthropic.clone();
    experimental.experimental_opted_in = true;
    let no_opt_in = resolve(&[experimental.clone()]).unwrap();
    assert!(
        no_opt_in.decision.evaluations[0]
            .reasons
            .contains(&"experimental_not_opted_in".into())
    );
    registry
        .register_account_route(
            ProviderKind::Anthropic,
            "acct-b",
            RouteClass::Experimental,
            true,
            "allowed",
        )
        .unwrap();
    let opted_in = resolve(&[experimental.clone()]).unwrap();
    assert_eq!(
        opted_in.decision.selected.as_ref().unwrap().provider,
        ProviderKind::Anthropic
    );

    registry
        .decide_consent(
            ProviderKind::OllamaLocal,
            "local",
            "llama",
            "v1",
            ConsentDecision::Enabled,
        )
        .unwrap();
    registry
        .set_project_constraints(&ProjectConstraints {
            project_id: PROJECT.into(),
            local_only: false,
            allowed_providers: Some(vec![ProviderKind::OpenAi]),
            pinned_model_id: None,
            pinned_model_version: None,
            spending_limit_eur: None,
        })
        .unwrap();
    let allowed_only = resolve(&[openai.clone(), experimental.clone(), ollama.clone()]).unwrap();
    let anthropic_eval = allowed_only
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.provider == ProviderKind::Anthropic)
        .unwrap();
    assert!(
        anthropic_eval
            .reasons
            .contains(&"provider_not_allowed".into())
    );
    assert_eq!(
        allowed_only.decision.selected.as_ref().unwrap().provider,
        ProviderKind::OpenAi
    );

    registry
        .set_project_constraints(&ProjectConstraints {
            project_id: PROJECT.into(),
            local_only: true,
            allowed_providers: None,
            pinned_model_id: None,
            pinned_model_version: None,
            spending_limit_eur: None,
        })
        .unwrap();
    let local_only = resolve(&[openai.clone(), ollama.clone()]).unwrap();
    let openai_eval = local_only
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.provider == ProviderKind::OpenAi)
        .unwrap();
    assert!(openai_eval.reasons.contains(&"policy_local_only".into()));
    assert_eq!(
        local_only.decision.selected.as_ref().unwrap().provider,
        ProviderKind::OllamaLocal
    );

    let mut other_gpt = candidate(
        ProviderKind::OpenAi,
        "acct-a",
        "gpt-4o",
        RouteClass::Official,
    );
    other_gpt.consented = true;
    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-a",
            "gpt-4o",
            "v1",
            ConsentDecision::Enabled,
        )
        .unwrap();
    registry
        .set_project_constraints(&ProjectConstraints {
            project_id: PROJECT.into(),
            local_only: false,
            allowed_providers: None,
            pinned_model_id: Some("gpt".into()),
            pinned_model_version: None,
            spending_limit_eur: None,
        })
        .unwrap();
    let pinned = resolve(&[openai.clone(), other_gpt]).unwrap();
    let other_eval = pinned
        .decision
        .evaluations
        .iter()
        .find(|evaluation| evaluation.model == "gpt-4o")
        .unwrap();
    assert!(other_eval.reasons.contains(&"pinned_mismatch".into()));
    assert_eq!(pinned.requirements.pinned_model.as_deref(), Some("gpt"));
    let conflicting_request = RouteRequirements {
        pinned_model: Some("claude".into()),
        ..RouteRequirements::default()
    };
    assert_eq!(
        label(orch.resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "registry-task",
                agent_id: None,
                request: &conflicting_request,
                candidates: std::slice::from_ref(&openai),
            },
            &registry,
        )),
        "pin_conflict"
    );

    // Enabling a model changes only consent, never settings or constraints.
    let constraints_before = registry.project_constraints(PROJECT).unwrap();
    let settings_before = orch.database().list_route_scope_settings(PROJECT).unwrap();
    let mut fresh = candidate(
        ProviderKind::OpenAi,
        "acct-a",
        "fresh",
        RouteClass::Official,
    );
    fresh.consented = true;
    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-a",
            "fresh",
            "v1",
            ConsentDecision::NotNow,
        )
        .unwrap();
    let not_now = resolve(&[fresh.clone()]).unwrap();
    assert!(not_now.decision.selected.is_none());
    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-a",
            "fresh",
            "v1",
            ConsentDecision::Enabled,
        )
        .unwrap();
    assert_eq!(
        registry.project_constraints(PROJECT).unwrap(),
        constraints_before
    );
    assert_eq!(
        orch.database().list_route_scope_settings(PROJECT).unwrap(),
        settings_before
    );

    // A registry read failure fails closed instead of defaulting to allowed.
    {
        let raw = Connection::open(&registry_path).unwrap();
        raw.execute_batch("DROP TABLE model_consent").unwrap();
    }
    assert_eq!(label(resolve(&[openai])), "registry_unavailable");
}

#[test]
fn explanation_validation_rollback_and_schema_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let db_path: PathBuf = dir.path().join("legacy.sqlite");
    let raw = Connection::open(&db_path).unwrap();
    raw.execute_batch(
        "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .unwrap();
    for migration in MIGRATIONS.iter().take_while(|entry| entry.version <= 15) {
        raw.execute_batch(migration.sql).unwrap();
        raw.execute(
            "INSERT INTO schema_migrations VALUES (?1, ?2, 100)",
            rusqlite::params![migration.version, migration.name],
        )
        .unwrap();
    }
    raw.execute_batch(
        "INSERT INTO tasks (task_id, project_id, status, step, version, wait_reason, updated_at, resume_policy, attempt, lease_epoch)
         VALUES ('legacy-task', 'project', 'queued', 0, 1, NULL, 100, 'auto', 1, 0);
         INSERT INTO task_attempts (attempt_id, project_id, task_id, attempt_number, mode, settings_json, created_at, ended_at)
         VALUES ('legacy-task-a1', 'project', 'legacy-task', 1, 'initial', '{}', 100, NULL);",
    )
    .unwrap();
    drop(raw);

    let clock = FixedClock::new(100);
    let redactor = Redactor::new([CANARY]).unwrap();
    let registry_path = dir.path().join("registry.sqlite");
    let shared = Arc::new(FixedClock::new(100));
    let registry = open_registry(&registry_path, &shared);
    let request = RouteRequirements::default();
    let openai = candidate(ProviderKind::OpenAi, "acct-a", "gpt", RouteClass::Official);
    let mut legacy = Database::open(&db_path).unwrap();
    assert_eq!(legacy.schema_version().unwrap(), 15);
    assert!(!legacy.has_route_policy_schema().unwrap());
    let draft = draft(PROJECT, RouteScopeKind::Project, PROJECT);
    assert!(matches!(
        legacy.set_route_scope_setting(&draft, &clock),
        Err(StorageError::InvalidInput(reason)) if reason == "route_policy_schema"
    ));
    assert!(matches!(
        legacy.clear_route_scope_setting(PROJECT, RouteScopeKind::Project, PROJECT, true, &clock),
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        legacy.route_scope_setting(PROJECT, RouteScopeKind::Project, PROJECT),
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        legacy.list_route_scope_settings(PROJECT),
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        legacy.record_route_selection_explanation(
            &RouteExplanationDraft {
                project_id: PROJECT.into(),
                task_id: "legacy-task".into(),
                stack: vec![],
                effective: impkeeper_storage::EffectiveRoutePolicyInput {
                    route_mode: RouteMode::Automatic,
                    policy: ProjectPolicy::Standard,
                    local_only: false,
                    allowed_providers: Vec::new(),
                    pinned_provider: None,
                    pinned_model: None,
                    paid_fallback_authorized: false,
                    sources: RouteSettingSources {
                        route_mode: RouteScopeKind::Request,
                        policy: RouteScopeKind::Request,
                        local_only: RouteScopeKind::Request,
                        allowed_providers: RouteScopeKind::Request,
                        pinned_provider: None,
                        pinned_model: None,
                        paid_fallback_authorized: RouteScopeKind::Request,
                    },
                },
                selected_provider: None,
                selected_model: None,
                selected_effort: None,
                evaluations: vec![],
                note: "note".into(),
            },
            &clock,
            &redactor
        ),
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        legacy.list_route_selection_explanations(PROJECT, "legacy-task"),
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        legacy.ensure_route_policy_schema(),
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        legacy.validate_route_scope_setting_input(&draft),
        Err(StorageError::InvalidInput(_))
    ));
    drop(legacy);

    // Previous-schema gate behavior is unchanged: gates still admit with the
    // caller's requirements because no stored scope rows exist in schema 15.
    let mut orch_legacy = Orchestrator::from_database(Database::open(&db_path).unwrap());
    let claimed = support::legacy_claim(
        orch_legacy.database_mut(),
        &db_path,
        (PROJECT, "legacy-task"),
        "worker",
        3600,
        &clock,
        &redactor,
    );
    orch_legacy
        .database_mut()
        .record_quota_snapshot(
            QuotaSnapshotDraft {
                project_id: PROJECT,
                scope: LimitScope::Provider,
                scope_ref: "openai",
                window: QuotaWindow::Request,
                label: QuotaLabel::Reported,
                limit_value: Some(100),
                used_value: Some(0),
                reset_at: None,
                window_label: None,
            },
            &clock,
        )
        .unwrap();
    let lines = [QuotaLineDraft {
        scope: LimitScope::Provider,
        scope_ref: "openai",
        window: QuotaWindow::Request,
        amount: 5,
    }];
    let admission = orch_legacy
        .admit_provider_request(
            impkeeper_orchestrator::ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "legacy-r1",
                lines: &lines,
                candidates: std::slice::from_ref(&openai),
                requirements: &request,
            },
            None,
            &impkeeper_orchestrator::TaskAuthorityRefs::default(),
            &clock,
        )
        .expect("legacy gate admits without route-policy tables");
    assert_eq!(admission.route.provider, ProviderKind::OpenAi);
    assert_eq!(
        label(orch_legacy.resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                agent_id: None,
                request: &request,
                candidates: std::slice::from_ref(&openai),
            },
            &registry,
        )),
        "invalid_input"
    );
    assert_eq!(
        label(orch_legacy.set_route_scope_setting(draft.clone(), None, &clock)),
        "invalid_input"
    );
    drop(orch_legacy);

    let mut upgraded = Database::open(&db_path).unwrap();
    let applied = upgraded.migrate(&clock).unwrap();
    assert_eq!(applied.len(), 36);
    assert_eq!(applied[0].name, "0016_route_scope_policy");
    assert_eq!(applied[1].name, "0017_route_health_clock");
    assert_eq!(applied[2].name, "0018_context_engine");
    assert_eq!(applied[3].name, "0019_context_profiles");
    assert_eq!(applied[4].name, "0020_context_inspector_cache");
    assert_eq!(applied[5].name, "0021_project_knowledge");
    assert_eq!(applied[6].name, "0022_knowledge_branch_scopes");
    assert_eq!(applied[7].name, "0023_knowledge_memory_lifecycle");
    assert_eq!(applied[8].name, "0024_knowledge_retention_boundary");
    assert_eq!(applied[9].name, "0025_knowledge_telemetry");
    assert_eq!(applied[10].name, "0026_extensions");
    assert_eq!(applied[12].name, "0028_extension_workers");
    assert_eq!(applied[13].version, 29);
    assert_eq!(applied[13].name, "0029_extension_hooks_workflows");
    assert_eq!(upgraded.schema_version().unwrap(), 51);
    assert_eq!(
        upgraded.get_task(PROJECT, "legacy-task").unwrap().status,
        TaskStatus::Running
    );
    assert_eq!(upgraded.list_quota_snapshots(PROJECT).unwrap().len(), 1);
    assert!(
        upgraded
            .list_route_scope_settings(PROJECT)
            .unwrap()
            .is_empty()
    );
    assert!(
        upgraded
            .list_route_selection_explanations(PROJECT, "legacy-task")
            .unwrap()
            .is_empty()
    );
    let stored = upgraded
        .set_route_scope_setting(&draft, &clock)
        .expect("upgraded schema accepts settings");
    assert_eq!(stored.scope, RouteScopeKind::Project);

    // Late SQLite failure rolls back both the explanation row and its event.
    let orch_path = dir.path().join("explain.sqlite");
    let mut orch = open_orch(&orch_path, &clock);
    create_task(&mut orch, &clock, "explain-task");
    let resolved = orch
        .resolve_route_scope(
            RouteScopeResolveDraft {
                project_id: PROJECT,
                task_id: "explain-task",
                agent_id: None,
                request: &request,
                candidates: std::slice::from_ref(&openai),
            },
            &registry,
        )
        .unwrap();
    let record = |orch: &mut Orchestrator, note: &str| {
        orch.record_route_explanation(
            RouteExplanationRequest {
                project_id: PROJECT,
                task_id: "explain-task",
                resolved: &resolved,
                note,
            },
            &clock,
            &redactor,
        )
    };
    let first = record(&mut orch, "first explanation").expect("first explanation");
    assert_eq!(first.seq, 1);
    {
        let raw = Connection::open(&orch_path).unwrap();
        raw.execute_batch(
            "CREATE TRIGGER fail_explanation_event BEFORE INSERT ON events
             WHEN NEW.type = 'route_selection_explained'
             BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .unwrap();
    }
    let failed = record(&mut orch, "second explanation");
    assert!(failed.is_err());
    let stored = orch
        .list_route_selection_explanations(PROJECT, "explain-task")
        .unwrap();
    assert_eq!(stored.len(), 1);
    let ReplayOutcome::Events(page) = orch
        .database()
        .replay(PROJECT, "explain-task", None)
        .unwrap()
    else {
        panic!("events");
    };
    assert_eq!(
        page.events
            .iter()
            .filter(|event| event.event_type == EventType::RouteSelectionExplained)
            .count(),
        1
    );
    {
        let raw = Connection::open(&orch_path).unwrap();
        raw.execute_batch("DROP TRIGGER fail_explanation_event")
            .unwrap();
    }
    let second = record(&mut orch, "second explanation").expect("second explanation");
    assert_eq!(second.seq, 2);

    // Validation labels fail closed without writing a row.
    assert_eq!(label(record(&mut orch, "")), "route_explanation_note");
    let long_note = "x".repeat(300);
    assert_eq!(
        label(record(&mut orch, &long_note)),
        "route_explanation_note"
    );
    let bad_stack = RouteExplanationDraft {
        project_id: PROJECT.into(),
        task_id: "explain-task".into(),
        stack: vec![
            RouteScopeStackEntryInput {
                scope: RouteScopeKind::Request,
                scope_ref: String::new(),
                route_mode: RouteMode::Automatic,
                policy: ProjectPolicy::Standard,
                local_only: false,
                allowed_providers: None,
                pinned_provider: None,
                pinned_model: None,
                paid_fallback_authorized: None,
            },
            RouteScopeStackEntryInput {
                scope: RouteScopeKind::Global,
                scope_ref: String::new(),
                route_mode: RouteMode::Automatic,
                policy: ProjectPolicy::Standard,
                local_only: false,
                allowed_providers: None,
                pinned_provider: None,
                pinned_model: None,
                paid_fallback_authorized: None,
            },
        ],
        effective: resolved.effective.clone(),
        selected_provider: Some("openai".into()),
        selected_model: Some("gpt".into()),
        selected_effort: None,
        evaluations: vec![RouteExplanationEvaluationInput {
            provider: "openai".into(),
            account_id: "acct-a".into(),
            model: "gpt".into(),
            eligible: true,
            reasons: Vec::new(),
        }],
        note: "stack".into(),
    };
    assert!(matches!(
        orch.database_mut()
            .record_route_selection_explanation(&bad_stack, &clock, &redactor),
        Err(StorageError::RoutePolicy("route_explanation_stack"))
    ));
    let mut bad_reasons = bad_stack.clone();
    bad_reasons.stack = resolved.stack.clone();
    bad_reasons.evaluations = vec![RouteExplanationEvaluationInput {
        provider: "openai".into(),
        account_id: "acct-a".into(),
        model: "gpt".into(),
        eligible: false,
        reasons: vec!["quota_exhausted".into(), "consent_required".into()],
    }];
    assert!(matches!(
        orch.database_mut()
            .record_route_selection_explanation(&bad_reasons, &clock, &redactor),
        Err(StorageError::RoutePolicy("route_explanation_evaluations"))
    ));
    let mut bad_selection = bad_stack.clone();
    bad_selection.stack = resolved.stack.clone();
    bad_selection.evaluations = vec![RouteExplanationEvaluationInput {
        provider: "openai".into(),
        account_id: "acct-a".into(),
        model: "gpt".into(),
        eligible: true,
        reasons: Vec::new(),
    }];
    bad_selection.selected_model = Some("other".into());
    assert!(matches!(
        orch.database_mut()
            .record_route_selection_explanation(&bad_selection, &clock, &redactor),
        Err(StorageError::RoutePolicy("route_explanation_selection"))
    ));
    let mut bad_source = bad_stack.clone();
    bad_source.stack = resolved.stack.clone();
    bad_source.evaluations = resolved
        .decision
        .evaluations
        .iter()
        .map(|evaluation| RouteExplanationEvaluationInput {
            provider: evaluation.provider.as_str().to_string(),
            account_id: evaluation.account_id.clone(),
            model: evaluation.model.clone(),
            eligible: evaluation.eligible,
            reasons: evaluation.reasons.clone(),
        })
        .collect();
    bad_source.effective.sources.route_mode = RouteScopeKind::Global;
    assert!(matches!(
        orch.database_mut()
            .record_route_selection_explanation(&bad_source, &clock, &redactor),
        Err(StorageError::RoutePolicy("route_explanation_sources"))
    ));
    assert_eq!(
        orch.list_route_selection_explanations(PROJECT, "explain-task")
            .unwrap()
            .len(),
        2
    );
    {
        let raw = Connection::open(&orch_path).unwrap();
        let mut stmt = raw
            .prepare("SELECT sql FROM sqlite_master WHERE type = 'table' AND name IN ('route_scope_settings', 'route_selection_explanations')")
            .unwrap();
        let tables: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(tables.len(), 2);
        assert!(tables.iter().all(|sql| sql.contains("STRICT")));
    }

    // A canary-shaped project/task identity fails closed before any write.
    let identity_path = dir.path().join("identity.sqlite");
    let mut identity_orch = open_orch(&identity_path, &clock);
    identity_orch
        .database_mut()
        .create_task(CANARY, "identity-task", &clock, &Redactor::empty())
        .unwrap();
    let identity_draft = RouteExplanationDraft {
        project_id: CANARY.into(),
        task_id: "identity-task".into(),
        stack: vec![RouteScopeStackEntryInput {
            scope: RouteScopeKind::Request,
            scope_ref: String::new(),
            route_mode: RouteMode::Automatic,
            policy: ProjectPolicy::Standard,
            local_only: false,
            allowed_providers: None,
            pinned_provider: None,
            pinned_model: None,
            paid_fallback_authorized: None,
        }],
        effective: impkeeper_storage::EffectiveRoutePolicyInput {
            route_mode: RouteMode::Automatic,
            policy: ProjectPolicy::Standard,
            local_only: false,
            allowed_providers: Vec::new(),
            pinned_provider: None,
            pinned_model: None,
            paid_fallback_authorized: false,
            sources: RouteSettingSources {
                route_mode: RouteScopeKind::Request,
                policy: RouteScopeKind::Request,
                local_only: RouteScopeKind::Request,
                allowed_providers: RouteScopeKind::Request,
                pinned_provider: None,
                pinned_model: None,
                paid_fallback_authorized: RouteScopeKind::Request,
            },
        },
        selected_provider: None,
        selected_model: None,
        selected_effort: None,
        evaluations: vec![],
        note: "identity".into(),
    };
    assert!(matches!(
        identity_orch
            .database_mut()
            .record_route_selection_explanation(
                &identity_draft,
                &clock,
                &Redactor::new([CANARY]).unwrap()
            ),
        Err(StorageError::RoutePolicy("route_explanation_redaction"))
    ));
    {
        let raw = Connection::open(&identity_path).unwrap();
        let rows: i64 = raw
            .query_row(
                "SELECT COUNT(*) FROM route_selection_explanations",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
        let events: i64 = raw
            .query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'route_selection_explained'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(events, 0);
    }

    // A partially missing schema-16 schema fails closed instead of disabling
    // stored route-policy enforcement in the gates.
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch("DROP TABLE route_selection_explanations;")
            .unwrap();
    }
    drop(upgraded);
    let mut partial = Orchestrator::from_database(Database::open(&db_path).unwrap());
    assert!(matches!(
        partial.database().has_route_policy_schema(),
        Err(StorageError::InvalidInput(_))
    ));
    assert_eq!(
        label(partial.admit_provider_request(
            impkeeper_orchestrator::ProviderRequestDraft {
                project_id: PROJECT,
                task_id: "legacy-task",
                expected_task_version: claimed.task.version,
                proof: LeaseProof {
                    owner: &claimed.lease.owner,
                    lease_epoch: claimed.lease.lease_epoch,
                },
                reservation_id: "legacy-r2",
                lines: &lines,
                candidates: std::slice::from_ref(&openai),
                requirements: &request,
            },
            None,
            &impkeeper_orchestrator::TaskAuthorityRefs::default(),
            &clock,
        )),
        "invalid_input"
    );
}

#[test]
fn settings_validation_and_listing_are_deterministic() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("validate.sqlite");
    let clock = FixedClock::new(NOW);
    let mut orch = open_orch(&db_path, &clock);

    let request_scope = draft("", RouteScopeKind::Request, "");
    assert_eq!(
        label(orch.set_route_scope_setting(request_scope, None, &clock)),
        "route_scope_kind"
    );
    let bad_global = draft(PROJECT, RouteScopeKind::Global, PROJECT);
    assert!(matches!(
        orch.database_mut()
            .set_route_scope_setting(&bad_global, &clock),
        Err(StorageError::RoutePolicy("route_scope_identity"))
    ));
    let bad_project = draft(PROJECT, RouteScopeKind::Project, "other");
    assert!(matches!(
        orch.database_mut()
            .set_route_scope_setting(&bad_project, &clock),
        Err(StorageError::RoutePolicy("route_scope_identity"))
    ));
    let mut bad_providers = draft(PROJECT, RouteScopeKind::Project, PROJECT);
    bad_providers.allowed_providers = Some(vec!["openai".into(), "openai".into()]);
    assert!(matches!(
        orch.database_mut()
            .set_route_scope_setting(&bad_providers, &clock),
        Err(StorageError::RoutePolicy("route_scope_providers"))
    ));
    let mut too_many = draft(PROJECT, RouteScopeKind::Project, PROJECT);
    too_many.allowed_providers = Some(
        (0..33)
            .map(|index| format!("provider-{index}"))
            .collect::<Vec<_>>(),
    );
    assert!(matches!(
        orch.database_mut()
            .set_route_scope_setting(&too_many, &clock),
        Err(StorageError::RoutePolicy("route_scope_providers"))
    ));
    let mut bad_pin = draft(PROJECT, RouteScopeKind::Project, PROJECT);
    bad_pin.pinned_model = Some("bad model!".into());
    assert!(matches!(
        orch.database_mut()
            .set_route_scope_setting(&bad_pin, &clock),
        Err(StorageError::RoutePolicy("route_scope_pin"))
    ));
    let mut bad_ref = draft(PROJECT, RouteScopeKind::Task, "bad task!");
    bad_ref.route_mode = RouteMode::Economy;
    assert!(matches!(
        orch.database_mut()
            .set_route_scope_setting(&bad_ref, &clock),
        Err(StorageError::RoutePolicy("route_scope_ref"))
    ));

    let mut task = draft(PROJECT, RouteScopeKind::Task, "task-z");
    task.route_mode = RouteMode::Economy;
    orch.set_route_scope_setting(task, None, &clock).unwrap();
    let mut agent = draft(PROJECT, RouteScopeKind::Agent, "agent-a");
    agent.route_mode = RouteMode::Quality;
    orch.set_route_scope_setting(agent, None, &clock).unwrap();
    let mut project = draft(PROJECT, RouteScopeKind::Project, PROJECT);
    project.policy = ProjectPolicy::Restricted;
    orch.set_route_scope_setting(project, None, &clock).unwrap();
    let mut global = draft("", RouteScopeKind::Global, "");
    global.route_mode = RouteMode::Balanced;
    orch.set_route_scope_setting(global, None, &clock).unwrap();

    let listed = orch.database().list_route_scope_settings(PROJECT).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|setting| (setting.scope, setting.scope_ref.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (RouteScopeKind::Agent, "agent-a"),
            (RouteScopeKind::Project, PROJECT),
            (RouteScopeKind::Task, "task-z"),
        ]
    );
    let globals = orch.database().list_route_scope_settings("").unwrap();
    assert_eq!(globals.len(), 1);
    assert_eq!(globals[0].scope, RouteScopeKind::Global);
    let task_setting = orch
        .database()
        .route_scope_setting(PROJECT, RouteScopeKind::Task, "task-z")
        .unwrap()
        .unwrap();
    assert_eq!(task_setting.route_mode, RouteMode::Economy);
    assert_eq!(task_setting.updated_at, NOW);
    for index in 0..300 {
        let mut row = draft(PROJECT, RouteScopeKind::Task, &format!("task-{index:03}"));
        row.route_mode = RouteMode::Economy;
        orch.database_mut()
            .set_route_scope_setting(&row, &clock)
            .unwrap();
    }
    let bounded = orch.database().list_route_scope_settings(PROJECT).unwrap();
    assert_eq!(bounded.len(), 256);
    let mut previous: Option<(String, String)> = None;
    for setting in &bounded {
        let key = (
            setting.scope.as_str().to_string(),
            setting.scope_ref.clone(),
        );
        if let Some(previous) = &previous {
            assert!(previous < &key, "listing must be ordered and deterministic");
        }
        previous = Some(key);
    }
}

#[test]
fn failure_handler_and_quota_resume_apply_stored_scope_settings() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("resume-scope.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, "fail-task");
    let mut project = draft(PROJECT, RouteScopeKind::Project, PROJECT);
    project.route_mode = RouteMode::Quality;
    project.policy = ProjectPolicy::LocalOnly;
    orch.set_route_scope_setting(project, None, &clock).unwrap();
    let claimed = orch
        .claim_next(PROJECT, "worker", 600, &clock, &redactor)
        .unwrap()
        .expect("claim");
    orch.checkpoint(
        PROJECT,
        "fail-task",
        &CheckpointDraft::minimal(1, "goal", "next"),
        &clock,
        &redactor,
    )
    .unwrap();
    let version = orch
        .database()
        .get_task(PROJECT, "fail-task")
        .unwrap()
        .version;
    let anthropic = candidate(
        ProviderKind::Anthropic,
        "acct-b",
        "claude",
        RouteClass::Official,
    );
    let ollama = candidate(
        ProviderKind::OllamaLocal,
        "local",
        "llama",
        RouteClass::Official,
    );
    let request = RouteRequirements::default();
    let backoff = BackoffPolicy::default();
    let resolution = orch
        .handle_provider_failure(
            ProviderFailureDraft {
                project_id: PROJECT,
                task_id: "fail-task",
                expected_task_version: version,
                failure: ProviderFailureInput::Normalized(
                    impkeeper_providers::contract::ErrorKind::ServerError,
                ),
                breaker_key: "stored-scope-breaker",
                breaker_failure_threshold: 3,
                breaker_open_duration_s: 600,
                quota_reset_at: None,
                wait_attempt: 0,
                wait_policy: &backoff,
                wait_limit_seconds: 3600,
                wait_resume_policy: ResumePolicy::Manual,
                candidates: std::slice::from_ref(&anthropic),
                requirements: &request,
                handover: None,
                decision_note: "stored scope failure",
                authority: None,
                authority_refs: &impkeeper_orchestrator::TaskAuthorityRefs::default(),
            },
            &clock,
            &mut DeterministicRandom::new(9),
            &redactor,
        )
        .expect("failure handled");
    let FailoverResolution::Recorded(decision) = resolution else {
        panic!("expected decision-only record");
    };
    assert_eq!(decision.route_mode, RouteMode::Quality);
    assert_eq!(decision.policy, ProjectPolicy::LocalOnly);
    assert!(decision.selected_provider.is_none());
    assert!(
        decision
            .exclusions
            .iter()
            .any(|exclusion| exclusion.reason == "policy_local_only")
    );
    let unchanged = orch.database().get_task(PROJECT, "fail-task").unwrap();
    assert_eq!(unchanged.status, TaskStatus::Running);
    assert_eq!(unchanged.version, version);
    assert_eq!(claimed.task.task_id, "fail-task");

    let waiting = orch
        .database_mut()
        .wait_for_quota(
            QuotaWaitDraft {
                project_id: PROJECT,
                task_id: "fail-task",
                expected_version: version,
                reason: WaitReason::Quota,
                resume_policy: ResumePolicy::Manual,
                next_eligible_at: Some(NOW + 10),
                wait_source: "reported_reset",
            },
            &clock,
            &redactor,
        )
        .unwrap();
    assert_eq!(waiting.status, TaskStatus::WaitingForQuota);
    clock.set(NOW + 20);
    let resumed_requirement = QuotaResumeDraft {
        project_id: PROJECT,
        task_id: "fail-task",
        expected_task_version: waiting.version,
        authority: None,
        authority_refs: &impkeeper_orchestrator::TaskAuthorityRefs::default(),
        candidates: std::slice::from_ref(&anthropic),
        requirements: &request,
    };
    assert_eq!(
        label(orch.resume_quota_wait(resumed_requirement, &clock, &redactor)),
        "quota_still_exhausted"
    );
    let still = orch.database().get_task(PROJECT, "fail-task").unwrap();
    assert_eq!(still.status, TaskStatus::WaitingForQuota);
    assert_eq!(still.version, waiting.version);

    let resumed = orch
        .resume_quota_wait(
            QuotaResumeDraft {
                project_id: PROJECT,
                task_id: "fail-task",
                expected_task_version: waiting.version,
                authority: None,
                authority_refs: &impkeeper_orchestrator::TaskAuthorityRefs::default(),
                candidates: std::slice::from_ref(&ollama),
                requirements: &request,
            },
            &clock,
            &redactor,
        )
        .expect("local-only stored policy admits local candidate");
    assert_eq!(resumed.status, TaskStatus::Queued);
}

#[test]
fn failure_refusal_does_not_mutate_breaker() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("conflict-failure.sqlite");
    let clock = FixedClock::new(NOW);
    let redactor = Redactor::empty();
    let approvals = ApprovalStore::new(Box::new(FixedClock::new(NOW)));
    let mut orch = open_orch(&db_path, &clock);
    create_task(&mut orch, &clock, "conflict-task");

    let global_scope = pin_change_approval_scope("", RouteScopeKind::Global, "", None, Some("gpt"));
    let global_id = approvals.submit(global_scope.clone(), None, true).unwrap();
    approvals
        .approve(&global_id, &global_scope, "owner", None)
        .unwrap();
    let mut global = draft("", RouteScopeKind::Global, "");
    global.pinned_model = Some("gpt".into());
    orch.set_route_scope_setting(
        global,
        Some(PinChangeApproval {
            approvals: &approvals,
            approval_id: &global_id,
        }),
        &clock,
    )
    .unwrap();
    let task_scope = pin_change_approval_scope(
        PROJECT,
        RouteScopeKind::Task,
        "conflict-task",
        None,
        Some("claude"),
    );
    let task_id = approvals.submit(task_scope.clone(), None, true).unwrap();
    approvals
        .approve(&task_id, &task_scope, "owner", None)
        .unwrap();
    let mut task = draft(PROJECT, RouteScopeKind::Task, "conflict-task");
    task.pinned_model = Some("claude".into());
    orch.set_route_scope_setting(
        task,
        Some(PinChangeApproval {
            approvals: &approvals,
            approval_id: &task_id,
        }),
        &clock,
    )
    .unwrap();

    let openai = candidate(ProviderKind::OpenAi, "acct-a", "gpt", RouteClass::Official);
    let request = RouteRequirements::default();
    let backoff = BackoffPolicy::default();
    let version = orch
        .database()
        .get_task(PROJECT, "conflict-task")
        .unwrap()
        .version;
    let refused = label(orch.handle_provider_failure(
        ProviderFailureDraft {
            project_id: PROJECT,
            task_id: "conflict-task",
            expected_task_version: version,
            failure: ProviderFailureInput::Normalized(
                impkeeper_providers::contract::ErrorKind::ServerError,
            ),
            breaker_key: "conflict-breaker",
            breaker_failure_threshold: 1,
            breaker_open_duration_s: 600,
            quota_reset_at: None,
            wait_attempt: 0,
            wait_policy: &backoff,
            wait_limit_seconds: 3600,
            wait_resume_policy: ResumePolicy::Manual,
            candidates: std::slice::from_ref(&openai),
            requirements: &request,
            handover: None,
            decision_note: "conflict failure",
            authority: None,
            authority_refs: &impkeeper_orchestrator::TaskAuthorityRefs::default(),
        },
        &clock,
        &mut DeterministicRandom::new(9),
        &redactor,
    ));
    assert_eq!(refused, "pin_conflict");
    assert!(
        orch.database()
            .list_breaker_records(PROJECT)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "conflict-task")
            .unwrap()
            .status,
        TaskStatus::Queued
    );
    assert_eq!(
        orch.database()
            .get_task(PROJECT, "conflict-task")
            .unwrap()
            .version,
        version
    );
    assert!(
        orch.database()
            .list_failover_decisions(PROJECT, "conflict-task")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn product_api_pin_change_approval_scope_matches_orchestrator_scope() {
    let cases = [
        (
            PROJECT,
            RouteScopeKind::Task,
            "pin-task",
            Some("provider-a"),
            Some("model-x"),
        ),
        (
            PROJECT,
            RouteScopeKind::Project,
            PROJECT,
            None,
            Some("model-y"),
        ),
        (
            PROJECT,
            RouteScopeKind::Agent,
            "agent-1",
            Some("provider-b"),
            None,
        ),
        (PROJECT, RouteScopeKind::Task, "unpin-task", None, None),
        (OTHER, RouteScopeKind::Task, "pin-task", None, Some("gpt")),
    ];
    for (project, scope, scope_ref, provider, model) in cases {
        let orchestrator_scope =
            pin_change_approval_scope(project, scope, scope_ref, provider, model);
        let product_scope = impkeeper_security::product_api::pin_change_approval_scope(
            project, scope, scope_ref, provider, model,
        );
        assert_eq!(orchestrator_scope, product_scope);
        assert_eq!(
            orchestrator_scope.request_hash(),
            product_scope.request_hash()
        );
    }
}

/// ADR 0160: a pre-stop approved pin approval is refused after release with
/// the fixed `pin_approval_emergency_stop` label, consumes nothing, and a
/// fresh post-stop approval still authorizes the pin change.
#[test]
fn pin_change_refuses_pre_stop_approval_after_emergency_stop() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("pin-watermark.sqlite");
    let registry_path = dir.path().join("registry-watermark.sqlite");
    let clock = FixedClock::new(NOW);
    let shared = Arc::new(FixedClock::new(NOW));
    let mut orch = open_orch(&db_path, &clock);
    let _registry = open_registry(&registry_path, &shared);
    create_task(&mut orch, &clock, "pin-task");
    let approvals = ApprovalStore::open_durable(
        &db_path,
        Box::new(SharedClock(shared.clone())),
        Redactor::empty(),
    )
    .expect("open durable approvals");

    let mut pin = draft(PROJECT, RouteScopeKind::Task, "pin-task");
    pin.pinned_model = Some("gpt".into());
    let stale_scope =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "pin-task", None, Some("gpt"));
    let stale_id = approvals
        .submit(stale_scope.clone(), None, true)
        .expect("submit pre-stop");
    approvals
        .approve(&stale_id, &stale_scope, "owner", None)
        .expect("approve pre-stop");

    // Emergency stop at NOW + 2, released at NOW + 3: the watermark stays.
    shared.set(NOW + 2);
    orch.database_mut()
        .activate_emergency_stop("owner", &FixedClock::new(NOW + 2))
        .expect("activate stop");
    shared.set(NOW + 3);
    orch.database_mut()
        .release_emergency_stop("owner", 1, &[], &FixedClock::new(NOW + 3))
        .expect("release stop");
    assert_eq!(
        label(orch.set_route_scope_setting(
            pin.clone(),
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &stale_id,
            }),
            &FixedClock::new(NOW + 4)
        )),
        "pin_approval_emergency_stop"
    );
    assert!(
        orch.database()
            .route_scope_setting(PROJECT, RouteScopeKind::Task, "pin-task")
            .unwrap()
            .is_none()
    );

    // A fresh approval created after the watermark works.
    shared.set(NOW + 5);
    let fresh_scope =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "pin-task", None, Some("gpt"));
    let fresh_id = approvals
        .submit(fresh_scope.clone(), None, true)
        .expect("submit post-stop");
    approvals
        .approve(&fresh_id, &fresh_scope, "owner", None)
        .expect("approve post-stop");
    let stored = orch
        .set_route_scope_setting(
            pin,
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &fresh_id,
            }),
            &FixedClock::new(NOW + 6),
        )
        .expect("fresh post-stop pin change");
    assert_eq!(stored.pinned_model.as_deref(), Some("gpt"));
}

/// ADR 0160: the `clear` route-scope path consumes a pin-change approval the
/// same way `set` does, so a pre-stop approved clear approval is refused with
/// the fixed `pin_approval_emergency_stop` label and a post-stop one works.
#[test]
fn clear_route_scope_setting_refuses_pre_stop_pin_approval_after_emergency_stop() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("pin-clear-watermark.sqlite");
    let registry_path = dir.path().join("registry-clear-watermark.sqlite");
    let clock = FixedClock::new(NOW);
    let shared = Arc::new(FixedClock::new(NOW));
    let mut orch = open_orch(&db_path, &clock);
    let _registry = open_registry(&registry_path, &shared);
    create_task(&mut orch, &clock, "clear-task");
    let approvals = ApprovalStore::open_durable(
        &db_path,
        Box::new(SharedClock(shared.clone())),
        Redactor::empty(),
    )
    .expect("open durable approvals");

    // Pin a model pre-stop so the clear has something to consume.
    let mut pin = draft(PROJECT, RouteScopeKind::Task, "clear-task");
    pin.pinned_model = Some("gpt".into());
    let set_scope = pin_change_approval_scope(
        PROJECT,
        RouteScopeKind::Task,
        "clear-task",
        None,
        Some("gpt"),
    );
    let set_id = approvals.submit(set_scope.clone(), None, true).unwrap();
    approvals
        .approve(&set_id, &set_scope, "owner", None)
        .unwrap();
    orch.set_route_scope_setting(
        pin,
        Some(PinChangeApproval {
            approvals: &approvals,
            approval_id: &set_id,
        }),
        &FixedClock::new(NOW + 1),
    )
    .expect("pre-stop pin");

    // Pre-stop approved clear approval.
    let stale_scope =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "clear-task", None, None);
    let stale_id = approvals.submit(stale_scope.clone(), None, true).unwrap();
    approvals
        .approve(&stale_id, &stale_scope, "owner", None)
        .expect("approve pre-stop");

    // Emergency stop at NOW + 2, released at NOW + 3: the watermark stays.
    shared.set(NOW + 2);
    orch.database_mut()
        .activate_emergency_stop("owner", &FixedClock::new(NOW + 2))
        .expect("activate stop");
    shared.set(NOW + 3);
    orch.database_mut()
        .release_emergency_stop("owner", 1, &[], &FixedClock::new(NOW + 3))
        .expect("release stop");

    assert_eq!(
        label(orch.clear_route_scope_setting(
            PROJECT,
            RouteScopeKind::Task,
            "clear-task",
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &stale_id,
            }),
            &FixedClock::new(NOW + 4)
        )),
        "pin_approval_emergency_stop"
    );
    assert!(
        orch.database()
            .route_scope_setting(PROJECT, RouteScopeKind::Task, "clear-task")
            .unwrap()
            .is_some(),
        "the pinned model survives the refused clear"
    );

    // A fresh post-stop clear approval works.
    shared.set(NOW + 5);
    let fresh_scope =
        pin_change_approval_scope(PROJECT, RouteScopeKind::Task, "clear-task", None, None);
    let fresh_id = approvals.submit(fresh_scope.clone(), None, true).unwrap();
    approvals
        .approve(&fresh_id, &fresh_scope, "owner", None)
        .expect("approve post-stop");
    let cleared = orch
        .clear_route_scope_setting(
            PROJECT,
            RouteScopeKind::Task,
            "clear-task",
            Some(PinChangeApproval {
                approvals: &approvals,
                approval_id: &fresh_id,
            }),
            &FixedClock::new(NOW + 6),
        )
        .expect("fresh post-stop clear");
    assert!(cleared.is_some());
    assert!(
        orch.database()
            .route_scope_setting(PROJECT, RouteScopeKind::Task, "clear-task")
            .unwrap()
            .is_none()
    );
}
