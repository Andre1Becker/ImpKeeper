//! Reusable specialist agent template definitions.
//!
//! A template is declarative data: it describes role, objectives,
//! instructions, routing preferences, effort, skill references, tools,
//! permissions, context, resource limits, delegation, output, acceptance and
//! verification. Templates request nothing and grant nothing; tools, skills
//! and permissions must be subsets of the reviewed manifest and template
//! instantiation returns a deterministic descriptor without creating tasks,
//! workers, attempts or delegation slots.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::manifest::{
    Manifest, PermissionKind, PermissionRequest, is_extension_id, is_name_token,
    is_permission_target,
};
use crate::{ExtensionError, rule};

pub const TEMPLATE_SCHEMA_VERSION: u32 = 1;
pub const MAX_TEMPLATE_DEFINITION_BYTES: usize = 32 * 1024;
pub const MAX_TEMPLATE_TEXT_CHARS: usize = 8192;
pub const MAX_TEMPLATE_LIST: usize = 16;
pub const MAX_TEMPLATE_TOOLS: usize = 32;
pub const MAX_TEMPLATE_PERMISSIONS: usize = 32;
pub const MAX_TEMPLATE_TOKENS: u32 = 100_000;
pub const MAX_TEMPLATE_RUNTIME_SECONDS: u32 = 3600;
pub const MAX_TEMPLATE_DELEGATIONS: u32 = 8;
pub const MAX_TEMPLATE_BUDGET_UNITS: u64 = 1_000_000;
pub const MAX_TEMPLATE_OUTPUT_BYTES: u32 = 65_536;
pub const MAX_TEMPLATE_STRING_CHARS: usize = 512;

const REQUIRED_KEYS: [&str; 16] = [
    "schema_version",
    "template_id",
    "role",
    "objectives",
    "instructions",
    "routing",
    "effort",
    "skills",
    "tools",
    "permissions",
    "context",
    "resource_limits",
    "delegation",
    "output",
    "acceptance",
    "verification",
];
const ROUTING_KEYS: [&str; 1] = ["route_mode"];
const CONTEXT_KEYS: [&str; 1] = ["max_context_tokens"];
const LIMIT_KEYS: [&str; 3] = ["max_runtime_seconds", "max_delegations", "max_budget_units"];
const DELEGATION_KEYS: [&str; 2] = ["allowed", "max_depth"];
const OUTPUT_KEYS: [&str; 2] = ["format", "max_bytes"];
const PERMISSION_KEYS: [&str; 2] = ["kind", "target"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteMode {
    Default,
    LocalOnly,
    Pinned,
}

impl RouteMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::LocalOnly => "local_only",
            Self::Pinned => "pinned",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "default" => Some(Self::Default),
            "local_only" => Some(Self::LocalOnly),
            "pinned" => Some(Self::Pinned),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateEffort {
    Low,
    Medium,
    High,
}

impl TemplateEffort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateOutputFormat {
    Text,
    Json,
    Report,
}

impl TemplateOutputFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
            Self::Report => "report",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "text" => Some(Self::Text),
            "json" => Some(Self::Json),
            "report" => Some(Self::Report),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateRouting {
    pub route_mode: RouteMode,
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateContext {
    pub max_context_tokens: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateResourceLimits {
    pub max_runtime_seconds: u32,
    pub max_delegations: u32,
    pub max_budget_units: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateDelegation {
    pub allowed: bool,
    pub max_depth: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateOutput {
    pub format: TemplateOutputFormat,
    pub max_bytes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTemplateDefinition {
    pub schema_version: u32,
    pub template_id: String,
    pub role: String,
    pub objectives: Vec<String>,
    pub instructions: String,
    pub routing: TemplateRouting,
    pub effort: TemplateEffort,
    pub skills: Vec<String>,
    pub tools: Vec<String>,
    pub permissions: Vec<PermissionRequest>,
    pub context: TemplateContext,
    pub resource_limits: TemplateResourceLimits,
    pub delegation: TemplateDelegation,
    pub output: TemplateOutput,
    pub acceptance: Vec<String>,
    pub verification: Vec<String>,
}

fn check_exact_keys(
    object: &Map<String, Value>,
    required: &[&str],
    optional: &[&str],
    unknown_label: &'static str,
    missing_label: &'static str,
) -> Result<(), ExtensionError> {
    for key in object.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err(rule(unknown_label));
        }
    }
    for key in required {
        if !object.contains_key(*key) {
            return Err(rule(missing_label));
        }
    }
    Ok(())
}

fn field_text<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, ExtensionError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_template_field"))
}

fn field_u64(object: &Map<String, Value>, key: &str) -> Result<u64, ExtensionError> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_template_field"))
}

fn is_plain_text(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn is_multiline_text(value: &str, max_chars: usize) -> bool {
    !value.is_empty()
        && value.chars().count() <= max_chars
        && value.trim() == value
        && !value
            .chars()
            .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
}

fn string_list(
    object: &Map<String, Value>,
    key: &str,
    max: usize,
    min: usize,
    max_chars: usize,
    label: &'static str,
) -> Result<Vec<String>, ExtensionError> {
    let items = object
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_template_field"))?;
    if items.len() < min || items.len() > max {
        return Err(rule(label));
    }
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .as_str()
            .ok_or_else(|| rule("extension_template_field"))?;
        if !is_plain_text(text, max_chars) {
            return Err(rule(label));
        }
        values.push(text.to_string());
    }
    Ok(values)
}

fn token_list(
    object: &Map<String, Value>,
    key: &str,
    max: usize,
    check: fn(&str) -> bool,
    label: &'static str,
) -> Result<Vec<String>, ExtensionError> {
    let items = object
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_template_field"))?;
    if items.len() > max {
        return Err(rule(label));
    }
    let mut seen = BTreeSet::new();
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        let token = item
            .as_str()
            .ok_or_else(|| rule("extension_template_field"))?;
        if !check(token) || !seen.insert(token) {
            return Err(rule(label));
        }
        values.push(token.to_string());
    }
    Ok(values)
}

/// Strictly parses and validates an agent template definition against the
/// reviewed manifest of its install in the fixed order: size, JSON, key sets,
/// typed decode, schema, id, role, objectives, instructions, routing, effort,
/// skills, tools, permission subset, context, resource limits, delegation,
/// output, acceptance and verification.
pub fn parse_agent_template(
    text: &str,
    manifest: &Manifest,
) -> Result<AgentTemplateDefinition, ExtensionError> {
    if text.len() > MAX_TEMPLATE_DEFINITION_BYTES {
        return Err(rule("extension_template_size"));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| rule("extension_template_parse"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_template_parse"))?;
    check_exact_keys(
        object,
        &REQUIRED_KEYS,
        &[],
        "extension_template_unknown_key",
        "extension_template_missing_key",
    )?;
    // Typed decode of nested objects/lists first (shape errors).
    let schema_version = field_u64(object, "schema_version")?;
    let template_id = field_text(object, "template_id")?;
    let role = field_text(object, "role")?;
    let objectives = string_list(
        object,
        "objectives",
        16,
        1,
        MAX_TEMPLATE_STRING_CHARS,
        "extension_template_objectives",
    )?;
    let instructions = field_text(object, "instructions")?;
    let routing_object = object
        .get("routing")
        .and_then(Value::as_object)
        .ok_or_else(|| rule("extension_template_field"))?;
    check_exact_keys(
        routing_object,
        &ROUTING_KEYS,
        &["provider_id"],
        "extension_template_routing",
        "extension_template_routing",
    )?;
    let route_mode_text = routing_object
        .get("route_mode")
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_template_routing"))?;
    let provider_id = match routing_object.get("provider_id") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .ok_or_else(|| rule("extension_template_routing"))?
                .to_string(),
        ),
    };
    let effort_text = field_text(object, "effort")?;
    let skills = token_list(
        object,
        "skills",
        MAX_TEMPLATE_LIST,
        is_extension_id,
        "extension_template_skills",
    )?;
    let tools = token_list(
        object,
        "tools",
        MAX_TEMPLATE_TOOLS,
        is_name_token,
        "extension_template_tool",
    )?;
    let permissions_value = object
        .get("permissions")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_template_field"))?;
    let context_object = object
        .get("context")
        .and_then(Value::as_object)
        .ok_or_else(|| rule("extension_template_field"))?;
    check_exact_keys(
        context_object,
        &CONTEXT_KEYS,
        &[],
        "extension_template_context",
        "extension_template_context",
    )?;
    let max_context_tokens = context_object
        .get("max_context_tokens")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_template_context"))?;
    let limits_object = object
        .get("resource_limits")
        .and_then(Value::as_object)
        .ok_or_else(|| rule("extension_template_field"))?;
    check_exact_keys(
        limits_object,
        &LIMIT_KEYS,
        &[],
        "extension_template_limit",
        "extension_template_limit",
    )?;
    let max_runtime_seconds = limits_object
        .get("max_runtime_seconds")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_template_limit"))?;
    let max_delegations = limits_object
        .get("max_delegations")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_template_limit"))?;
    let max_budget_units = limits_object
        .get("max_budget_units")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_template_limit"))?;
    let delegation_object = object
        .get("delegation")
        .and_then(Value::as_object)
        .ok_or_else(|| rule("extension_template_field"))?;
    check_exact_keys(
        delegation_object,
        &DELEGATION_KEYS,
        &[],
        "extension_template_delegation",
        "extension_template_delegation",
    )?;
    let delegation_allowed = delegation_object
        .get("allowed")
        .and_then(Value::as_bool)
        .ok_or_else(|| rule("extension_template_delegation"))?;
    let max_depth = delegation_object
        .get("max_depth")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_template_delegation"))?;
    let output_object = object
        .get("output")
        .and_then(Value::as_object)
        .ok_or_else(|| rule("extension_template_field"))?;
    check_exact_keys(
        output_object,
        &OUTPUT_KEYS,
        &[],
        "extension_template_output",
        "extension_template_output",
    )?;
    let output_format_text = output_object
        .get("format")
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_template_output"))?;
    let output_max_bytes = output_object
        .get("max_bytes")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_template_output"))?;
    let acceptance = string_list(
        object,
        "acceptance",
        MAX_TEMPLATE_LIST,
        1,
        MAX_TEMPLATE_STRING_CHARS,
        "extension_template_acceptance",
    )?;
    let verification = token_list(
        object,
        "verification",
        MAX_TEMPLATE_LIST,
        is_name_token,
        "extension_template_verification",
    )?;

    if schema_version != u64::from(TEMPLATE_SCHEMA_VERSION) {
        return Err(rule("extension_template_schema"));
    }
    if !is_name_token(template_id) {
        return Err(rule("extension_template_id"));
    }
    if !is_name_token(role) {
        return Err(rule("extension_template_role"));
    }
    if !is_multiline_text(instructions, MAX_TEMPLATE_TEXT_CHARS) {
        return Err(rule("extension_template_instructions"));
    }
    let route_mode =
        RouteMode::from_label(route_mode_text).ok_or_else(|| rule("extension_template_routing"))?;
    match (route_mode, &provider_id) {
        (RouteMode::Pinned, Some(id)) if is_name_token(id) => {}
        (RouteMode::Pinned, _) => return Err(rule("extension_template_routing")),
        (_, Some(_)) => return Err(rule("extension_template_routing")),
        (_, None) => {}
    }
    let effort =
        TemplateEffort::from_label(effort_text).ok_or_else(|| rule("extension_template_effort"))?;
    for tool in &tools {
        if !manifest.tools.iter().any(|declared| declared == tool) {
            return Err(rule("extension_template_tool"));
        }
    }
    if permissions_value.len() > MAX_TEMPLATE_PERMISSIONS {
        return Err(rule("extension_template_permission"));
    }
    let mut permissions = Vec::with_capacity(permissions_value.len());
    for entry in permissions_value {
        let permission = entry
            .as_object()
            .ok_or_else(|| rule("extension_template_permission"))?;
        check_exact_keys(
            permission,
            &PERMISSION_KEYS,
            &[],
            "extension_template_permission",
            "extension_template_permission",
        )?;
        let kind = PermissionKind::from_label(
            permission
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| rule("extension_template_permission"))?,
        )
        .ok_or_else(|| rule("extension_template_permission"))?;
        let target = permission
            .get("target")
            .and_then(Value::as_str)
            .ok_or_else(|| rule("extension_template_permission"))?;
        if !is_permission_target(target) {
            return Err(rule("extension_template_permission"));
        }
        let request = PermissionRequest {
            kind,
            target: target.to_string(),
        };
        if !manifest.permissions.contains(&request) || permissions.contains(&request) {
            return Err(rule("extension_template_permission"));
        }
        permissions.push(request);
    }
    if max_context_tokens == 0
        || max_context_tokens > u64::from(MAX_TEMPLATE_TOKENS)
        || max_context_tokens > u64::from(manifest.resource_limits.max_context_tokens)
    {
        return Err(rule("extension_template_context"));
    }
    if max_runtime_seconds == 0
        || max_runtime_seconds > u64::from(MAX_TEMPLATE_RUNTIME_SECONDS)
        || (manifest.resource_limits.max_runtime_seconds > 0
            && max_runtime_seconds > u64::from(manifest.resource_limits.max_runtime_seconds))
    {
        return Err(rule("extension_template_limit"));
    }
    if max_delegations > u64::from(MAX_TEMPLATE_DELEGATIONS)
        || max_budget_units == 0
        || max_budget_units > MAX_TEMPLATE_BUDGET_UNITS
    {
        return Err(rule("extension_template_limit"));
    }
    if max_depth > 2 || (!delegation_allowed && max_depth != 0) {
        return Err(rule("extension_template_delegation"));
    }
    let output_format = TemplateOutputFormat::from_label(output_format_text)
        .ok_or_else(|| rule("extension_template_output"))?;
    if output_max_bytes == 0 || output_max_bytes > u64::from(MAX_TEMPLATE_OUTPUT_BYTES) {
        return Err(rule("extension_template_output"));
    }
    Ok(AgentTemplateDefinition {
        schema_version: u32::try_from(schema_version)
            .map_err(|_| rule("extension_template_field"))?,
        template_id: template_id.to_string(),
        role: role.to_string(),
        objectives,
        instructions: instructions.to_string(),
        routing: TemplateRouting {
            route_mode,
            provider_id,
        },
        effort,
        skills,
        tools,
        permissions,
        context: TemplateContext {
            max_context_tokens: u32::try_from(max_context_tokens)
                .map_err(|_| rule("extension_template_context"))?,
        },
        resource_limits: TemplateResourceLimits {
            max_runtime_seconds: u32::try_from(max_runtime_seconds)
                .map_err(|_| rule("extension_template_limit"))?,
            max_delegations: u32::try_from(max_delegations)
                .map_err(|_| rule("extension_template_limit"))?,
            max_budget_units,
        },
        delegation: TemplateDelegation {
            allowed: delegation_allowed,
            max_depth: u32::try_from(max_depth)
                .map_err(|_| rule("extension_template_delegation"))?,
        },
        output: TemplateOutput {
            format: output_format,
            max_bytes: u32::try_from(output_max_bytes)
                .map_err(|_| rule("extension_template_output"))?,
        },
        acceptance,
        verification,
    })
}

/// Deterministic redacted descriptor returned by template instantiation.
/// Lists only currently active in-project skills; tools and permissions are
/// references only and grant nothing. No rows, workers or tasks are created.
pub fn instantiate_descriptor(
    definition: &AgentTemplateDefinition,
    active_skills: &[String],
) -> Value {
    let mut available = Vec::new();
    let mut excluded = Vec::new();
    for skill in &definition.skills {
        if active_skills.iter().any(|id| id == skill) {
            available.push(skill.clone());
        } else {
            excluded.push(skill.clone());
        }
    }
    let permissions: Vec<Value> = definition
        .permissions
        .iter()
        .map(|request| json!({"kind": request.kind.as_str(), "target": request.target}))
        .collect();
    json!({
        "schema_version": definition.schema_version,
        "template_id": definition.template_id,
        "role": definition.role,
        "objectives": definition.objectives,
        "instructions": definition.instructions,
        "routing": {
            "route_mode": definition.routing.route_mode.as_str(),
            "provider_id": definition.routing.provider_id,
        },
        "effort": definition.effort.as_str(),
        "active_skills": available,
        "inactive_skills": excluded,
        "tools": definition.tools,
        "permissions": permissions,
        "grants": [],
        "context": {"max_context_tokens": definition.context.max_context_tokens},
        "resource_limits": {
            "max_runtime_seconds": definition.resource_limits.max_runtime_seconds,
            "max_delegations": definition.resource_limits.max_delegations,
            "max_budget_units": definition.resource_limits.max_budget_units,
        },
        "delegation": {
            "allowed": definition.delegation.allowed,
            "max_depth": definition.delegation.max_depth,
        },
        "output": {
            "format": definition.output.format.as_str(),
            "max_bytes": definition.output.max_bytes,
        },
        "acceptance": definition.acceptance,
        "verification": definition.verification,
    })
}
