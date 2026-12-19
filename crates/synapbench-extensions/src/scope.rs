//! Extension scope model and narrower-cannot-weaken resolution.
//!
//! Scopes from broadest to narrowest: global, project, agent, workflow, task,
//! session, request. An activation rule makes an extension available at one
//! scope; a revoked rule is an explicit restriction at that scope.
//!
//! Resolution for a request context (decided here and nowhere else):
//!
//! - any applicable `revoked` rule denies the extension, regardless of
//!   narrower `active` rules (a narrower scope can restrict but never
//!   re-enable what a broader scope denies);
//! - otherwise the extension is active iff at least one applicable rule is
//!   `active`;
//! - `deactivated` rules are neutral (they only withdraw their own scope's
//!   activation);
//! - no applicable rule means inactive: a global install is never active in a
//!   project until that project (or a narrower scope inside it) activates it.

use crate::manifest::is_host_token;
use crate::{ExtensionError, rule};

pub const MAX_SCOPE_ID_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScopeKind {
    Global,
    Project,
    Agent,
    Workflow,
    Task,
    Session,
    Request,
}

/// Broadest to narrowest.
pub const SCOPE_KIND_ORDER: [ScopeKind; 7] = [
    ScopeKind::Global,
    ScopeKind::Project,
    ScopeKind::Agent,
    ScopeKind::Workflow,
    ScopeKind::Task,
    ScopeKind::Session,
    ScopeKind::Request,
];

impl ScopeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
            Self::Agent => "agent",
            Self::Workflow => "workflow",
            Self::Task => "task",
            Self::Session => "session",
            Self::Request => "request",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        SCOPE_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }

    /// Position in the broadest-to-narrowest order (global is 0).
    pub fn rank(self) -> u8 {
        match self {
            Self::Global => 0,
            Self::Project => 1,
            Self::Agent => 2,
            Self::Workflow => 3,
            Self::Task => 4,
            Self::Session => 5,
            Self::Request => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActivationState {
    Active,
    Deactivated,
    Revoked,
}

pub const ACTIVATION_STATE_ORDER: [ActivationState; 3] = [
    ActivationState::Active,
    ActivationState::Deactivated,
    ActivationState::Revoked,
];

impl ActivationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Deactivated => "deactivated",
            Self::Revoked => "revoked",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        ACTIVATION_STATE_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScopeRef {
    pub kind: ScopeKind,
    pub id: String,
}

impl ScopeRef {
    pub fn new(kind: ScopeKind, id: &str) -> Self {
        Self {
            kind,
            id: id.to_string(),
        }
    }

    pub fn global() -> Self {
        Self::new(ScopeKind::Global, "global")
    }

    pub fn project(project_id: &str) -> Self {
        Self::new(ScopeKind::Project, project_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeRule {
    pub scope: ScopeRef,
    pub state: ActivationState,
}

/// The request context an extension is resolved for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeContext {
    pub project_id: String,
    pub agent_id: Option<String>,
    pub workflow_id: Option<String>,
    pub task_id: Option<String>,
    pub session_id: Option<String>,
    pub request_id: Option<String>,
}

impl ScopeContext {
    pub fn project(project_id: &str) -> Self {
        Self {
            project_id: project_id.to_string(),
            agent_id: None,
            workflow_id: None,
            task_id: None,
            session_id: None,
            request_id: None,
        }
    }

    pub fn with_agent(mut self, id: &str) -> Self {
        self.agent_id = Some(id.to_string());
        self
    }

    pub fn with_workflow(mut self, id: &str) -> Self {
        self.workflow_id = Some(id.to_string());
        self
    }

    pub fn with_task(mut self, id: &str) -> Self {
        self.task_id = Some(id.to_string());
        self
    }

    pub fn with_session(mut self, id: &str) -> Self {
        self.session_id = Some(id.to_string());
        self
    }

    pub fn with_request(mut self, id: &str) -> Self {
        self.request_id = Some(id.to_string());
        self
    }

    /// Validates every identity in the context (`extension_scope_invalid`).
    pub fn validate(&self) -> Result<(), ExtensionError> {
        if !is_host_token(&self.project_id, MAX_SCOPE_ID_CHARS) || self.project_id == "global" {
            return Err(rule("extension_scope_invalid"));
        }
        for id in [
            &self.agent_id,
            &self.workflow_id,
            &self.task_id,
            &self.session_id,
            &self.request_id,
        ]
        .into_iter()
        .flatten()
        {
            if !is_host_token(id, MAX_SCOPE_ID_CHARS) {
                return Err(rule("extension_scope_invalid"));
            }
        }
        Ok(())
    }

    /// Scopes that apply to this context, broadest first.
    pub fn applicable_scopes(&self) -> Vec<ScopeRef> {
        let mut scopes = vec![ScopeRef::global(), ScopeRef::project(&self.project_id)];
        let narrower = [
            (ScopeKind::Agent, &self.agent_id),
            (ScopeKind::Workflow, &self.workflow_id),
            (ScopeKind::Task, &self.task_id),
            (ScopeKind::Session, &self.session_id),
            (ScopeKind::Request, &self.request_id),
        ];
        for (kind, id) in narrower {
            if let Some(id) = id {
                scopes.push(ScopeRef::new(kind, id));
            }
        }
        scopes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// At least one applicable scope activates the extension and none denies.
    Active,
    /// No applicable scope activates it (never activated, or deactivated).
    Inactive,
    /// An applicable scope carries an explicit restriction.
    Denied,
}

impl Availability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Inactive => "inactive",
            Self::Denied => "denied",
        }
    }
}

/// Resolves the availability of one extension install for a context from the
/// rules stored for that install in that project.
pub fn resolve_availability(rules: &[ScopeRule], context: &ScopeContext) -> Availability {
    let applicable = context.applicable_scopes();
    let mut active = false;
    for rule in rules {
        if !applicable.contains(&rule.scope) {
            continue;
        }
        match rule.state {
            ActivationState::Revoked => return Availability::Denied,
            ActivationState::Active => active = true,
            ActivationState::Deactivated => {}
        }
    }
    if active {
        Availability::Active
    } else {
        Availability::Inactive
    }
}

/// Validates the scope of an activation request. The `global` scope kind is
/// part of the model but never carries an activation or restriction row in
/// the first slice; a project scope must name the activating project.
pub fn validate_activation_scope(scope: &ScopeRef, project_id: &str) -> Result<(), ExtensionError> {
    if scope.kind == ScopeKind::Global
        || !is_host_token(&scope.id, MAX_SCOPE_ID_CHARS)
        || (scope.kind == ScopeKind::Project && scope.id != project_id)
    {
        return Err(rule("extension_scope_invalid"));
    }
    Ok(())
}

/// Activation-time narrower-cannot-weaken check: refuses when the requested
/// scope itself, the project scope of the same project, or the global scope
/// carries a revoked rule. Narrower revoked rules (for example another agent)
/// are enforced by [`resolve_availability`] at resolution time.
pub fn check_activation_allowed(
    rules: &[ScopeRule],
    requested: &ScopeRef,
    project_id: &str,
) -> Result<(), ExtensionError> {
    let project_scope = ScopeRef::project(project_id);
    let global_scope = ScopeRef::global();
    for existing in rules {
        if existing.state == ActivationState::Revoked
            && (&existing.scope == requested
                || existing.scope == project_scope
                || existing.scope == global_scope)
        {
            return Err(rule("extension_scope_restricted"));
        }
    }
    Ok(())
}
