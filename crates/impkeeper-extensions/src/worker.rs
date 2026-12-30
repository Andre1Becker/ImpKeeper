//! Pure deterministic validation helpers for executable extension workers and
//! MCP server registration: activation eligibility by type and entry point,
//! worker input bounds and digest, environment/credential/config declaration
//! checks, timeout bounds, the canonical worker payload, the loopback MCP
//! endpoint parser and fixed completion label validation.
//!
//! Like the rest of this crate the module is pure: it spawns no process, opens
//! no network connection, reads no file from disk and never executes package
//! content.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::manifest::{
    EntryPoint, EntryPointKind, ExtensionType, Manifest, PermissionKind, is_host_token,
    is_name_token,
};
use crate::{ExtensionError, rule};

pub const MAX_WORKER_INPUTS: usize = 16;
pub const MAX_WORKER_INPUT_NAME_CHARS: usize = 64;
pub const MAX_WORKER_INPUT_VALUE_BYTES: usize = 512;
pub const MAX_WORKER_INPUT_TOTAL_BYTES: usize = 2048;
pub const MAX_WORKER_ENV_NAMES: usize = 16;
pub const MAX_WORKER_CREDENTIAL_NAMES: usize = 16;
pub const MAX_WORKER_CONFIG_KEYS: usize = 16;
pub const MAX_WORKER_TIMEOUT_SECONDS: u32 = 60;
pub const MAX_MCP_ARGUMENTS_BYTES: usize = 4096;
pub const MAX_MCP_TOOL_NAME_CHARS: usize = 64;
pub const MAX_TRANSPORT_REF_CHARS: usize = 128;

// Digest domain for worker input digests. The `synapbench-` prefix is part of
// the persisted digest input and must never change; pin it with a literal test
// below. (`WORKER_PAYLOAD_TAG` is a payload tag, not a digest domain.)
const WORKER_INPUT_DOMAIN: &str = "synapbench-extension-worker-input-v1\n";
const WORKER_PAYLOAD_TAG: &str = "synapbench-extension-worker-v1";

pub const WORKER_ELIGIBLE_TYPES: [ExtensionType; 7] = [
    ExtensionType::Tool,
    ExtensionType::Plugin,
    ExtensionType::ContextProcessor,
    ExtensionType::OutputFilter,
    ExtensionType::Evaluator,
    ExtensionType::KnowledgeConnector,
    ExtensionType::NotificationConnector,
];

pub const WORKER_OUTCOMES: [&str; 6] =
    ["ok", "failed", "timeout", "cancelled", "waiting", "denied"];
pub const WORKER_REASONS: [&str; 9] = [
    "ok",
    "worker_failed",
    "worker_output_invalid",
    "worker_timeout",
    "worker_cancelled",
    "worker_unavailable",
    "credential_locked",
    "credential_unavailable",
    "credential_denied",
];
pub const MCP_HEALTH_OUTCOMES: [&str; 6] = [
    "ok",
    "failed",
    "timeout",
    "cancelled",
    "unavailable",
    "denied",
];
pub const MCP_HEALTH_REASONS: [&str; 10] = [
    "ok",
    "mcp_failed",
    "mcp_timeout",
    "mcp_cancelled",
    "mcp_version_unsupported",
    "mcp_identity_mismatch",
    "mcp_schema_invalid",
    "mcp_oversize",
    "mcp_unavailable",
    "mcp_denied",
];
pub const MCP_CALL_OUTCOMES: [&str; 7] = [
    "ok",
    "tool_error",
    "failed",
    "timeout",
    "cancelled",
    "unavailable",
    "denied",
];
pub const MCP_CALL_REASONS: [&str; 11] = [
    "ok",
    "tool_error",
    "mcp_failed",
    "mcp_timeout",
    "mcp_cancelled",
    "mcp_version_unsupported",
    "mcp_identity_mismatch",
    "mcp_schema_invalid",
    "mcp_oversize",
    "mcp_unavailable",
    "mcp_denied",
];

/// How an installation may be activated in contract version 4: declarative
/// skills, worker-backed executable types, MCP servers and the declarative
/// hook, agent template and workflow template types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationKind {
    Skill,
    Worker,
    Mcp,
    Hook,
    AgentTemplate,
    WorkflowTemplate,
}

pub fn is_worker_type(extension_type: ExtensionType) -> bool {
    WORKER_ELIGIBLE_TYPES.contains(&extension_type)
}

pub fn is_mcp_type(extension_type: ExtensionType) -> bool {
    matches!(extension_type, ExtensionType::McpServer)
}

fn single_entry_point(manifest: &Manifest, expected: EntryPointKind) -> Option<&EntryPoint> {
    let mut found: Option<&EntryPoint> = None;
    for entry in &manifest.entry_points {
        match entry.kind {
            EntryPointKind::Instructions => {}
            kind if kind == expected => {
                if found.is_some() {
                    return None;
                }
                found = Some(entry);
            }
            _ => return None,
        }
    }
    found
}

/// The single `hook` entry point of a `hook` install.
pub fn hook_entry_point(manifest: &Manifest) -> Option<&EntryPoint> {
    if !matches!(manifest.extension_type, ExtensionType::Hook) {
        return None;
    }
    single_entry_point(manifest, EntryPointKind::Hook)
}

/// The single `template` entry point of an `agent_template` install.
pub fn template_entry_point(manifest: &Manifest) -> Option<&EntryPoint> {
    if !matches!(manifest.extension_type, ExtensionType::AgentTemplate) {
        return None;
    }
    single_entry_point(manifest, EntryPointKind::Template)
}

/// The single `workflow` entry point of a `workflow_template` install.
pub fn workflow_entry_point(manifest: &Manifest) -> Option<&EntryPoint> {
    if !matches!(manifest.extension_type, ExtensionType::WorkflowTemplate) {
        return None;
    }
    single_entry_point(manifest, EntryPointKind::Workflow)
}

/// The single `script` or `executable` entry point of a worker-eligible type.
/// Any other non-instructions entry point kind disqualifies the package.
pub fn worker_entry_point(manifest: &Manifest) -> Option<&EntryPoint> {
    if !is_worker_type(manifest.extension_type) {
        return None;
    }
    let mut found: Option<&EntryPoint> = None;
    for entry in &manifest.entry_points {
        match entry.kind {
            EntryPointKind::Script | EntryPointKind::Executable => {
                if found.is_some() {
                    return None;
                }
                found = Some(entry);
            }
            EntryPointKind::Instructions => {}
            EntryPointKind::Server
            | EntryPointKind::Module
            | EntryPointKind::Hook
            | EntryPointKind::Template
            | EntryPointKind::Workflow => return None,
        }
    }
    found
}

/// The single `server` entry point of an `mcp_server` install.
pub fn mcp_entry_point(manifest: &Manifest) -> Option<&EntryPoint> {
    if !is_mcp_type(manifest.extension_type) {
        return None;
    }
    let mut found: Option<&EntryPoint> = None;
    for entry in &manifest.entry_points {
        match entry.kind {
            EntryPointKind::Server => {
                if found.is_some() {
                    return None;
                }
                found = Some(entry);
            }
            EntryPointKind::Instructions => {}
            EntryPointKind::Script
            | EntryPointKind::Executable
            | EntryPointKind::Module
            | EntryPointKind::Hook
            | EntryPointKind::Template
            | EntryPointKind::Workflow => {
                return None;
            }
        }
    }
    found
}

pub fn manifest_activation_kind(manifest: &Manifest) -> Option<ActivationKind> {
    if matches!(manifest.extension_type, ExtensionType::Skill) {
        Some(ActivationKind::Skill)
    } else if worker_entry_point(manifest).is_some() {
        Some(ActivationKind::Worker)
    } else if mcp_entry_point(manifest).is_some() {
        Some(ActivationKind::Mcp)
    } else if hook_entry_point(manifest).is_some() {
        Some(ActivationKind::Hook)
    } else if template_entry_point(manifest).is_some() {
        Some(ActivationKind::AgentTemplate)
    } else if workflow_entry_point(manifest).is_some() {
        Some(ActivationKind::WorkflowTemplate)
    } else {
        None
    }
}

pub fn validate_worker_entry<'a>(
    manifest: &'a Manifest,
    path: &str,
) -> Result<&'a EntryPoint, ExtensionError> {
    match worker_entry_point(manifest) {
        Some(entry) if entry.path == path => Ok(entry),
        _ => Err(rule("extension_worker_entry")),
    }
}

pub fn validate_mcp_permission(manifest: &Manifest) -> Result<(), ExtensionError> {
    if manifest
        .permissions
        .iter()
        .any(|request| request.kind == PermissionKind::Mcp)
    {
        Ok(())
    } else {
        Err(rule("extension_mcp_permission"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerInput {
    pub name: String,
    pub value: String,
}

pub fn validate_worker_inputs(inputs: &[WorkerInput]) -> Result<(), ExtensionError> {
    if inputs.len() > MAX_WORKER_INPUTS {
        return Err(rule("extension_worker_input_limit"));
    }
    let mut names = BTreeSet::new();
    let mut total = 0usize;
    for input in inputs {
        if !is_name_token(&input.name) {
            return Err(rule("extension_worker_input"));
        }
        if input.value.len() > MAX_WORKER_INPUT_VALUE_BYTES
            || input
                .value
                .chars()
                .any(|c| c == '\0' || (c.is_control() && !"\n\r\t".contains(c)))
        {
            return Err(rule("extension_worker_input"));
        }
        if !names.insert(input.name.as_str()) {
            return Err(rule("extension_worker_input"));
        }
        total = total.saturating_add(input.value.len());
    }
    if total > MAX_WORKER_INPUT_TOTAL_BYTES {
        return Err(rule("extension_worker_input_limit"));
    }
    Ok(())
}

pub fn worker_input_digest(inputs: &[WorkerInput]) -> String {
    let mut sorted: Vec<&WorkerInput> = inputs.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut hasher = Sha256::new();
    hasher.update(WORKER_INPUT_DOMAIN.as_bytes());
    for input in sorted {
        hasher.update(format!("{}\0{}\n", input.name, input.value).as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// Environment variable names must be unique bounded host tokens and each one
/// must be declared by an `env` permission of the installed manifest.
pub fn validate_worker_env_names(
    names: &[String],
    manifest: &Manifest,
) -> Result<(), ExtensionError> {
    if names.len() > MAX_WORKER_ENV_NAMES {
        return Err(rule("extension_worker_env"));
    }
    let mut seen = BTreeSet::new();
    for name in names {
        if !is_host_token(name, MAX_WORKER_INPUT_NAME_CHARS) || !seen.insert(name.as_str()) {
            return Err(rule("extension_worker_env"));
        }
        let declared = manifest
            .permissions
            .iter()
            .any(|request| request.kind == PermissionKind::Env && request.target == *name);
        if !declared {
            return Err(rule("extension_worker_env"));
        }
    }
    Ok(())
}

pub fn validate_worker_credential_names(
    names: &[String],
    manifest: &Manifest,
) -> Result<(), ExtensionError> {
    if names.len() > MAX_WORKER_CREDENTIAL_NAMES {
        return Err(rule("extension_worker_credential"));
    }
    let mut seen = BTreeSet::new();
    for name in names {
        if !is_name_token(name)
            || !seen.insert(name.as_str())
            || !manifest.credentials.contains(name)
        {
            return Err(rule("extension_worker_credential"));
        }
    }
    Ok(())
}

pub fn validate_worker_config_keys(
    keys: &[String],
    manifest: &Manifest,
) -> Result<(), ExtensionError> {
    if keys.len() > MAX_WORKER_CONFIG_KEYS {
        return Err(rule("extension_worker_config"));
    }
    let mut seen = BTreeSet::new();
    for key in keys {
        if !is_name_token(key) || !seen.insert(key.as_str()) || !manifest.config_keys.contains(key)
        {
            return Err(rule("extension_worker_config"));
        }
    }
    Ok(())
}

/// Effective worker timeout ceiling: the manifest runtime limit when set,
/// otherwise the host cap; never above the host cap.
pub fn worker_timeout_cap(manifest: &Manifest) -> u32 {
    let manifest_limit = manifest.resource_limits.max_runtime_seconds;
    if manifest_limit == 0 {
        MAX_WORKER_TIMEOUT_SECONDS
    } else {
        manifest_limit.min(MAX_WORKER_TIMEOUT_SECONDS)
    }
}

pub fn validate_worker_timeout(
    timeout_seconds: u32,
    manifest: &Manifest,
) -> Result<(), ExtensionError> {
    if timeout_seconds == 0 || timeout_seconds > worker_timeout_cap(manifest) {
        Err(rule("extension_worker_timeout"))
    } else {
        Ok(())
    }
}

/// Deterministic bounded payload handed to the fixture worker as one argument.
/// It contains input values (never credential values) plus declared names only.
pub fn worker_payload_json(
    entry_kind: &str,
    entry_path: &str,
    input_digest: &str,
    inputs: &[WorkerInput],
    env_names: &[String],
    credential_names: &[String],
    config_keys: &[String],
) -> String {
    let mut sorted_inputs: Vec<&WorkerInput> = inputs.iter().collect();
    sorted_inputs.sort_by(|a, b| a.name.cmp(&b.name));
    let input_values: Value = Value::Array(
        sorted_inputs
            .iter()
            .map(|input| json!({"name": input.name, "value": input.value}))
            .collect(),
    );
    let value = json!({
        "tag": WORKER_PAYLOAD_TAG,
        "entry_kind": entry_kind,
        "entry_path": entry_path,
        "input_digest": input_digest,
        "inputs": input_values,
        "env_names": sorted_strings(env_names),
        "credential_names": sorted_strings(credential_names),
        "config_keys": sorted_strings(config_keys),
    });
    value.to_string()
}

fn sorted_strings(values: &[String]) -> Vec<String> {
    let mut sorted: Vec<String> = values.to_vec();
    sorted.sort();
    sorted
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackEndpoint {
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl LoopbackEndpoint {
    pub fn canonical(&self) -> String {
        format!("http://{}:{}{}", self.host, self.port, self.path)
    }
}

/// Parses a canonical loopback Streamable HTTP endpoint:
/// `http://127.0.0.1:<port><path>` or `http://localhost:<port><path>`.
pub fn parse_loopback_endpoint(value: &str) -> Option<LoopbackEndpoint> {
    if value.len() > MAX_TRANSPORT_REF_CHARS || value.contains([' ', '?', '#', '\r', '\n']) {
        return None;
    }
    let rest = value.strip_prefix("http://")?;
    let (host, rest) = rest.split_once(':')?;
    if host != "127.0.0.1" && host != "localhost" {
        return None;
    }
    let index = rest.find('/')?;
    let (port_text, path) = (&rest[..index], &rest[index..]);
    if port_text.is_empty() || port_text.len() > 5 || !port_text.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let port: u16 = port_text.parse().ok()?;
    if port == 0 || path.len() > 128 || path == "/" || path.ends_with('/') {
        return None;
    }
    Some(LoopbackEndpoint {
        host: host.to_string(),
        port,
        path: path.to_string(),
    })
}

/// `stdio` transport references are bounded host tokens naming the
/// host-selected fixture program; `streamable_http` references must be a
/// canonical loopback endpoint.
pub fn validate_mcp_transport(kind: &str, transport_ref: &str) -> Result<(), ExtensionError> {
    match kind {
        "stdio" => {
            if is_host_token(transport_ref, MAX_TRANSPORT_REF_CHARS) {
                Ok(())
            } else {
                Err(rule("extension_mcp_transport"))
            }
        }
        "streamable_http" => match parse_loopback_endpoint(transport_ref) {
            Some(endpoint) if endpoint.canonical() == transport_ref => Ok(()),
            _ => Err(rule("extension_mcp_transport")),
        },
        _ => Err(rule("extension_mcp_transport")),
    }
}

pub fn validate_mcp_timeout(
    timeout_seconds: u32,
    manifest: &Manifest,
) -> Result<(), ExtensionError> {
    if timeout_seconds == 0 || timeout_seconds > worker_timeout_cap(manifest) {
        Err(rule("extension_mcp_timeout"))
    } else {
        Ok(())
    }
}

pub fn validate_mcp_tool_name(name: &str) -> Result<(), ExtensionError> {
    if is_name_token(name) && name.len() <= MAX_MCP_TOOL_NAME_CHARS {
        Ok(())
    } else {
        Err(rule("extension_mcp_tool"))
    }
}

/// Tool arguments are bounded JSON text with an object or null top level value.
pub fn validate_mcp_arguments(arguments_json: &str) -> Result<(), ExtensionError> {
    if arguments_json.len() > MAX_MCP_ARGUMENTS_BYTES || arguments_json.contains('\0') {
        return Err(rule("extension_mcp_arguments"));
    }
    match serde_json::from_str::<Value>(arguments_json) {
        Ok(Value::Object(_)) | Ok(Value::Null) => Ok(()),
        _ => Err(rule("extension_mcp_arguments")),
    }
}

fn outcome_in(list: &[&str], value: &str) -> bool {
    list.contains(&value)
}

/// Completion records must carry a fixed outcome/reason pair consistent with
/// the observed supervision flags. Anything else fails closed.
pub fn validate_worker_completion(
    outcome: &str,
    reason: &str,
    worker_started: bool,
    worker_stopped: bool,
) -> Result<(), ExtensionError> {
    let allowed = match outcome {
        "ok" => reason == "ok" && worker_started && worker_stopped,
        "failed" => match reason {
            "worker_unavailable" => !worker_started && !worker_stopped,
            "worker_failed" | "worker_output_invalid" => worker_stopped,
            _ => false,
        },
        "timeout" => {
            reason == "worker_timeout"
                && ((worker_started && worker_stopped) || (!worker_started && !worker_stopped))
        }
        "cancelled" => {
            reason == "worker_cancelled"
                && ((worker_started && worker_stopped) || (!worker_started && !worker_stopped))
        }
        "waiting" => reason == "credential_locked" && !worker_started && !worker_stopped,
        "denied" => {
            matches!(reason, "credential_unavailable" | "credential_denied")
                && !worker_started
                && !worker_stopped
        }
        _ => false,
    };
    if allowed && outcome_in(&WORKER_OUTCOMES, outcome) && outcome_in(&WORKER_REASONS, reason) {
        Ok(())
    } else {
        Err(rule("extension_worker_label"))
    }
}

pub fn validate_mcp_health_completion(
    outcome: &str,
    reason: &str,
    connected: bool,
    tools_count: u32,
) -> Result<(), ExtensionError> {
    if tools_count > 32 {
        return Err(rule("extension_mcp_label"));
    }
    let allowed = match outcome {
        "ok" => reason == "ok" && connected,
        "failed" => {
            matches!(
                reason,
                "mcp_failed"
                    | "mcp_version_unsupported"
                    | "mcp_identity_mismatch"
                    | "mcp_schema_invalid"
                    | "mcp_oversize"
            ) && !connected
        }
        "timeout" => reason == "mcp_timeout" && !connected,
        "cancelled" => reason == "mcp_cancelled" && !connected,
        "unavailable" => reason == "mcp_unavailable" && !connected,
        "denied" => reason == "mcp_denied" && !connected,
        _ => false,
    };
    if allowed
        && outcome_in(&MCP_HEALTH_OUTCOMES, outcome)
        && outcome_in(&MCP_HEALTH_REASONS, reason)
    {
        Ok(())
    } else {
        Err(rule("extension_mcp_label"))
    }
}

pub fn validate_mcp_call_completion(
    outcome: &str,
    reason: &str,
    is_error: bool,
    output_size: u32,
) -> Result<(), ExtensionError> {
    if output_size as usize > crate::MAX_BODY_BYTES {
        return Err(rule("extension_mcp_label"));
    }
    let allowed = match outcome {
        "ok" => reason == "ok" && !is_error,
        "tool_error" => reason == "tool_error" && is_error,
        "failed" => {
            matches!(
                reason,
                "mcp_failed"
                    | "mcp_version_unsupported"
                    | "mcp_identity_mismatch"
                    | "mcp_schema_invalid"
                    | "mcp_oversize"
            ) && !is_error
        }
        "timeout" => reason == "mcp_timeout" && !is_error,
        "cancelled" => reason == "mcp_cancelled" && !is_error,
        "unavailable" => reason == "mcp_unavailable" && !is_error,
        "denied" => reason == "mcp_denied" && !is_error,
        _ => false,
    };
    if allowed && outcome_in(&MCP_CALL_OUTCOMES, outcome) && outcome_in(&MCP_CALL_REASONS, reason) {
        Ok(())
    } else {
        Err(rule("extension_mcp_label"))
    }
}

/// Sorted unique `(name, value)` list description for audit/listing output.
pub fn input_names(inputs: &[WorkerInput]) -> Vec<String> {
    sorted_strings(
        &inputs
            .iter()
            .map(|input| input.name.clone())
            .collect::<Vec<_>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_input_domain_keeps_the_legacy_synapbench_prefix() {
        // The digest domain is persisted input; renaming it would change every
        // pre-rename worker input digest.
        assert_eq!(
            WORKER_INPUT_DOMAIN,
            "synapbench-extension-worker-input-v1\n"
        );
    }
}
