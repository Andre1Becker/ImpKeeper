//! Declarative workflow template definitions, parameter validation, bounded
//! subworkflow expansion and node state helpers.
//!
//! Workflow templates are data: they are validated strictly, expanded into a
//! bounded plan and then executed only through the existing WP05 durable
//! orchestrator (no second scheduler, no process or provider call here).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::manifest::{canonical_json, is_extension_id, is_name_token};
use crate::{ExtensionError, rule};

pub const WORKFLOW_SCHEMA_VERSION: u32 = 1;
pub const MAX_WORKFLOW_DEFINITION_BYTES: usize = 64 * 1024;
pub const MAX_WORKFLOW_PARAMETERS: usize = 16;
pub const MAX_WORKFLOW_NODES: usize = 16;
pub const MAX_WORKFLOW_CONCURRENCY: u32 = 4;
pub const MAX_WORKFLOW_RETRIES: u32 = 3;
pub const MAX_WORKFLOW_SUBWORKFLOW_DEPTH: u32 = 2;
pub const MAX_WORKFLOW_NODE_BUDGET_UNITS: u32 = 1000;
pub const MAX_WORKFLOW_BUDGET_UNITS: u64 = 1_000_000;
pub const MAX_WORKFLOW_PARAMETER_VALUES_BYTES: usize = 8 * 1024;
pub const MAX_WORKFLOW_STRING_LENGTH: u32 = 1024;
pub const MAX_WORKFLOW_NODE_ID_CHARS: usize = 64;
/// Digest tag for resolved workflow-parameter digests. The `synapbench-` prefix
/// is part of the persisted digest input and must never change; pin it with a
/// literal test below.
pub const WORKFLOW_PARAMETER_DIGEST_TAG: &str = "synapbench-extension-workflow-parameters-v1";

/// Deterministic digest over canonical resolved workflow parameters.
pub fn workflow_parameters_digest(canonical_json: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(WORKFLOW_PARAMETER_DIGEST_TAG.as_bytes());
    hasher.update(b"\n");
    hasher.update(canonical_json.as_bytes());
    hex::encode(hasher.finalize())
}

const TOP_LEVEL_KEYS: [&str; 5] = [
    "schema_version",
    "parameters",
    "nodes",
    "max_concurrency",
    "budget_units",
];
const PARAMETER_REQUIRED: [&str; 3] = ["name", "kind", "required"];
const PARAMETER_OPTIONAL: [&str; 4] = ["default", "min", "max", "max_length"];
const NODE_TOOL: [&str; 7] = [
    "tool",
    "operation",
    "optional",
    "retries",
    "requires_approval",
    "checkpoint",
    "budget_units",
];
const NODE_AGENT: [&str; 6] = [
    "template",
    "optional",
    "retries",
    "requires_approval",
    "checkpoint",
    "budget_units",
];
const NODE_SUBWORKFLOW: [&str; 2] = ["workflow_template", "optional"];
const CONDITION_KEYS: [&str; 2] = ["parameter", "equals"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterKind {
    String,
    Integer,
    Boolean,
}

impl ParameterKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Integer => "integer",
            Self::Boolean => "boolean",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "string" => Some(Self::String),
            "integer" => Some(Self::Integer),
            "boolean" => Some(Self::Boolean),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowParameter {
    pub name: String,
    pub kind: ParameterKind,
    pub required: bool,
    pub default: Option<Value>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub max_length: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowNodeKind {
    Tool,
    Agent,
    Subworkflow,
}

impl WorkflowNodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Agent => "agent",
            Self::Subworkflow => "subworkflow",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "tool" => Some(Self::Tool),
            "agent" => Some(Self::Agent),
            "subworkflow" => Some(Self::Subworkflow),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowCondition {
    pub parameter: String,
    pub equals: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowNode {
    pub id: String,
    pub kind: WorkflowNodeKind,
    pub tool: Option<String>,
    pub operation: Option<String>,
    pub template: Option<String>,
    pub workflow_template: Option<String>,
    pub depends_on: Vec<String>,
    pub optional: bool,
    pub retries: u32,
    pub requires_approval: bool,
    pub checkpoint: bool,
    pub budget_units: u32,
    pub when: Option<WorkflowCondition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowDefinition {
    pub schema_version: u32,
    pub parameters: Vec<WorkflowParameter>,
    pub nodes: Vec<WorkflowNode>,
    pub max_concurrency: u32,
    pub budget_units: u64,
}

fn is_node_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= MAX_WORKFLOW_NODE_ID_CHARS
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// Expanded ids may carry `/` separators between a subworkflow node and its
/// children, bounded and normalized.
fn is_expanded_node_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_WORKFLOW_NODE_ID_CHARS
        && !value.starts_with('/')
        && !value.ends_with('/')
        && !value.contains("//")
        && value.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'/')
        })
        && value
            .split('/')
            .all(|segment| !segment.is_empty() && is_node_id(segment))
}

fn value_matches_parameter(kind: ParameterKind, value: &Value) -> bool {
    match kind {
        ParameterKind::String => value.is_string(),
        ParameterKind::Integer => value.is_i64() || value.is_u64(),
        ParameterKind::Boolean => value.is_boolean(),
    }
}

fn value_in_bounds(parameter: &WorkflowParameter, value: &Value) -> bool {
    match parameter.kind {
        ParameterKind::String => {
            let Some(text) = value.as_str() else {
                return false;
            };
            let limit = parameter.max_length.unwrap_or(MAX_WORKFLOW_STRING_LENGTH) as usize;
            text.chars().count() <= limit && !text.contains('\0')
        }
        ParameterKind::Integer => {
            let Some(number) = value.as_i64() else {
                return false;
            };
            parameter.min.is_none_or(|min| number >= min)
                && parameter.max.is_none_or(|max| number <= max)
        }
        ParameterKind::Boolean => value.is_boolean(),
    }
}

fn check_keys(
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

fn parse_parameter(value: &Value) -> Result<WorkflowParameter, ExtensionError> {
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_workflow_parameter"))?;
    check_keys(
        object,
        &PARAMETER_REQUIRED,
        &PARAMETER_OPTIONAL,
        "extension_workflow_parameter",
        "extension_workflow_parameter",
    )?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_workflow_parameter"))?;
    let kind_label = object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_workflow_parameter"))?;
    let required = object
        .get("required")
        .and_then(Value::as_bool)
        .ok_or_else(|| rule("extension_workflow_parameter"))?;
    if !is_name_token(name) {
        return Err(rule("extension_workflow_parameter"));
    }
    let kind = ParameterKind::from_label(kind_label)
        .ok_or_else(|| rule("extension_workflow_parameter"))?;
    let default = match object.get("default") {
        None => None,
        Some(value) if value_matches_parameter(kind, value) => Some(value.clone()),
        Some(_) => return Err(rule("extension_workflow_parameter")),
    };
    if required && default.is_some() {
        return Err(rule("extension_workflow_parameter"));
    }
    let min = match object.get("min") {
        None => None,
        Some(value) => Some(
            value
                .as_i64()
                .ok_or_else(|| rule("extension_workflow_parameter"))?,
        ),
    };
    let max = match object.get("max") {
        None => None,
        Some(value) => Some(
            value
                .as_i64()
                .ok_or_else(|| rule("extension_workflow_parameter"))?,
        ),
    };
    let max_length = match object.get("max_length") {
        None => None,
        Some(value) => Some(
            u32::try_from(
                value
                    .as_u64()
                    .ok_or_else(|| rule("extension_workflow_parameter"))?,
            )
            .map_err(|_| rule("extension_workflow_parameter"))?,
        ),
    };
    if (min.is_some() || max.is_some()) && kind != ParameterKind::Integer {
        return Err(rule("extension_workflow_parameter"));
    }
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        return Err(rule("extension_workflow_parameter"));
    }
    if let Some(length) = max_length
        && (kind != ParameterKind::String || length == 0 || length > MAX_WORKFLOW_STRING_LENGTH)
    {
        return Err(rule("extension_workflow_parameter"));
    }
    let parameter = WorkflowParameter {
        name: name.to_string(),
        kind,
        required,
        default,
        min,
        max,
        max_length,
    };
    if let Some(default) = &parameter.default
        && !value_in_bounds(&parameter, default)
    {
        return Err(rule("extension_workflow_parameter"));
    }
    Ok(parameter)
}

fn parse_condition(
    value: &Value,
    parameters: &BTreeMap<String, &WorkflowParameter>,
) -> Result<WorkflowCondition, ExtensionError> {
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_workflow_field"))?;
    check_keys(
        object,
        &CONDITION_KEYS,
        &[],
        "extension_workflow_field",
        "extension_workflow_field",
    )?;
    let parameter = object
        .get("parameter")
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let equals = object
        .get("equals")
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let Some(declared) = parameters.get(parameter) else {
        return Err(rule("extension_workflow_condition"));
    };
    if !value_matches_parameter(declared.kind, equals) || !value_in_bounds(declared, equals) {
        return Err(rule("extension_workflow_condition"));
    }
    Ok(WorkflowCondition {
        parameter: parameter.to_string(),
        equals: equals.clone(),
    })
}

fn parse_node(
    value: &Value,
    parameters: &BTreeMap<String, &WorkflowParameter>,
) -> Result<WorkflowNode, ExtensionError> {
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let kind_label = object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let kind =
        WorkflowNodeKind::from_label(kind_label).ok_or_else(|| rule("extension_workflow_field"))?;
    let (specific, missing_label): (&[&str], &'static str) = match kind {
        WorkflowNodeKind::Tool => (&NODE_TOOL, "extension_workflow_missing_key"),
        WorkflowNodeKind::Agent => (&NODE_AGENT, "extension_workflow_missing_key"),
        WorkflowNodeKind::Subworkflow => (&NODE_SUBWORKFLOW, "extension_workflow_missing_key"),
    };
    check_keys(
        object,
        &[&["id", "kind", "depends_on"][..], specific].concat(),
        &["when"],
        "extension_workflow_unknown_key",
        missing_label,
    )?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let depends_value = object
        .get("depends_on")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let depends_on: Vec<String> = depends_value
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| rule("extension_workflow_field"))
        })
        .collect::<Result<_, _>>()?;
    let when = match object.get("when") {
        None => None,
        Some(value) => Some(parse_condition(value, parameters)?),
    };
    if !is_node_id(id) {
        return Err(rule("extension_workflow_node_id"));
    }
    let optional = match object.get("optional") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| rule("extension_workflow_field"))?,
    };
    let retries = match object.get("retries") {
        None => 0,
        Some(value) => value
            .as_u64()
            .ok_or_else(|| rule("extension_workflow_field"))?,
    };
    if retries > u64::from(MAX_WORKFLOW_RETRIES) {
        return Err(rule("extension_workflow_retries"));
    }
    let requires_approval = match object.get("requires_approval") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| rule("extension_workflow_field"))?,
    };
    let checkpoint = match object.get("checkpoint") {
        None => false,
        Some(value) => value
            .as_bool()
            .ok_or_else(|| rule("extension_workflow_field"))?,
    };
    let budget_units = match object.get("budget_units") {
        None => 0,
        Some(value) => value
            .as_u64()
            .ok_or_else(|| rule("extension_workflow_field"))?,
    };
    match kind {
        WorkflowNodeKind::Tool | WorkflowNodeKind::Agent => {
            if budget_units == 0 || budget_units > u64::from(MAX_WORKFLOW_NODE_BUDGET_UNITS) {
                return Err(rule("extension_workflow_budget"));
            }
        }
        WorkflowNodeKind::Subworkflow => {
            if object.contains_key("budget_units")
                || object.contains_key("retries")
                || object.contains_key("requires_approval")
                || object.contains_key("checkpoint")
            {
                return Err(rule("extension_workflow_unknown_key"));
            }
        }
    }
    let mut tool: Option<String> = None;
    let mut operation: Option<String> = None;
    let mut template: Option<String> = None;
    let mut workflow_template: Option<String> = None;
    let mut retries_u32 = 0u32;
    let mut budget_units_u32 = 0u32;
    match kind {
        WorkflowNodeKind::Tool => {
            let tool_name = object
                .get("tool")
                .and_then(Value::as_str)
                .ok_or_else(|| rule("extension_workflow_field"))?;
            let operation_name = object
                .get("operation")
                .and_then(Value::as_str)
                .ok_or_else(|| rule("extension_workflow_field"))?;
            if !is_name_token(tool_name) || !is_name_token(operation_name) {
                return Err(rule("extension_workflow_field"));
            }
            tool = Some(tool_name.to_string());
            operation = Some(operation_name.to_string());
            retries_u32 = u32::try_from(retries).map_err(|_| rule("extension_workflow_retries"))?;
            budget_units_u32 =
                u32::try_from(budget_units).map_err(|_| rule("extension_workflow_budget"))?;
        }
        WorkflowNodeKind::Agent => {
            let template_id = object
                .get("template")
                .and_then(Value::as_str)
                .ok_or_else(|| rule("extension_workflow_field"))?;
            if !is_extension_id(template_id) {
                return Err(rule("extension_workflow_field"));
            }
            template = Some(template_id.to_string());
            retries_u32 = u32::try_from(retries).map_err(|_| rule("extension_workflow_retries"))?;
            budget_units_u32 =
                u32::try_from(budget_units).map_err(|_| rule("extension_workflow_budget"))?;
        }
        WorkflowNodeKind::Subworkflow => {
            let reference = object
                .get("workflow_template")
                .and_then(Value::as_str)
                .ok_or_else(|| rule("extension_workflow_field"))?;
            if !is_extension_id(reference) {
                return Err(rule("extension_workflow_field"));
            }
            workflow_template = Some(reference.to_string());
        }
    }
    Ok(WorkflowNode {
        id: id.to_string(),
        kind,
        tool,
        operation,
        template,
        workflow_template,
        depends_on,
        optional,
        retries: retries_u32,
        requires_approval,
        checkpoint,
        budget_units: budget_units_u32,
        when,
    })
}

fn detect_cycle(edges: &BTreeMap<&str, Vec<&str>>) -> Result<(), ExtensionError> {
    fn visit<'a>(
        node: &'a str,
        edges: &BTreeMap<&'a str, Vec<&'a str>>,
        state: &mut BTreeMap<&'a str, u8>,
    ) -> Result<(), ExtensionError> {
        match state.get(node).copied().unwrap_or(0) {
            1 => return Err(rule("extension_workflow_cycle")),
            2 => return Ok(()),
            _ => {}
        }
        state.insert(node, 1);
        if let Some(deps) = edges.get(node) {
            for dep in deps {
                visit(dep, edges, state)?;
            }
        }
        state.insert(node, 2);
        Ok(())
    }
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    for node in edges.keys() {
        visit(node, edges, &mut state)?;
    }
    Ok(())
}

/// Strictly parses and validates a workflow template definition in the fixed
/// order: size, JSON, key sets, typed decode, schema, parameters, nodes,
/// per-node fields, dependencies, cycles, concurrency and budget.
pub fn parse_workflow_definition(text: &str) -> Result<WorkflowDefinition, ExtensionError> {
    if text.len() > MAX_WORKFLOW_DEFINITION_BYTES {
        return Err(rule("extension_workflow_size"));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| rule("extension_workflow_parse"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_workflow_parse"))?;
    check_keys(
        object,
        &TOP_LEVEL_KEYS,
        &[],
        "extension_workflow_unknown_key",
        "extension_workflow_missing_key",
    )?;
    let schema_version = object
        .get("schema_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let parameters_value = object
        .get("parameters")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let nodes_value = object
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let max_concurrency = object
        .get("max_concurrency")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    let budget_units = object
        .get("budget_units")
        .and_then(Value::as_u64)
        .ok_or_else(|| rule("extension_workflow_field"))?;
    if schema_version != u64::from(WORKFLOW_SCHEMA_VERSION) {
        return Err(rule("extension_workflow_schema"));
    }
    if parameters_value.len() > MAX_WORKFLOW_PARAMETERS {
        return Err(rule("extension_workflow_limit"));
    }
    let mut parameters: Vec<WorkflowParameter> = Vec::with_capacity(parameters_value.len());
    let mut by_name: BTreeSet<String> = BTreeSet::new();
    for value in parameters_value {
        let parameter = parse_parameter(value)?;
        if !by_name.insert(parameter.name.clone()) {
            return Err(rule("extension_workflow_parameter"));
        }
        parameters.push(parameter);
    }
    let parameter_map: BTreeMap<String, &WorkflowParameter> = parameters
        .iter()
        .map(|parameter| (parameter.name.clone(), parameter))
        .collect();
    if nodes_value.is_empty() || nodes_value.len() > MAX_WORKFLOW_NODES {
        return Err(rule("extension_workflow_limit"));
    }
    let mut nodes: Vec<WorkflowNode> = Vec::with_capacity(nodes_value.len());
    let mut node_ids: BTreeSet<String> = BTreeSet::new();
    for value in nodes_value {
        let node = parse_node(value, &parameter_map)?;
        if !node_ids.insert(node.id.clone()) {
            return Err(rule("extension_workflow_duplicate"));
        }
        nodes.push(node);
    }
    for node in &nodes {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for dep in &node.depends_on {
            if dep == &node.id || !node_ids.contains(dep) || !seen.insert(dep.as_str()) {
                return Err(rule("extension_workflow_dependency"));
            }
        }
    }
    let edges: BTreeMap<&str, Vec<&str>> = nodes
        .iter()
        .map(|node| {
            (
                node.id.as_str(),
                node.depends_on.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    detect_cycle(&edges)?;
    if max_concurrency == 0 || max_concurrency > u64::from(MAX_WORKFLOW_CONCURRENCY) {
        return Err(rule("extension_workflow_concurrency"));
    }
    if budget_units == 0 || budget_units > MAX_WORKFLOW_BUDGET_UNITS {
        return Err(rule("extension_workflow_budget"));
    }
    Ok(WorkflowDefinition {
        schema_version: u32::try_from(schema_version)
            .map_err(|_| rule("extension_workflow_field"))?,
        parameters,
        nodes,
        max_concurrency: u32::try_from(max_concurrency)
            .map_err(|_| rule("extension_workflow_concurrency"))?,
        budget_units,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedParameters {
    pub values: BTreeMap<String, Value>,
    pub canonical_json: String,
    pub digest: String,
}

/// Validates typed workflow parameter values against the declarations, fills
/// defaults and returns canonical sorted JSON plus its digest.
pub fn resolve_workflow_parameters(
    definition: &WorkflowDefinition,
    values_json: &str,
) -> Result<ResolvedParameters, ExtensionError> {
    if values_json.len() > MAX_WORKFLOW_PARAMETER_VALUES_BYTES {
        return Err(rule("extension_workflow_parameter"));
    }
    let value: Value =
        serde_json::from_str(values_json).map_err(|_| rule("extension_workflow_parameter"))?;
    let object = value
        .as_object()
        .ok_or_else(|| rule("extension_workflow_parameter"))?;
    let declared: BTreeMap<&str, &WorkflowParameter> = definition
        .parameters
        .iter()
        .map(|parameter| (parameter.name.as_str(), parameter))
        .collect();
    for key in object.keys() {
        if !declared.contains_key(key.as_str()) {
            return Err(rule("extension_workflow_parameter"));
        }
    }
    let mut values: BTreeMap<String, Value> = BTreeMap::new();
    for parameter in &definition.parameters {
        let provided = object.get(&parameter.name);
        let value = match (provided, &parameter.default) {
            (Some(value), _) => value.clone(),
            (None, Some(default)) => default.clone(),
            (None, None) if !parameter.required => continue,
            (None, None) => return Err(rule("extension_workflow_parameter")),
        };
        if !value_matches_parameter(parameter.kind, &value) || !value_in_bounds(parameter, &value) {
            return Err(rule("extension_workflow_parameter"));
        }
        values.insert(parameter.name.clone(), value);
    }
    let map: Map<String, Value> = values
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let canonical_json = canonical_json(&Value::Object(map));
    let digest = workflow_parameters_digest(&canonical_json);
    Ok(ResolvedParameters {
        values,
        canonical_json,
        digest,
    })
}

/// Evaluates a workflow condition against resolved parameters. A condition on
/// an absent optional parameter is false.
pub fn evaluate_condition(condition: &WorkflowCondition, values: &BTreeMap<String, Value>) -> bool {
    values
        .get(&condition.parameter)
        .is_some_and(|value| value == &condition.equals)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedNode {
    pub id: String,
    pub kind: WorkflowNodeKind,
    pub tool: Option<String>,
    pub operation: Option<String>,
    pub template: Option<String>,
    pub depends_on: Vec<String>,
    pub optional: bool,
    pub retries: u32,
    pub requires_approval: bool,
    pub checkpoint: bool,
    pub budget_units: u32,
    pub conditions: Vec<WorkflowCondition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedPlan {
    pub nodes: Vec<ExpandedNode>,
    pub max_concurrency: u32,
    pub budget_units: u64,
}

struct FrameResult {
    /// Expanded node indices of this frame's root nodes.
    roots: Vec<usize>,
    /// Expanded leaf node ids of this frame (nodes no sibling depends on).
    leaves: Vec<String>,
    /// Expanded leaf node indices matching `leaves`.
    leaf_indices: Vec<usize>,
}

struct PendingNode {
    index: usize,
    local_id: String,
    local_deps: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn expand_template(
    template: &WorkflowDefinition,
    prefix: &str,
    depth: u32,
    inherited_conditions: &[WorkflowCondition],
    inherited_optional: bool,
    visited: &mut Vec<String>,
    templates: &BTreeMap<String, WorkflowDefinition>,
    out: &mut Vec<ExpandedNode>,
) -> Result<FrameResult, ExtensionError> {
    let mut pending: Vec<PendingNode> = Vec::new();
    type LocalNode = (Vec<usize>, Vec<String>, Vec<usize>);
    let mut local: BTreeMap<String, LocalNode> = BTreeMap::new();
    // Deferred dependency attachment for child subworkflow root indices.
    let mut deferred: Vec<(Vec<usize>, Vec<String>)> = Vec::new();
    let mut roots_local: Vec<String> = Vec::new();

    for node in &template.nodes {
        let full_id = format!("{prefix}{}", node.id);
        if !is_expanded_node_id(&full_id) {
            return Err(rule("extension_workflow_limit"));
        }
        let mut conditions = inherited_conditions.to_vec();
        if let Some(condition) = &node.when {
            conditions.push(condition.clone());
        }
        match node.kind {
            WorkflowNodeKind::Tool | WorkflowNodeKind::Agent => {
                let index = out.len();
                out.push(ExpandedNode {
                    id: full_id.clone(),
                    kind: node.kind,
                    tool: node.tool.clone(),
                    operation: node.operation.clone(),
                    template: node.template.clone(),
                    depends_on: Vec::new(),
                    optional: inherited_optional || node.optional,
                    retries: node.retries,
                    requires_approval: node.requires_approval,
                    checkpoint: node.checkpoint,
                    budget_units: node.budget_units,
                    conditions,
                });
                pending.push(PendingNode {
                    index,
                    local_id: node.id.clone(),
                    local_deps: node.depends_on.clone(),
                });
                if node.depends_on.is_empty() {
                    roots_local.push(node.id.clone());
                }
                local.insert(node.id.clone(), (vec![index], vec![full_id], vec![index]));
            }
            WorkflowNodeKind::Subworkflow => {
                if depth >= MAX_WORKFLOW_SUBWORKFLOW_DEPTH {
                    return Err(rule("extension_workflow_depth"));
                }
                let Some(reference) = &node.workflow_template else {
                    return Err(rule("extension_workflow_subworkflow"));
                };
                if visited.contains(reference) {
                    return Err(rule("extension_workflow_subworkflow"));
                }
                let Some(child) = templates.get(reference) else {
                    return Err(rule("extension_workflow_subworkflow"));
                };
                visited.push(reference.clone());
                let child_prefix = format!("{prefix}{}/", node.id);
                let child_result = expand_template(
                    child,
                    &child_prefix,
                    depth + 1,
                    &conditions,
                    inherited_optional || node.optional,
                    visited,
                    templates,
                    out,
                )?;
                visited.pop();
                deferred.push((child_result.roots.clone(), node.depends_on.clone()));
                if node.depends_on.is_empty() {
                    roots_local.push(node.id.clone());
                }
                local.insert(
                    node.id.clone(),
                    (
                        child_result.roots,
                        child_result.leaves.clone(),
                        child_result.leaf_indices.clone(),
                    ),
                );
            }
        }
    }

    let leaf_lookup: BTreeMap<&str, &Vec<String>> = local
        .iter()
        .map(|(id, (_, leaves, _))| (id.as_str(), leaves))
        .collect();
    let mut depended: BTreeSet<&str> = BTreeSet::new();
    for node in &template.nodes {
        for dep in &node.depends_on {
            depended.insert(dep.as_str());
        }
    }
    for entry in &mut pending {
        let mut resolved: Vec<String> = Vec::new();
        for dep in &entry.local_deps {
            let Some(leaves) = leaf_lookup.get(dep.as_str()) else {
                return Err(rule("extension_workflow_dependency"));
            };
            resolved.extend(leaves.iter().cloned());
        }
        out[entry.index].depends_on = resolved;
        let _ = &entry.local_id;
    }
    for (root_indices, parent_deps) in &deferred {
        let mut resolved: Vec<String> = Vec::new();
        for dep in parent_deps {
            let Some(leaves) = leaf_lookup.get(dep.as_str()) else {
                return Err(rule("extension_workflow_dependency"));
            };
            resolved.extend(leaves.iter().cloned());
        }
        for index in root_indices {
            let mut deps = out[*index].depends_on.clone();
            for id in &resolved {
                if !deps.contains(id) {
                    deps.push(id.clone());
                }
            }
            out[*index].depends_on = deps;
        }
    }
    let mut roots: Vec<usize> = Vec::new();
    let mut leaves: Vec<String> = Vec::new();
    let mut leaf_indices: Vec<usize> = Vec::new();
    for node in &template.nodes {
        let Some((node_roots, node_leaves, node_leaf_indices)) = local.get(&node.id) else {
            return Err(rule("extension_workflow_dependency"));
        };
        if roots_local.contains(&node.id) {
            roots.extend(node_roots.iter().copied());
        }
        if !depended.contains(node.id.as_str()) {
            leaves.extend(node_leaves.iter().cloned());
            leaf_indices.extend(node_leaf_indices.iter().copied());
        }
    }
    roots.sort_unstable();
    roots.dedup();
    Ok(FrameResult {
        roots,
        leaves,
        leaf_indices,
    })
}

/// Expands a workflow template into a bounded flat plan, flattening
/// `subworkflow` nodes with `parent/child` ids up to depth 2 (the referenced
/// template must exist in `templates`). No cycles, no more than 16 nodes.
pub fn expand_workflow_plan(
    definition: &WorkflowDefinition,
    templates: &BTreeMap<String, WorkflowDefinition>,
) -> Result<ExpandedPlan, ExtensionError> {
    let mut out: Vec<ExpandedNode> = Vec::new();
    let mut visited: Vec<String> = Vec::new();
    expand_template(
        definition,
        "",
        1,
        &[],
        false,
        &mut visited,
        templates,
        &mut out,
    )?;
    if out.is_empty() || out.len() > MAX_WORKFLOW_NODES {
        return Err(rule("extension_workflow_limit"));
    }
    let ids: BTreeSet<&str> = out.iter().map(|node| node.id.as_str()).collect();
    if ids.len() != out.len() {
        return Err(rule("extension_workflow_limit"));
    }
    for node in &out {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for dep in &node.depends_on {
            if dep == &node.id || !ids.contains(dep.as_str()) || !seen.insert(dep.as_str()) {
                return Err(rule("extension_workflow_dependency"));
            }
        }
    }
    let edges: BTreeMap<&str, Vec<&str>> = out
        .iter()
        .map(|node| {
            (
                node.id.as_str(),
                node.depends_on.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    detect_cycle(&edges)?;
    Ok(ExpandedPlan {
        nodes: out,
        max_concurrency: definition.max_concurrency,
        budget_units: definition.budget_units,
    })
}

pub const WORKFLOW_NODE_STATES: [&str; 13] = [
    "pending",
    "dispatched",
    "waiting_approval",
    "pending_retry",
    "completed",
    "failed",
    "failed_optional",
    "denied",
    "cancelled",
    "skipped_dependency_failed",
    "skipped_budget",
    "skipped_cancelled",
    "skipped_condition",
];

pub fn is_terminal_node_state(state: &str) -> bool {
    matches!(
        state,
        "completed"
            | "failed"
            | "failed_optional"
            | "denied"
            | "cancelled"
            | "skipped_dependency_failed"
            | "skipped_budget"
            | "skipped_cancelled"
            | "skipped_condition"
    )
}

/// A dependency is satisfied by a completed node, an optional failure or a
/// skipped condition.
pub fn node_satisfies_dependency(state: &str) -> bool {
    matches!(state, "completed" | "failed_optional" | "skipped_condition")
}

/// A required dependency failure blocks dependents.
pub fn node_blocks_dependency(state: &str) -> bool {
    matches!(
        state,
        "failed" | "denied" | "cancelled" | "skipped_dependency_failed" | "skipped_budget"
    )
}

/// Terminal run states for the declarative workflow run record.
pub fn is_terminal_run_state(state: &str) -> bool {
    matches!(
        state,
        "completed" | "failed" | "cancelled" | "budget_exhausted"
    )
}

pub const WORKFLOW_RUN_STATES: [&str; 7] = [
    "pending",
    "running",
    "waiting_approval",
    "completed",
    "failed",
    "cancelled",
    "budget_exhausted",
];

/// Outcome precedence: `failed` > `cancelled` > `budget_exhausted` >
/// `completed`. Assumes every node is in a terminal state.
pub fn workflow_outcome(states: &[String]) -> &'static str {
    if states.iter().any(|state| {
        matches!(
            state.as_str(),
            "failed" | "denied" | "skipped_dependency_failed"
        )
    }) {
        return "failed";
    }
    if states
        .iter()
        .any(|state| matches!(state.as_str(), "cancelled" | "skipped_cancelled"))
    {
        return "cancelled";
    }
    if states.iter().any(|state| state == "skipped_budget") {
        return "budget_exhausted";
    }
    "completed"
}

pub const ATTEMPT_OUTCOMES: [&str; 5] = ["completed", "failed", "denied", "cancelled", "timed_out"];

/// Validates a node attempt completion outcome. `completed` requires a
/// 64-character lowercase hex evidence digest; other outcomes may omit it.
pub fn validate_attempt_outcome(
    outcome: &str,
    reason: &str,
    evidence_digest: &str,
) -> Result<(), ExtensionError> {
    if !ATTEMPT_OUTCOMES.contains(&outcome) {
        return Err(rule("extension_workflow_outcome"));
    }
    if !is_name_token(reason) {
        return Err(rule("extension_workflow_outcome"));
    }
    let digest_ok = evidence_digest.is_empty()
        || (evidence_digest.len() == 64
            && evidence_digest
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    if !digest_ok || (outcome == "completed" && evidence_digest.is_empty()) {
        return Err(rule("extension_workflow_evidence"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_parameter_digest_tag_keeps_the_legacy_synapbench_prefix() {
        // The digest tag is persisted input; renaming it would change every
        // pre-rename workflow-parameter digest.
        assert_eq!(
            WORKFLOW_PARAMETER_DIGEST_TAG,
            "synapbench-extension-workflow-parameters-v1"
        );
    }
}
