//! WP04/WP05 handoff fixture: a trusted typed workflow DAG is validated,
//! dispatched through WP02 policy and supervised sandboxed workers with
//! bounded concurrency, and reported with deterministic failure, evidence and
//! conflict semantics. No persistence, scheduler, retry or recovery is claimed.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread::ScopedJoinHandle;

use serde::Serialize;
use serde_json::Value;
use synapbench_core::clock::Clock;
use synapbench_security::policy::{Decision, PolicyEngine, PolicyRequest, Profile, RiskTier};

use crate::{
    ProcessSpec, WorkerOutcome, WorkerProcessRun, deadline_expired, policy_denial_reason,
    run_process_worker,
};

pub const HANDOVER_CONTRACT_VERSION: u32 = 1;
pub const MAX_WORKFLOW_NODES: usize = 16;
pub const MAX_DELEGATION_DEPTH: u32 = 8;
pub const MAX_CONCURRENCY_LIMIT: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowError {
    EmptyWorkflow,
    TooManyNodes,
    InvalidLimits,
    InvalidNodeId(String),
    InvalidNodeField {
        node: String,
        field: &'static str,
    },
    DuplicateNode(String),
    UnknownDependency {
        node: String,
        dependency: String,
    },
    Cycle,
    DepthExceeded {
        node: String,
        depth: u32,
        max_depth: u32,
    },
    DepthDecreased {
        node: String,
        dependency: String,
    },
    ConcurrencyOutOfRange {
        max_concurrency: usize,
    },
    InvalidBudget(String),
}

impl WorkflowError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::EmptyWorkflow => "empty_workflow",
            Self::TooManyNodes => "too_many_nodes",
            Self::InvalidLimits => "invalid_limits",
            Self::InvalidNodeId(_) => "invalid_node_id",
            Self::InvalidNodeField { .. } => "invalid_node_field",
            Self::DuplicateNode(_) => "duplicate_node",
            Self::UnknownDependency { .. } => "unknown_dependency",
            Self::Cycle => "cycle",
            Self::DepthExceeded { .. } => "depth_exceeded",
            Self::DepthDecreased { .. } => "depth_decreased",
            Self::ConcurrencyOutOfRange { .. } => "concurrency_out_of_range",
            Self::InvalidBudget(_) => "invalid_budget",
        }
    }
}

impl std::fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.code())
    }
}

impl std::error::Error for WorkflowError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeOutcome {
    Completed,
    FailedOptional,
    Failed,
    Cancelled,
    SkippedDependencyFailed,
    SkippedAfterFailure,
    SkippedBudget,
    SkippedCancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowOutcome {
    Completed,
    Failed,
    Cancelled,
    BudgetExhausted,
    ConflictReviewRequired,
}

/// One typed workflow node supplied by a trusted caller. Model or tool text
/// never constructs nodes, limits, dependencies or worker paths.
pub struct WorkflowNode {
    pub id: String,
    pub tool: String,
    pub operation: String,
    pub target_project: String,
    pub risk: RiskTier,
    pub expected_action: &'static str,
    pub dependencies: Vec<String>,
    pub optional: bool,
    pub depth: u32,
    pub budget_units: u32,
    /// Canonical target of a mutating node; two completed nodes with the same
    /// target form a conflict group that is retained for review, never merged.
    pub write_target: Option<String>,
    pub job: ProcessSpec,
}

pub struct WorkflowLimits {
    pub max_nodes: usize,
    pub max_depth: u32,
    pub max_concurrency: usize,
    pub budget_units: u32,
}

pub struct WorkflowConfig<'a> {
    pub workflow_id: String,
    pub profile: Profile,
    pub project: String,
    pub isolation_required: bool,
    pub isolation_satisfied: bool,
    pub deadline: Option<i64>,
    pub clock: Option<&'a dyn Clock>,
}

#[derive(Debug, Serialize)]
pub struct NodeReport {
    pub id: String,
    pub tool: String,
    pub operation: String,
    pub optional: bool,
    pub depth: u32,
    pub dependencies: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_target: Option<String>,
    pub dispatched: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_stopped: Option<bool>,
    pub outcome: NodeOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub denial_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ConflictGroup {
    pub write_target: String,
    pub candidates: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct WorkflowReport {
    pub contract_version: u32,
    pub workflow_id: String,
    pub outcome: WorkflowOutcome,
    pub events: Vec<&'static str>,
    pub nodes: Vec<NodeReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<ConflictGroup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    pub budget_spent: u32,
    pub peak_in_flight: usize,
}

struct NodeMeta {
    id: String,
    tool: String,
    operation: String,
    target_project: String,
    risk: RiskTier,
    expected_action: &'static str,
    dependencies: Vec<String>,
    optional: bool,
    depth: u32,
    budget_units: u32,
    write_target: Option<String>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

fn valid_label(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_:-.".contains(&byte))
}

fn valid_write_target(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 160
        && !value.starts_with('/')
        && value.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        })
}

/// Structural validation before any worker can be spawned.
pub fn validate_workflow(
    nodes: &[WorkflowNode],
    limits: &WorkflowLimits,
) -> Result<(), WorkflowError> {
    if limits.max_nodes == 0
        || limits.max_nodes > MAX_WORKFLOW_NODES
        || limits.max_depth > MAX_DELEGATION_DEPTH
        || limits.budget_units == 0
    {
        return Err(WorkflowError::InvalidLimits);
    }
    if limits.max_concurrency == 0 || limits.max_concurrency > MAX_CONCURRENCY_LIMIT {
        return Err(WorkflowError::ConcurrencyOutOfRange {
            max_concurrency: limits.max_concurrency,
        });
    }
    if nodes.is_empty() {
        return Err(WorkflowError::EmptyWorkflow);
    }
    if nodes.len() > limits.max_nodes {
        return Err(WorkflowError::TooManyNodes);
    }
    let mut by_id: BTreeMap<&str, &WorkflowNode> = BTreeMap::new();
    for node in nodes {
        if !valid_id(&node.id) {
            return Err(WorkflowError::InvalidNodeId(node.id.clone()));
        }
        if by_id.insert(node.id.as_str(), node).is_some() {
            return Err(WorkflowError::DuplicateNode(node.id.clone()));
        }
        if node.budget_units == 0 {
            return Err(WorkflowError::InvalidBudget(node.id.clone()));
        }
        if node.depth > limits.max_depth {
            return Err(WorkflowError::DepthExceeded {
                node: node.id.clone(),
                depth: node.depth,
                max_depth: limits.max_depth,
            });
        }
        for (field, valid) in [
            ("tool", valid_label(&node.tool, 64)),
            ("operation", valid_label(&node.operation, 64)),
            ("expected_action", valid_label(node.expected_action, 64)),
            ("target_project", valid_id(&node.target_project)),
        ] {
            if !valid {
                return Err(WorkflowError::InvalidNodeField {
                    node: node.id.clone(),
                    field,
                });
            }
        }
        if node.dependencies.len() > limits.max_nodes {
            return Err(WorkflowError::InvalidNodeField {
                node: node.id.clone(),
                field: "dependencies",
            });
        }
        if let Some(target) = &node.write_target
            && !valid_write_target(target)
        {
            return Err(WorkflowError::InvalidNodeField {
                node: node.id.clone(),
                field: "write_target",
            });
        }
    }
    for node in nodes {
        for dependency in &node.dependencies {
            if !by_id.contains_key(dependency.as_str()) {
                return Err(WorkflowError::UnknownDependency {
                    node: node.id.clone(),
                    dependency: dependency.clone(),
                });
            }
        }
    }
    // Kahn cycle check over all dependency edges.
    let mut indegree: Vec<usize> = nodes.iter().map(|node| node.dependencies.len()).collect();
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let index_of: BTreeMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id.as_str(), index))
        .collect();
    for (index, node) in nodes.iter().enumerate() {
        for dependency in &node.dependencies {
            if let Some(&dep_index) = index_of.get(dependency.as_str()) {
                dependents[dep_index].push(index);
            }
        }
    }
    let mut queue: Vec<usize> = indegree
        .iter()
        .enumerate()
        .filter_map(|(index, &degree)| (degree == 0).then_some(index))
        .collect();
    let mut visited = 0usize;
    while let Some(index) = queue.pop() {
        visited += 1;
        for &dependent in &dependents[index] {
            indegree[dependent] -= 1;
            if indegree[dependent] == 0 {
                queue.push(dependent);
            }
        }
    }
    if visited != nodes.len() {
        return Err(WorkflowError::Cycle);
    }
    for node in nodes {
        for dependency in &node.dependencies {
            let Some(dep) = by_id.get(dependency.as_str()) else {
                continue;
            };
            if dep.depth > node.depth {
                return Err(WorkflowError::DepthDecreased {
                    node: node.id.clone(),
                    dependency: dependency.clone(),
                });
            }
        }
    }
    Ok(())
}

fn skipped_report(meta: &NodeMeta, outcome: NodeOutcome) -> NodeReport {
    NodeReport {
        id: meta.id.clone(),
        tool: meta.tool.clone(),
        operation: meta.operation.clone(),
        optional: meta.optional,
        depth: meta.depth,
        dependencies: meta.dependencies.clone(),
        write_target: meta.write_target.clone(),
        dispatched: false,
        worker_started: None,
        worker_stopped: None,
        outcome,
        action: None,
        evidence: None,
        denial_reason: None,
        failure_reason: None,
    }
}

fn failure_report(
    meta: &NodeMeta,
    failure_reason: &str,
    denial_reason: Option<&str>,
) -> NodeReport {
    NodeReport {
        id: meta.id.clone(),
        tool: meta.tool.clone(),
        operation: meta.operation.clone(),
        optional: meta.optional,
        depth: meta.depth,
        dependencies: meta.dependencies.clone(),
        write_target: meta.write_target.clone(),
        dispatched: false,
        worker_started: None,
        worker_stopped: None,
        outcome: if meta.optional {
            NodeOutcome::FailedOptional
        } else {
            NodeOutcome::Failed
        },
        action: None,
        evidence: None,
        denial_reason: denial_reason.map(str::to_string),
        failure_reason: (!failure_reason.is_empty()).then(|| failure_reason.to_string()),
    }
}

fn validate_evidence(bytes: Option<&[u8]>, expected_action: &str) -> Option<Value> {
    let value: Value = serde_json::from_slice(bytes?).ok()?;
    let object = value.as_object()?;
    (object.get("ok").and_then(Value::as_bool) == Some(true)
        && object.get("action").and_then(Value::as_str) == Some(expected_action))
    .then_some(value)
}

fn failed_run_report(meta: &NodeMeta, run: &WorkerProcessRun, reason: &str) -> NodeReport {
    NodeReport {
        id: meta.id.clone(),
        tool: meta.tool.clone(),
        operation: meta.operation.clone(),
        optional: meta.optional,
        depth: meta.depth,
        dependencies: meta.dependencies.clone(),
        write_target: meta.write_target.clone(),
        dispatched: true,
        worker_started: Some(run.worker_started),
        worker_stopped: Some(run.worker_stopped),
        outcome: if meta.optional {
            NodeOutcome::FailedOptional
        } else {
            NodeOutcome::Failed
        },
        action: None,
        evidence: None,
        denial_reason: None,
        failure_reason: Some(reason.to_string()),
    }
}

fn process_run(meta: &NodeMeta, run: WorkerProcessRun) -> NodeReport {
    match run.outcome {
        WorkerOutcome::Ready => {
            if let Some(evidence) = validate_evidence(run.bytes.as_deref(), meta.expected_action) {
                NodeReport {
                    id: meta.id.clone(),
                    tool: meta.tool.clone(),
                    operation: meta.operation.clone(),
                    optional: meta.optional,
                    depth: meta.depth,
                    dependencies: meta.dependencies.clone(),
                    write_target: meta.write_target.clone(),
                    dispatched: true,
                    worker_started: Some(run.worker_started),
                    worker_stopped: Some(run.worker_stopped),
                    outcome: NodeOutcome::Completed,
                    action: Some(meta.expected_action.to_string()),
                    evidence: Some(evidence),
                    denial_reason: None,
                    failure_reason: None,
                }
            } else {
                failed_run_report(meta, &run, "missing_evidence")
            }
        }
        WorkerOutcome::TimedOut => failed_run_report(meta, &run, "tool_timeout"),
        WorkerOutcome::Unavailable => failed_run_report(meta, &run, "worker_unavailable"),
        WorkerOutcome::Cancelled => NodeReport {
            id: meta.id.clone(),
            tool: meta.tool.clone(),
            operation: meta.operation.clone(),
            optional: meta.optional,
            depth: meta.depth,
            dependencies: meta.dependencies.clone(),
            write_target: meta.write_target.clone(),
            dispatched: true,
            worker_started: Some(run.worker_started),
            worker_stopped: Some(run.worker_stopped),
            outcome: NodeOutcome::Cancelled,
            action: None,
            evidence: None,
            denial_reason: None,
            failure_reason: None,
        },
    }
}

/// Dispatch a validated workflow. Validation failures spawn no worker and
/// return `Err`; execution outcomes are always returned in the report.
pub fn run_workflow(
    nodes: Vec<WorkflowNode>,
    policy: &PolicyEngine,
    limits: &WorkflowLimits,
    config: &WorkflowConfig<'_>,
    cancelled: &(impl Fn() -> bool + Sync),
) -> Result<WorkflowReport, WorkflowError> {
    validate_workflow(&nodes, limits)?;
    let count = nodes.len();
    let mut metas: Vec<NodeMeta> = Vec::with_capacity(count);
    let mut jobs: Vec<Option<ProcessSpec>> = Vec::with_capacity(count);
    let mut index_by_id: BTreeMap<String, usize> = BTreeMap::new();
    for (index, node) in nodes.into_iter().enumerate() {
        index_by_id.insert(node.id.clone(), index);
        metas.push(NodeMeta {
            id: node.id,
            tool: node.tool,
            operation: node.operation,
            target_project: node.target_project,
            risk: node.risk,
            expected_action: node.expected_action,
            dependencies: node.dependencies,
            optional: node.optional,
            depth: node.depth,
            budget_units: node.budget_units,
            write_target: node.write_target,
        });
        jobs.push(Some(node.job));
    }
    let dep_indices: Vec<Vec<usize>> = metas
        .iter()
        .map(|meta| {
            meta.dependencies
                .iter()
                .map(|dependency| index_by_id[dependency])
                .collect()
        })
        .collect();

    let mut reports: Vec<Option<NodeReport>> = (0..count).map(|_| None).collect();
    let mut started: Vec<bool> = vec![false; count];
    let mut spent: u32 = 0;
    let mut peak_in_flight = 0usize;
    let mut required_failure = false;
    let (tx, rx) = std::sync::mpsc::channel::<(usize, WorkerProcessRun)>();

    std::thread::scope(|scope| {
        let mut in_flight: BTreeMap<usize, ScopedJoinHandle<'_, ()>> = BTreeMap::new();
        loop {
            let mut progressed = false;
            for index in 0..count {
                if reports[index].is_some() || in_flight.contains_key(&index) || started[index] {
                    continue;
                }
                let mut deps_terminal = true;
                let mut dep_failed = false;
                for &dependency in &dep_indices[index] {
                    match &reports[dependency] {
                        None => deps_terminal = false,
                        Some(report) => {
                            if !matches!(
                                report.outcome,
                                NodeOutcome::Completed | NodeOutcome::FailedOptional
                            ) {
                                dep_failed = true;
                            }
                        }
                    }
                }
                if !deps_terminal {
                    continue;
                }
                if dep_failed {
                    reports[index] = Some(skipped_report(
                        &metas[index],
                        NodeOutcome::SkippedDependencyFailed,
                    ));
                    started[index] = true;
                    progressed = true;
                    continue;
                }
                if cancelled() {
                    reports[index] =
                        Some(skipped_report(&metas[index], NodeOutcome::SkippedCancelled));
                    started[index] = true;
                    progressed = true;
                    continue;
                }
                if required_failure {
                    reports[index] = Some(skipped_report(
                        &metas[index],
                        NodeOutcome::SkippedAfterFailure,
                    ));
                    started[index] = true;
                    progressed = true;
                    continue;
                }
                if deadline_expired(config.deadline, config.clock) {
                    if !metas[index].optional {
                        required_failure = true;
                    }
                    reports[index] = Some(failure_report(&metas[index], "deadline_expired", None));
                    started[index] = true;
                    progressed = true;
                    continue;
                }
                if spent.saturating_add(metas[index].budget_units) > limits.budget_units {
                    reports[index] =
                        Some(skipped_report(&metas[index], NodeOutcome::SkippedBudget));
                    started[index] = true;
                    progressed = true;
                    continue;
                }
                let decision = policy.evaluate(&PolicyRequest {
                    profile: config.profile,
                    risk: metas[index].risk,
                    operation: metas[index].operation.clone(),
                    caller_project: config.project.clone(),
                    target_project: metas[index].target_project.clone(),
                    isolation_required: config.isolation_required,
                    isolation_satisfied: config.isolation_satisfied,
                    budget_exhausted: false,
                    untrusted_context: None,
                });
                match decision {
                    Decision::Allow { .. } => {}
                    Decision::Deny { reason } => {
                        if !metas[index].optional {
                            required_failure = true;
                        }
                        reports[index] = Some(failure_report(
                            &metas[index],
                            "",
                            Some(policy_denial_reason(&reason)),
                        ));
                        started[index] = true;
                        progressed = true;
                        continue;
                    }
                    Decision::Ask { .. } => {
                        if !metas[index].optional {
                            required_failure = true;
                        }
                        reports[index] =
                            Some(failure_report(&metas[index], "", Some("approval_required")));
                        started[index] = true;
                        progressed = true;
                        continue;
                    }
                }
                if in_flight.len() >= limits.max_concurrency {
                    continue;
                }
                let Some(job) = jobs[index].take() else {
                    reports[index] =
                        Some(failure_report(&metas[index], "worker_unavailable", None));
                    started[index] = true;
                    progressed = true;
                    continue;
                };
                let sender = tx.clone();
                let clock = config.clock;
                let deadline = config.deadline;
                spent += metas[index].budget_units;
                started[index] = true;
                progressed = true;
                let handle = scope.spawn(move || {
                    let run = catch_unwind(AssertUnwindSafe(|| {
                        run_process_worker(deadline, clock, cancelled, job)
                    }))
                    .unwrap_or(WorkerProcessRun {
                        outcome: WorkerOutcome::Unavailable,
                        bytes: None,
                        worker_started: false,
                        worker_stopped: false,
                    });
                    let _ = sender.send((index, run));
                });
                in_flight.insert(index, handle);
            }
            peak_in_flight = peak_in_flight.max(in_flight.len());
            if in_flight.is_empty() {
                if reports.iter().all(Option::is_some) || !progressed {
                    break;
                }
                continue;
            }
            let Ok((index, run)) = rx.recv() else {
                break;
            };
            if let Some(handle) = in_flight.remove(&index) {
                let _ = handle.join();
            }
            let report = process_run(&metas[index], run);
            if report.outcome == NodeOutcome::Failed {
                required_failure = true;
            }
            reports[index] = Some(report);
        }
    });

    let final_reports: Vec<NodeReport> = reports
        .into_iter()
        .map(|report| report.expect("validated workflow terminates with every node reported"))
        .collect();

    let conflicts = conflict_groups(&metas, &final_reports);
    let any_failed = final_reports
        .iter()
        .any(|report| report.outcome == NodeOutcome::Failed);
    let any_cancelled = final_reports.iter().any(|report| {
        matches!(
            report.outcome,
            NodeOutcome::Cancelled | NodeOutcome::SkippedCancelled
        )
    });
    let any_budget = final_reports
        .iter()
        .any(|report| report.outcome == NodeOutcome::SkippedBudget);
    let outcome = if any_failed {
        WorkflowOutcome::Failed
    } else if any_cancelled {
        WorkflowOutcome::Cancelled
    } else if any_budget {
        WorkflowOutcome::BudgetExhausted
    } else if !conflicts.is_empty() {
        WorkflowOutcome::ConflictReviewRequired
    } else {
        WorkflowOutcome::Completed
    };
    let failure_reason = if any_failed {
        final_reports
            .iter()
            .find(|report| report.outcome == NodeOutcome::Failed)
            .and_then(|report| {
                report
                    .failure_reason
                    .clone()
                    .or_else(|| report.denial_reason.clone())
            })
    } else {
        None
    };

    let mut events: Vec<&'static str> = vec!["workflow_validated"];
    for report in &final_reports {
        if report.dispatched && report.worker_started == Some(true) {
            events.push("node_dispatched");
        }
        match report.outcome {
            NodeOutcome::Completed => events.push("node_completed"),
            NodeOutcome::FailedOptional => events.push(if report.denial_reason.is_some() {
                "node_denied"
            } else {
                "node_failed_optional"
            }),
            NodeOutcome::Failed => events.push(if report.denial_reason.is_some() {
                "node_denied"
            } else {
                "node_failed"
            }),
            NodeOutcome::Cancelled => events.push("node_cancelled"),
            NodeOutcome::SkippedDependencyFailed
            | NodeOutcome::SkippedAfterFailure
            | NodeOutcome::SkippedBudget
            | NodeOutcome::SkippedCancelled => events.push("node_skipped"),
        }
    }
    if !conflicts.is_empty() && outcome != WorkflowOutcome::ConflictReviewRequired {
        events.push("conflict_review_required");
    }
    events.push(match outcome {
        WorkflowOutcome::Completed => "completed",
        WorkflowOutcome::Failed => "failed",
        WorkflowOutcome::Cancelled => "cancelled",
        WorkflowOutcome::BudgetExhausted => "budget_exhausted",
        WorkflowOutcome::ConflictReviewRequired => "conflict_review_required",
    });

    Ok(WorkflowReport {
        contract_version: HANDOVER_CONTRACT_VERSION,
        workflow_id: config.workflow_id.clone(),
        outcome,
        events,
        nodes: final_reports,
        conflicts,
        failure_reason,
        budget_spent: spent,
        peak_in_flight,
    })
}

fn conflict_groups(metas: &[NodeMeta], reports: &[NodeReport]) -> Vec<ConflictGroup> {
    let mut groups: Vec<ConflictGroup> = Vec::new();
    for (index, meta) in metas.iter().enumerate() {
        let Some(target) = &meta.write_target else {
            continue;
        };
        let Some(group) = groups
            .iter_mut()
            .find(|group| &group.write_target == target)
        else {
            let candidates: Vec<String> = metas
                .iter()
                .enumerate()
                .filter(|(other_index, other)| {
                    other.write_target.as_deref() == Some(target.as_str())
                        && reports[*other_index].outcome == NodeOutcome::Completed
                })
                .map(|(_, other)| other.id.clone())
                .collect();
            if candidates.len() >= 2 {
                groups.push(ConflictGroup {
                    write_target: target.clone(),
                    candidates,
                });
            }
            continue;
        };
        if !group.candidates.contains(&meta.id) && reports[index].outcome == NodeOutcome::Completed
        {
            group.candidates.push(meta.id.clone());
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn node(id: &str, dependencies: &[&str]) -> WorkflowNode {
        WorkflowNode {
            id: id.into(),
            tool: "read_file".into(),
            operation: "read_file".into(),
            target_project: "project-a".into(),
            risk: RiskTier::R0Observe,
            expected_action: "read_file",
            dependencies: dependencies.iter().map(|dep| dep.to_string()).collect(),
            optional: false,
            depth: 0,
            budget_units: 1,
            write_target: None,
            job: ProcessSpec {
                program: PathBuf::from("/nonexistent"),
                args: Vec::new(),
                current_dir: None,
                on_spawned: None,
                on_started: None,
            },
        }
    }

    fn limits() -> WorkflowLimits {
        WorkflowLimits {
            max_nodes: 8,
            max_depth: 2,
            max_concurrency: 2,
            budget_units: 10,
        }
    }

    #[test]
    fn valid_dag_passes_and_cycles_are_rejected() {
        let valid = vec![node("a", &[]), node("b", &["a"]), node("j", &["a", "b"])];
        assert_eq!(validate_workflow(&valid, &limits()), Ok(()));

        let cycle = vec![node("a", &["b"]), node("b", &["a"])];
        assert_eq!(
            validate_workflow(&cycle, &limits()),
            Err(WorkflowError::Cycle)
        );

        let self_cycle = vec![node("a", &["a"])];
        assert_eq!(
            validate_workflow(&self_cycle, &limits()),
            Err(WorkflowError::Cycle)
        );

        let longer = vec![node("a", &["c"]), node("b", &["a"]), node("c", &["b"])];
        assert_eq!(
            validate_workflow(&longer, &limits()),
            Err(WorkflowError::Cycle)
        );

        let mut depth_cycle = vec![node("a", &["b"]), node("b", &["a"])];
        depth_cycle[0].depth = 0;
        depth_cycle[1].depth = 1;
        assert_eq!(
            validate_workflow(&depth_cycle, &limits()),
            Err(WorkflowError::Cycle),
            "cycles are reported as cycle before depth checks"
        );
    }

    #[test]
    fn node_text_fields_are_bounded_and_validated() {
        let mut empty_action = vec![node("a", &[])];
        empty_action[0].expected_action = "";
        assert!(matches!(
            validate_workflow(&empty_action, &limits()),
            Err(WorkflowError::InvalidNodeField {
                field: "expected_action",
                ..
            })
        ));
        let mut bad_operation = vec![node("a", &[])];
        bad_operation[0].operation = "bad op".into();
        assert!(matches!(
            validate_workflow(&bad_operation, &limits()),
            Err(WorkflowError::InvalidNodeField {
                field: "operation",
                ..
            })
        ));
        let mut empty_project = vec![node("a", &[])];
        empty_project[0].target_project = String::new();
        assert!(matches!(
            validate_workflow(&empty_project, &limits()),
            Err(WorkflowError::InvalidNodeField {
                field: "target_project",
                ..
            })
        ));
        let mut escape_target = vec![node("a", &[])];
        escape_target[0].write_target = Some("../escape".into());
        assert!(matches!(
            validate_workflow(&escape_target, &limits()),
            Err(WorkflowError::InvalidNodeField {
                field: "write_target",
                ..
            })
        ));
        let mut valid_target = vec![node("a", &[])];
        valid_target[0].write_target = Some("src/lib.rs".into());
        assert_eq!(validate_workflow(&valid_target, &limits()), Ok(()));
    }

    #[test]
    fn empty_duplicate_and_unknown_dependencies_are_rejected() {
        assert_eq!(
            validate_workflow(&[], &limits()),
            Err(WorkflowError::EmptyWorkflow)
        );
        let duplicate = vec![node("a", &[]), node("a", &[])];
        assert_eq!(
            validate_workflow(&duplicate, &limits()),
            Err(WorkflowError::DuplicateNode("a".into()))
        );
        let unknown = vec![node("a", &["missing"])];
        assert_eq!(
            validate_workflow(&unknown, &limits()),
            Err(WorkflowError::UnknownDependency {
                node: "a".into(),
                dependency: "missing".into()
            })
        );
        let mut bad_id = vec![node("bad id", &[])];
        assert_eq!(
            validate_workflow(&bad_id, &limits()),
            Err(WorkflowError::InvalidNodeId("bad id".into()))
        );
        bad_id[0].id = "ok".into();
        bad_id[0].budget_units = 0;
        assert_eq!(
            validate_workflow(&bad_id, &limits()),
            Err(WorkflowError::InvalidBudget("ok".into()))
        );
    }

    #[test]
    fn delegation_depth_is_bounded_and_never_decreases() {
        let mut deep = vec![node("a", &[])];
        deep[0].depth = 3;
        assert_eq!(
            validate_workflow(&deep, &limits()),
            Err(WorkflowError::DepthExceeded {
                node: "a".into(),
                depth: 3,
                max_depth: 2
            })
        );
        let mut decreased = vec![node("a", &[]), node("b", &["a"])];
        decreased[0].depth = 1;
        decreased[1].depth = 0;
        assert_eq!(
            validate_workflow(&decreased, &limits()),
            Err(WorkflowError::DepthDecreased {
                node: "b".into(),
                dependency: "a".into()
            })
        );
        let mut valid_depth = vec![node("a", &[]), node("b", &["a"])];
        valid_depth[0].depth = 1;
        valid_depth[1].depth = 2;
        assert_eq!(validate_workflow(&valid_depth, &limits()), Ok(()));
    }

    #[test]
    fn limits_and_concurrency_ranges_are_validated() {
        let nodes = vec![node("a", &[])];
        let mut bad = limits();
        bad.max_concurrency = 0;
        assert_eq!(
            validate_workflow(&nodes, &bad),
            Err(WorkflowError::ConcurrencyOutOfRange { max_concurrency: 0 })
        );
        bad.max_concurrency = 5;
        assert_eq!(
            validate_workflow(&nodes, &bad),
            Err(WorkflowError::ConcurrencyOutOfRange { max_concurrency: 5 })
        );
        let mut bad = limits();
        bad.max_nodes = 17;
        assert_eq!(
            validate_workflow(&nodes, &bad),
            Err(WorkflowError::InvalidLimits)
        );
        bad.max_nodes = 1;
        bad.max_depth = 9;
        assert_eq!(
            validate_workflow(&nodes, &bad),
            Err(WorkflowError::InvalidLimits)
        );
        let mut bad = limits();
        bad.budget_units = 0;
        assert_eq!(
            validate_workflow(&nodes, &bad),
            Err(WorkflowError::InvalidLimits)
        );
        let many: Vec<WorkflowNode> = (0..9).map(|i| node(&format!("n{i}"), &[])).collect();
        assert_eq!(
            validate_workflow(&many, &limits()),
            Err(WorkflowError::TooManyNodes)
        );
    }
}
