//! Declarative hook definitions and deterministic fixture evaluation.
//!
//! Hooks are data only: a hook definition never executes code and can only
//! restrict (deny or require approval), never expand authority. Evaluation is
//! deterministic over host-supplied event kinds, filters, invocation counts
//! and idempotency markers; the fixture-only switches `fixture_duration_ms` and
//! `fixture_failure` simulate a slow or failing evaluation for the timeout and
//! failure-handling paths.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::manifest::{Manifest, is_host_token, is_name_token};
use crate::{ExtensionError, rule};

pub const HOOK_SCHEMA_VERSION: u32 = 1;
pub const MAX_HOOK_DEFINITION_BYTES: usize = 16 * 1024;
pub const MAX_HOOK_PRIORITY: u32 = 1000;
pub const MAX_HOOK_TIMEOUT_MS: u32 = 60_000;
pub const MAX_HOOK_INVOCATIONS: u32 = 1024;
pub const MAX_HOOK_FILTER_VALUES: usize = 16;
pub const MAX_HOOK_ACTIONS: usize = 2;
pub const MAX_HOOK_DURATION_MS: u32 = 60_000;

const REQUIRED_KEYS: [&str; 10] = [
    "schema_version",
    "hook_id",
    "events",
    "mode",
    "priority",
    "timeout_ms",
    "failure_mode",
    "idempotent",
    "max_invocations",
    "actions",
];
const OPTIONAL_KEYS: [&str; 4] = [
    "tool_names",
    "task_ids",
    "fixture_duration_ms",
    "fixture_failure",
];
const ACTION_KEYS: [&str; 2] = ["kind", "reason"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HookEventKind {
    Task,
    Tool,
    File,
    Checkpoint,
    Session,
    Provider,
    Agent,
    Approval,
    Extension,
}

pub const HOOK_EVENT_KIND_ORDER: [HookEventKind; 9] = [
    HookEventKind::Task,
    HookEventKind::Tool,
    HookEventKind::File,
    HookEventKind::Checkpoint,
    HookEventKind::Session,
    HookEventKind::Provider,
    HookEventKind::Agent,
    HookEventKind::Approval,
    HookEventKind::Extension,
];

impl HookEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Tool => "tool",
            Self::File => "file",
            Self::Checkpoint => "checkpoint",
            Self::Session => "session",
            Self::Provider => "provider",
            Self::Agent => "agent",
            Self::Approval => "approval",
            Self::Extension => "extension",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        HOOK_EVENT_KIND_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookMode {
    Sync,
    Async,
}

impl HookMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Async => "async",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "sync" => Some(Self::Sync),
            "async" => Some(Self::Async),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookFailureMode {
    FailClosed,
    Continue,
}

impl HookFailureMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FailClosed => "fail_closed",
            Self::Continue => "continue",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "fail_closed" => Some(Self::FailClosed),
            "continue" => Some(Self::Continue),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookActionKind {
    Deny,
    RequireApproval,
}

impl HookActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deny => "deny",
            Self::RequireApproval => "require_approval",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "deny" => Some(Self::Deny),
            "require_approval" => Some(Self::RequireApproval),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookAction {
    pub kind: HookActionKind,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookDefinition {
    pub schema_version: u32,
    pub hook_id: String,
    pub events: Vec<HookEventKind>,
    pub mode: HookMode,
    pub priority: u32,
    pub timeout_ms: u32,
    pub failure_mode: HookFailureMode,
    pub idempotent: bool,
    pub max_invocations: u32,
    pub actions: Vec<HookAction>,
    pub tool_names: Vec<String>,
    pub task_ids: Vec<String>,
    pub fixture_duration_ms: u32,
    pub fixture_failure: bool,
}

fn check_key_set(object: &serde_json::Map<String, Value>) -> Result<(), ExtensionError> {
    for key in object.keys() {
        if !REQUIRED_KEYS.contains(&key.as_str()) && !OPTIONAL_KEYS.contains(&key.as_str()) {
            return Err(rule("extension_hook_unknown_key"));
        }
    }
    for key in REQUIRED_KEYS {
        if !object.contains_key(key) {
            return Err(rule("extension_hook_missing_key"));
        }
    }
    Ok(())
}

fn string_field<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a str, ExtensionError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_hook_field"))
}

fn u64_field(object: &serde_json::Map<String, Value>, key: &str) -> Result<u64, ExtensionError> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_hook_field"))
}

/// Strictly parses and validates a hook definition in the fixed order: size,
/// JSON, key sets, typed decode, schema, id, events, mode, priority, timeout,
/// failure mode, budget, actions (expansion check), filters and the manifest
/// runtime bound. Free-text redaction stays a storage concern.
pub fn parse_hook_definition(
    text: &str,
    manifest: &Manifest,
) -> Result<HookDefinition, ExtensionError> {
    if text.len() > MAX_HOOK_DEFINITION_BYTES {
        return Err(rule("extension_hook_size"));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| rule("extension_hook_parse"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_hook_parse"))?;
    check_key_set(object)?;
    // Typed decode of every present field.
    let schema_version = u64_field(object, "schema_version")?;
    let hook_id = string_field(object, "hook_id")?;
    let events_value = object
        .get("events")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_hook_field"))?;
    let events_text: Vec<&str> = events_value
        .iter()
        .map(|event| event.as_str().ok_or_else(|| rule("extension_hook_field")))
        .collect::<Result<_, _>>()?;
    let mode_text = string_field(object, "mode")?;
    let priority = u64_field(object, "priority")?;
    let timeout_ms = u64_field(object, "timeout_ms")?;
    let failure_mode_text = string_field(object, "failure_mode")?;
    let idempotent = object
        .get("idempotent")
        .and_then(Value::as_bool)
        .ok_or_else(|| rule("extension_hook_field"))?;
    let max_invocations = u64_field(object, "max_invocations")?;
    let actions_value = object
        .get("actions")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_hook_field"))?;
    let tool_names = parse_optional_tokens(object, "tool_names", is_name_token)?;
    let task_ids = parse_optional_tokens(object, "task_ids", |value| is_host_token(value, 64))?;
    let fixture_duration_ms = match object.get("fixture_duration_ms") {
        None => 0,
        Some(value) => value.as_u64().ok_or_else(|| rule("extension_hook_field"))?,
    };
    let fixture_failure = match object.get("fixture_failure") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| rule("extension_hook_field"))?,
    };

    if schema_version != u64::from(HOOK_SCHEMA_VERSION) {
        return Err(rule("extension_hook_schema"));
    }
    if !is_name_token(hook_id) {
        return Err(rule("extension_hook_id"));
    }
    if events_text.is_empty() || events_text.len() > HOOK_EVENT_KIND_ORDER.len() {
        return Err(rule("extension_hook_event"));
    }
    let mut events = Vec::with_capacity(events_text.len());
    let mut seen_events = BTreeSet::new();
    for label in events_text {
        let kind = HookEventKind::from_label(label).ok_or_else(|| rule("extension_hook_event"))?;
        if !seen_events.insert(kind) {
            return Err(rule("extension_hook_event"));
        }
        events.push(kind);
    }
    let mode = HookMode::from_label(mode_text).ok_or_else(|| rule("extension_hook_mode"))?;
    if priority > u64::from(MAX_HOOK_PRIORITY) {
        return Err(rule("extension_hook_priority"));
    }
    if timeout_ms == 0 || timeout_ms > u64::from(MAX_HOOK_TIMEOUT_MS) {
        return Err(rule("extension_hook_timeout"));
    }
    let failure_mode = HookFailureMode::from_label(failure_mode_text)
        .ok_or_else(|| rule("extension_hook_failure"))?;
    if max_invocations == 0 || max_invocations > u64::from(MAX_HOOK_INVOCATIONS) {
        return Err(rule("extension_hook_budget"));
    }
    if actions_value.len() > MAX_HOOK_ACTIONS {
        return Err(rule("extension_hook_action"));
    }
    let mut actions = Vec::with_capacity(actions_value.len());
    let mut seen_actions = BTreeSet::new();
    for action in actions_value {
        let action_object = action
            .as_object()
            .ok_or_else(|| rule("extension_hook_action"))?;
        for key in action_object.keys() {
            if !ACTION_KEYS.contains(&key.as_str()) {
                return Err(rule("extension_hook_action"));
            }
        }
        for key in ACTION_KEYS {
            if !action_object.contains_key(key) {
                return Err(rule("extension_hook_action"));
            }
        }
        let kind_label = action_object
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| rule("extension_hook_action"))?;
        let kind = HookActionKind::from_label(kind_label)
            .ok_or_else(|| rule("extension_hook_expansion"))?;
        let reason = action_object
            .get("reason")
            .and_then(Value::as_str)
            .ok_or_else(|| rule("extension_hook_action"))?;
        if !is_name_token(reason) {
            return Err(rule("extension_hook_action"));
        }
        if !seen_actions.insert(kind.as_str()) {
            return Err(rule("extension_hook_action"));
        }
        actions.push(HookAction {
            kind,
            reason: reason.to_string(),
        });
    }
    // Filters were decoded and bounded above; require unique tokens.
    for values in [&tool_names, &task_ids] {
        if values.len() > MAX_HOOK_FILTER_VALUES {
            return Err(rule("extension_hook_filter"));
        }
    }
    for value in &tool_names {
        if !is_name_token(value) {
            return Err(rule("extension_hook_filter"));
        }
    }
    for value in &task_ids {
        if !is_host_token(value, 64) {
            return Err(rule("extension_hook_filter"));
        }
    }
    if fixture_duration_ms > u64::from(MAX_HOOK_DURATION_MS) {
        return Err(rule("extension_hook_field"));
    }
    let manifest_seconds = manifest.resource_limits.max_runtime_seconds;
    if manifest_seconds > 0 && timeout_ms > u64::from(manifest_seconds).saturating_mul(1000) {
        return Err(rule("extension_hook_timeout"));
    }
    Ok(HookDefinition {
        schema_version: u32::try_from(schema_version).map_err(|_| rule("extension_hook_field"))?,
        hook_id: hook_id.to_string(),
        events,
        mode,
        priority: u32::try_from(priority).map_err(|_| rule("extension_hook_priority"))?,
        timeout_ms: u32::try_from(timeout_ms).map_err(|_| rule("extension_hook_timeout"))?,
        failure_mode,
        idempotent,
        max_invocations: u32::try_from(max_invocations)
            .map_err(|_| rule("extension_hook_budget"))?,
        actions,
        tool_names,
        task_ids,
        fixture_duration_ms: u32::try_from(fixture_duration_ms)
            .map_err(|_| rule("extension_hook_field"))?,
        fixture_failure,
    })
}

fn parse_optional_tokens(
    object: &serde_json::Map<String, Value>,
    key: &str,
    check: fn(&str) -> bool,
) -> Result<Vec<String>, ExtensionError> {
    let Some(value) = object.get(key) else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| rule("extension_hook_field"))?;
    if items.len() > MAX_HOOK_FILTER_VALUES {
        return Err(rule("extension_hook_filter"));
    }
    let mut seen = BTreeSet::new();
    let mut tokens = Vec::with_capacity(items.len());
    for item in items {
        let token = item.as_str().ok_or_else(|| rule("extension_hook_field"))?;
        if !check(token) || !seen.insert(token) {
            return Err(rule("extension_hook_filter"));
        }
        tokens.push(token.to_string());
    }
    Ok(tokens)
}

/// True when the definition's event, tool and task filters match the event.
pub fn matches_hook_event(
    definition: &HookDefinition,
    event: HookEventKind,
    tool_name: Option<&str>,
    task_id: Option<&str>,
) -> bool {
    if !definition.events.contains(&event) {
        return false;
    }
    if !definition.tool_names.is_empty()
        && !tool_name.is_some_and(|name| definition.tool_names.iter().any(|tool| tool == name))
    {
        return false;
    }
    if !definition.task_ids.is_empty()
        && !task_id.is_some_and(|id| definition.task_ids.iter().any(|task| task == id))
    {
        return false;
    }
    true
}

/// Deterministic evaluation order: priority descending, then registration
/// sequence ascending.
pub fn order_hooks(items: &mut [(i64, HookDefinition)]) {
    items.sort_by(|left, right| {
        right
            .1
            .priority
            .cmp(&left.1.priority)
            .then_with(|| left.0.cmp(&right.0))
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookOutcome {
    Allowed,
    Denied,
    ApprovalRequired,
    TimedOut,
    Failed,
    SkippedBudget,
    Duplicate,
    SkippedRecursion,
}

pub const HOOK_OUTCOME_ORDER: [HookOutcome; 8] = [
    HookOutcome::Allowed,
    HookOutcome::Denied,
    HookOutcome::ApprovalRequired,
    HookOutcome::TimedOut,
    HookOutcome::Failed,
    HookOutcome::SkippedBudget,
    HookOutcome::Duplicate,
    HookOutcome::SkippedRecursion,
];

impl HookOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Denied => "denied",
            Self::ApprovalRequired => "approval_required",
            Self::TimedOut => "timed_out",
            Self::Failed => "failed",
            Self::SkippedBudget => "skipped_budget",
            Self::Duplicate => "duplicate",
            Self::SkippedRecursion => "skipped_recursion",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        HOOK_OUTCOME_ORDER
            .iter()
            .copied()
            .find(|candidate| candidate.as_str() == label)
    }

    /// History rows with these outcomes never consume invocation budget.
    pub fn consumes_budget(self) -> bool {
        !matches!(
            self,
            Self::SkippedBudget | Self::Duplicate | Self::SkippedRecursion
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEvaluation {
    /// Outcome recorded in history (or returned in a dry-run plan).
    pub outcome: HookOutcome,
    /// Fixed reason label recorded with the outcome.
    pub reason: String,
    /// Gating action contributed to the aggregate decision, if any.
    pub action: Option<HookActionKind>,
    /// Whether a new history row is written (false for duplicates and
    /// dry-run evaluations that the caller chooses not to persist).
    pub record: bool,
    /// Whether the invocation consumes one budget unit.
    pub debits_budget: bool,
}

/// Evaluates one matching hook deterministically. `prior_invocations` counts
/// existing budget-consuming rows and `duplicate_exists` tells whether a
/// budget-consuming invocation with the same idempotency key already exists.
pub fn evaluate_hook(
    definition: &HookDefinition,
    prior_invocations: u32,
    duplicate_exists: bool,
) -> HookEvaluation {
    let sync = definition.mode == HookMode::Sync;
    let fail_closed = definition.failure_mode == HookFailureMode::FailClosed;
    if definition.idempotent && duplicate_exists {
        return HookEvaluation {
            outcome: HookOutcome::Duplicate,
            reason: "hook_idempotent_duplicate".to_string(),
            action: None,
            record: false,
            debits_budget: false,
        };
    }
    if prior_invocations >= definition.max_invocations {
        return HookEvaluation {
            outcome: HookOutcome::SkippedBudget,
            reason: "hook_budget_exhausted".to_string(),
            action: None,
            record: true,
            debits_budget: false,
        };
    }
    if definition.fixture_duration_ms > definition.timeout_ms {
        return HookEvaluation {
            outcome: HookOutcome::TimedOut,
            reason: "hook_timeout".to_string(),
            action: (sync && fail_closed).then_some(HookActionKind::Deny),
            record: true,
            debits_budget: true,
        };
    }
    if definition.fixture_failure {
        return HookEvaluation {
            outcome: HookOutcome::Failed,
            reason: "hook_failed".to_string(),
            action: (sync && fail_closed).then_some(HookActionKind::Deny),
            record: true,
            debits_budget: true,
        };
    }
    let deny = definition
        .actions
        .iter()
        .find(|action| action.kind == HookActionKind::Deny);
    let require = definition
        .actions
        .iter()
        .find(|action| action.kind == HookActionKind::RequireApproval);
    if let Some(action) = deny {
        return HookEvaluation {
            outcome: HookOutcome::Denied,
            reason: action.reason.clone(),
            action: sync.then_some(HookActionKind::Deny),
            record: true,
            debits_budget: true,
        };
    }
    if let Some(action) = require {
        return HookEvaluation {
            outcome: HookOutcome::ApprovalRequired,
            reason: action.reason.clone(),
            action: sync.then_some(HookActionKind::RequireApproval),
            record: true,
            debits_budget: true,
        };
    }
    HookEvaluation {
        outcome: HookOutcome::Allowed,
        reason: "hook_ok".to_string(),
        action: None,
        record: true,
        debits_budget: true,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookDecision {
    /// `denied`, `approval_required` or `allowed`.
    pub decision: &'static str,
    pub reason: String,
}

/// Aggregates the deterministic decision over all evaluated hooks (in
/// evaluation order): `denied` > `approval_required` > `allowed`. Only sync
/// hook evaluations contribute gating actions; async hooks never gate.
pub fn aggregate_hook_decision(evaluations: &[HookEvaluation]) -> HookDecision {
    if let Some(entry) = evaluations
        .iter()
        .find(|evaluation| evaluation.action == Some(HookActionKind::Deny))
    {
        return HookDecision {
            decision: "denied",
            reason: entry.reason.clone(),
        };
    }
    if let Some(entry) = evaluations
        .iter()
        .find(|evaluation| evaluation.action == Some(HookActionKind::RequireApproval))
    {
        return HookDecision {
            decision: "approval_required",
            reason: entry.reason.clone(),
        };
    }
    HookDecision {
        decision: "allowed",
        reason: "hook_allowed".to_string(),
    }
}

pub const HOOK_DECISIONS: [&str; 3] = ["denied", "approval_required", "allowed"];
