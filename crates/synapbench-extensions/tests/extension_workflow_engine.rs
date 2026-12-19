//! Pure-crate acceptance tests for declarative hook definitions, agent
//! templates and workflow templates (validation order, labels, evaluation,
//! parameter resolution, bounded subworkflow expansion and state helpers).

use std::collections::BTreeMap;

use serde_json::{Value, json};
use synapbench_extensions::{
    HookActionKind, HookEventKind, HookFailureMode, HookMode, HookOutcome, ParameterKind,
    WorkflowCondition, aggregate_hook_decision, evaluate_condition, evaluate_hook,
    expand_workflow_plan, instantiate_descriptor, matches_hook_event, order_hooks,
    parse_agent_template, parse_hook_definition, parse_manifest, parse_manifest_value,
    parse_workflow_definition, resolve_workflow_parameters, validate_attempt_outcome,
    workflow_outcome,
};

fn manifest(value: Value) -> synapbench_extensions::Manifest {
    parse_manifest_value(&value).unwrap()
}

fn hook_manifest() -> synapbench_extensions::Manifest {
    manifest(json!({
        "schema_version": 1, "id": "alpha-hook", "type": "hook", "version": "0.1.0",
        "name": "Alpha hook", "description": "Hook fixture", "license": "Apache-2.0",
        "origin": "archive",
        "compatibility": {"min_extension_contract": 1, "platforms": ["any"]},
        "dependencies": [],
        "entry_points": [{"kind": "hook", "path": "hook.json"}],
        "tools": ["alpha_tool"], "permissions": [], "credentials": [],
        "resource_limits": {"max_context_tokens": 2000, "max_runtime_seconds": 30, "max_memory_mb": 64},
        "config_keys": [], "persistence": "none",
        "activation": {"languages": [], "phases": [], "roles": []}
    }))
}

fn template_manifest() -> synapbench_extensions::Manifest {
    manifest(json!({
        "schema_version": 1, "id": "alpha-template", "type": "agent_template", "version": "1.0.0",
        "name": "Alpha template", "description": "Template fixture", "license": "Apache-2.0",
        "origin": "archive",
        "compatibility": {"min_extension_contract": 1, "platforms": ["any"]},
        "dependencies": [],
        "entry_points": [{"kind": "template", "path": "agent-template.json"}],
        "tools": ["diff-reader"],
        "permissions": [{"kind": "file_read", "target": "src/**"}],
        "credentials": [],
        "resource_limits": {"max_context_tokens": 4000, "max_runtime_seconds": 120, "max_memory_mb": 128},
        "config_keys": [], "persistence": "none",
        "activation": {"languages": [], "phases": [], "roles": []}
    }))
}

fn hook_definition() -> Value {
    json!({
        "schema_version": 1,
        "hook_id": "alpha-hook",
        "events": ["tool", "approval"],
        "mode": "sync",
        "priority": 10,
        "timeout_ms": 500,
        "failure_mode": "fail_closed",
        "idempotent": true,
        "max_invocations": 2,
        "actions": [{"kind": "deny", "reason": "hook_denied"}],
        "tool_names": ["alpha_tool"]
    })
}

#[test]
fn hook_definition_validation_order_labels_and_expansion_refusal() {
    let m = hook_manifest();
    let def = parse_hook_definition(&hook_definition().to_string(), &m).unwrap();
    assert_eq!(def.hook_id, "alpha-hook");
    assert_eq!(def.mode, HookMode::Sync);
    assert_eq!(def.failure_mode, HookFailureMode::FailClosed);
    assert_eq!(def.actions[0].kind, HookActionKind::Deny);
    assert!(def.idempotent && def.max_invocations == 2);

    let label = |mutate: &dyn Fn(&mut Value)| {
        let mut value = hook_definition();
        mutate(&mut value);
        parse_hook_definition(&value.to_string(), &m)
            .unwrap_err()
            .label()
    };
    assert_eq!(
        parse_hook_definition("not json", &m).unwrap_err().label(),
        "extension_hook_parse"
    );
    assert_eq!(
        parse_hook_definition(&" ".repeat(17 * 1024), &m)
            .unwrap_err()
            .label(),
        "extension_hook_size"
    );
    assert_eq!(
        label(&|v| v["extra"] = json!(true)),
        "extension_hook_unknown_key"
    );
    assert_eq!(
        label(&|v| {
            v.as_object_mut().unwrap().remove("mode");
        }),
        "extension_hook_missing_key"
    );
    assert_eq!(
        label(&|v| v["schema_version"] = json!(2)),
        "extension_hook_schema"
    );
    assert_eq!(
        label(&|v| v["hook_id"] = json!("Bad Id")),
        "extension_hook_id"
    );
    assert_eq!(label(&|v| v["events"] = json!([])), "extension_hook_event");
    assert_eq!(
        label(&|v| v["events"] = json!(["tool", "tool"])),
        "extension_hook_event"
    );
    assert_eq!(
        label(&|v| v["mode"] = json!("later")),
        "extension_hook_mode"
    );
    assert_eq!(
        label(&|v| v["priority"] = json!(1001)),
        "extension_hook_priority"
    );
    assert_eq!(
        label(&|v| v["timeout_ms"] = json!(0)),
        "extension_hook_timeout"
    );
    assert_eq!(
        label(&|v| v["timeout_ms"] = json!(30_001)),
        "extension_hook_timeout"
    );
    assert_eq!(
        label(&|v| v["failure_mode"] = json!("ignore")),
        "extension_hook_failure"
    );
    assert_eq!(
        label(&|v| v["max_invocations"] = json!(0)),
        "extension_hook_budget"
    );
    assert_eq!(
        label(&|v| v["actions"] = json!([{"kind": "allow", "reason": "ok"}])),
        "extension_hook_expansion"
    );
    assert_eq!(
        label(&|v| v["actions"] = json!([{"kind": "grant", "reason": "ok"}])),
        "extension_hook_expansion"
    );
    assert_eq!(
        label(&|v| v["tool_names"] = json!(["bad tool"])),
        "extension_hook_filter"
    );
    assert_eq!(
        label(&|v| v["fixture_duration_ms"] = json!(70_000)),
        "extension_hook_field"
    );
}

#[test]
fn hook_filter_matching_ordering_evaluation_and_decision() {
    let m = hook_manifest();
    let mut deny = parse_hook_definition(&hook_definition().to_string(), &m).unwrap();
    deny.hook_id = "alpha-hook".to_string();
    assert!(matches_hook_event(
        &deny,
        HookEventKind::Tool,
        Some("alpha_tool"),
        None
    ));
    assert!(!matches_hook_event(
        &deny,
        HookEventKind::Tool,
        Some("other_tool"),
        None
    ));
    assert!(!matches_hook_event(&deny, HookEventKind::File, None, None));

    let mut approve = deny.clone();
    approve.priority = 20;
    approve.actions = vec![synapbench_extensions::HookAction {
        kind: HookActionKind::RequireApproval,
        reason: "needs_approval".to_string(),
    }];
    let mut items = vec![(1, deny.clone()), (2, approve.clone()), (3, deny.clone())];
    order_hooks(&mut items);
    assert_eq!(items[0].0, 2);
    assert_eq!(items[1].0, 1);
    assert_eq!(items[2].0, 3);

    let allowed = evaluate_hook(&deny, 0, false);
    assert_eq!(allowed.outcome, HookOutcome::Denied);
    assert_eq!(allowed.action, Some(HookActionKind::Deny));
    assert!(allowed.record && allowed.debits_budget);

    // Timeout with fail_closed sync denies; continue stays neutral.
    let mut slow = deny.clone();
    slow.fixture_duration_ms = 600;
    let timed = evaluate_hook(&slow, 0, false);
    assert_eq!(timed.outcome, HookOutcome::TimedOut);
    assert_eq!(timed.action, Some(HookActionKind::Deny));
    slow.failure_mode = HookFailureMode::Continue;
    assert_eq!(evaluate_hook(&slow, 0, false).action, None);

    // Async hooks never gate.
    let mut async_deny = deny.clone();
    async_deny.mode = HookMode::Async;
    let async_eval = evaluate_hook(&async_deny, 0, false);
    assert_eq!(async_eval.action, None);

    // Simulated failure handling.
    let mut failing = deny.clone();
    failing.fixture_failure = true;
    let failed = evaluate_hook(&failing, 0, false);
    assert_eq!(failed.outcome, HookOutcome::Failed);
    assert_eq!(failed.reason, "hook_failed");

    // Budget exhaustion and idempotent duplicates do not debit budget.
    let skipped = evaluate_hook(&deny, 2, false);
    assert_eq!(skipped.outcome, HookOutcome::SkippedBudget);
    assert!(!skipped.debits_budget);
    let duplicate = evaluate_hook(&deny, 1, true);
    assert_eq!(duplicate.outcome, HookOutcome::Duplicate);
    assert!(!duplicate.record && !duplicate.debits_budget);

    // Aggregate decision precedence: denied > approval_required > allowed.
    let approval = evaluate_hook(&approve, 0, false);
    let decision = aggregate_hook_decision(&[allowed.clone(), approval.clone()]);
    assert_eq!(decision.decision, "denied");
    assert_eq!(decision.reason, "hook_denied");
    let decision = aggregate_hook_decision(&[approval]);
    assert_eq!(decision.decision, "approval_required");
    let mut quiet = deny.clone();
    quiet.actions.clear();
    let quiet_eval = evaluate_hook(&quiet, 0, false);
    assert_eq!(aggregate_hook_decision(&[quiet_eval]).decision, "allowed");
}

fn template_definition() -> Value {
    json!({
        "schema_version": 1,
        "template_id": "alpha-template",
        "role": "reviewer",
        "objectives": ["Review the change"],
        "instructions": "Read the diff and report findings.",
        "routing": {"route_mode": "default"},
        "effort": "medium",
        "skills": ["alpha-review"],
        "tools": ["diff-reader"],
        "permissions": [{"kind": "file_read", "target": "src/**"}],
        "context": {"max_context_tokens": 2000},
        "resource_limits": {"max_runtime_seconds": 60, "max_delegations": 2, "max_budget_units": 1000},
        "delegation": {"allowed": true, "max_depth": 1},
        "output": {"format": "report", "max_bytes": 8192},
        "acceptance": ["Findings cite file and line"],
        "verification": ["evidence_required"]
    })
}

#[test]
fn agent_template_validation_subsetting_and_descriptor() {
    let m = template_manifest();
    let def = parse_agent_template(&template_definition().to_string(), &m).unwrap();
    assert_eq!(def.role, "reviewer");
    let descriptor = instantiate_descriptor(&def, &[]);
    assert_eq!(descriptor["template_id"], "alpha-template");
    assert_eq!(descriptor["active_skills"], json!([]));
    assert_eq!(descriptor["inactive_skills"], json!(["alpha-review"]));
    assert_eq!(descriptor["grants"], json!([]));
    let active = instantiate_descriptor(&def, &["alpha-review".to_string()]);
    assert_eq!(active["active_skills"], json!(["alpha-review"]));

    let label = |mutate: &dyn Fn(&mut Value)| {
        let mut value = template_definition();
        mutate(&mut value);
        parse_agent_template(&value.to_string(), &m)
            .unwrap_err()
            .label()
    };
    assert_eq!(
        parse_agent_template("not json", &m).unwrap_err().label(),
        "extension_template_parse"
    );
    assert_eq!(
        label(&|v| v["extra"] = json!(1)),
        "extension_template_unknown_key"
    );
    assert_eq!(
        label(&|v| {
            v.as_object_mut().unwrap().remove("role");
        }),
        "extension_template_missing_key"
    );
    assert_eq!(
        label(&|v| v["schema_version"] = json!(2)),
        "extension_template_schema"
    );
    assert_eq!(
        label(&|v| v["effort"] = json!("extreme")),
        "extension_template_effort"
    );
    assert_eq!(
        label(&|v| v["tools"] = json!(["undeclared-tool"])),
        "extension_template_tool"
    );
    assert_eq!(
        label(&|v| v["permissions"] = json!([{"kind": "network", "target": "example.test:443"}])),
        "extension_template_permission"
    );
    assert_eq!(
        label(&|v| v["permissions"] = json!("nope")),
        "extension_template_field"
    );
    assert_eq!(
        label(&|v| v["context"]["max_context_tokens"] = json!(9000)),
        "extension_template_context"
    );
    assert_eq!(
        label(&|v| v["resource_limits"]["max_runtime_seconds"] = json!(600)),
        "extension_template_limit"
    );
    assert_eq!(
        label(&|v| v["delegation"] = json!({"allowed": false, "max_depth": 1})),
        "extension_template_delegation"
    );
    assert_eq!(
        label(&|v| v["routing"] = json!({"route_mode": "pinned"})),
        "extension_template_routing"
    );
    assert_eq!(
        label(&|v| v["output"] = json!({"format": "xml", "max_bytes": 10})),
        "extension_template_output"
    );
    assert_eq!(
        label(&|v| v["objectives"] = json!([])),
        "extension_template_objectives"
    );
}

fn workflow_definition() -> Value {
    json!({
        "schema_version": 1,
        "parameters": [
            {"name": "branch", "kind": "string", "required": true},
            {"name": "retries", "kind": "integer", "required": false, "default": 1, "min": 0, "max": 3},
            {"name": "deep", "kind": "boolean", "required": false, "default": false}
        ],
        "nodes": [
            {
                "id": "prepare", "kind": "tool", "tool": "alpha_tool", "operation": "prepare",
                "depends_on": [], "optional": false, "retries": 0,
                "requires_approval": true, "checkpoint": true, "budget_units": 1
            },
            {
                "id": "review", "kind": "agent", "template": "alpha-template",
                "depends_on": ["prepare"], "optional": true, "retries": 1,
                "requires_approval": false, "checkpoint": false, "budget_units": 2,
                "when": {"parameter": "deep", "equals": true}
            },
            {
                "id": "summary", "kind": "tool", "tool": "alpha_tool", "operation": "summary",
                "depends_on": ["prepare"], "optional": false, "retries": 0,
                "requires_approval": false, "checkpoint": false, "budget_units": 1
            }
        ],
        "max_concurrency": 2,
        "budget_units": 10
    })
}

fn child_workflow() -> Value {
    json!({
        "schema_version": 1,
        "parameters": [],
        "nodes": [
            {
                "id": "first", "kind": "tool", "tool": "alpha_tool", "operation": "child",
                "depends_on": [], "optional": false, "retries": 0,
                "requires_approval": false, "checkpoint": false, "budget_units": 1
            },
            {
                "id": "second", "kind": "tool", "tool": "alpha_tool", "operation": "child",
                "depends_on": ["first"], "optional": false, "retries": 0,
                "requires_approval": false, "checkpoint": false, "budget_units": 1
            }
        ],
        "max_concurrency": 1,
        "budget_units": 5
    })
}

#[test]
fn workflow_definition_parameters_expansion_and_outcome_helpers() {
    let def = parse_workflow_definition(&workflow_definition().to_string()).unwrap();
    assert_eq!(def.nodes.len(), 3);
    let resolved = resolve_workflow_parameters(&def, r#"{"branch":"main"}"#).unwrap();
    assert_eq!(resolved.values["branch"], json!("main"));
    assert_eq!(resolved.values["retries"], json!(1));
    assert_eq!(resolved.values["deep"], json!(false));
    assert_eq!(resolved.digest.len(), 64);
    let with_deep = resolve_workflow_parameters(&def, r#"{"branch":"main","deep":true}"#).unwrap();
    assert_ne!(resolved.digest, with_deep.digest);

    let param_err = |text: &str| resolve_workflow_parameters(&def, text).unwrap_err().label();
    assert_eq!(param_err("{}"), "extension_workflow_parameter");
    assert_eq!(param_err("not json"), "extension_workflow_parameter");
    assert_eq!(
        param_err(r#"{"branch":"main","unknown":1}"#),
        "extension_workflow_parameter"
    );
    assert_eq!(
        param_err(r#"{"branch":"main","retries":9}"#),
        "extension_workflow_parameter"
    );
    assert_eq!(
        param_err(r#"{"branch":"main","retries":"two"}"#),
        "extension_workflow_parameter"
    );
    let condition = WorkflowCondition {
        parameter: "deep".to_string(),
        equals: json!(true),
    };
    assert!(!evaluate_condition(&condition, &resolved.values));
    assert!(evaluate_condition(&condition, &with_deep.values));

    // Snapshot/entry point validation failures with fixed labels.
    let label = |mutate: &dyn Fn(&mut Value)| {
        let mut value = workflow_definition();
        mutate(&mut value);
        parse_workflow_definition(&value.to_string())
            .unwrap_err()
            .label()
    };
    assert_eq!(
        parse_workflow_definition("not json").unwrap_err().label(),
        "extension_workflow_parse"
    );
    assert_eq!(
        label(&|v| v["extra"] = json!(1)),
        "extension_workflow_unknown_key"
    );
    assert_eq!(
        label(&|v| v["max_concurrency"] = json!(5)),
        "extension_workflow_concurrency"
    );
    assert_eq!(
        label(&|v| v["budget_units"] = json!(0)),
        "extension_workflow_budget"
    );
    assert_eq!(
        label(&|v| v["nodes"][1]["depends_on"] = json!(["missing"])),
        "extension_workflow_dependency"
    );
    assert_eq!(
        label(&|v| v["nodes"][0]["depends_on"] = json!(["summary"])),
        "extension_workflow_cycle"
    );
    assert_eq!(
        label(&|v| v["nodes"][1]["id"] = json!("prepare")),
        "extension_workflow_duplicate"
    );
    assert_eq!(
        label(&|v| v["nodes"][0]["id"] = json!("Bad Id")),
        "extension_workflow_node_id"
    );
    assert_eq!(
        label(&|v| v["nodes"][1]["when"]["parameter"] = json!("missing")),
        "extension_workflow_condition"
    );
    assert_eq!(
        label(&|v| v["nodes"][1]["when"]["equals"] = json!("yes")),
        "extension_workflow_condition"
    );
    assert_eq!(
        label(&|v| v["nodes"][0]["retries"] = json!(4)),
        "extension_workflow_retries"
    );
    assert_eq!(
        label(&|v| v["parameters"][1]["required"] = json!(true)),
        "extension_workflow_parameter"
    );

    // Bounded subworkflow expansion into parent/child node ids.
    let mut parent = workflow_definition();
    parent["nodes"] = json!([
        {
            "id": "child", "kind": "subworkflow", "workflow_template": "alpha-sub",
            "depends_on": [], "optional": false
        },
        {
            "id": "after", "kind": "tool", "tool": "alpha_tool", "operation": "after",
            "depends_on": ["child"], "optional": false, "retries": 0,
            "requires_approval": false, "checkpoint": false, "budget_units": 1
        }
    ]);
    let parent_def = parse_workflow_definition(&parent.to_string()).unwrap();
    let child_def = parse_workflow_definition(&child_workflow().to_string()).unwrap();
    let mut templates = BTreeMap::new();
    templates.insert("alpha-sub".to_string(), child_def.clone());
    let plan = expand_workflow_plan(&parent_def, &templates).unwrap();
    let ids: Vec<&str> = plan.nodes.iter().map(|node| node.id.as_str()).collect();
    assert_eq!(ids, ["child/first", "child/second", "after"]);
    assert_eq!(plan.nodes[0].depends_on, Vec::<String>::new());
    assert_eq!(plan.nodes[1].depends_on, vec!["child/first".to_string()]);
    assert_eq!(plan.nodes[2].depends_on, vec!["child/second".to_string()]);

    // Unknown referenced template fails closed; a nested subworkflow exceeds the depth cap.
    let empty = BTreeMap::new();
    let error = expand_workflow_plan(&parent_def, &empty).unwrap_err();
    assert_eq!(error.label(), "extension_workflow_subworkflow");
    let mut nested = child_workflow();
    nested["nodes"] = json!([
        {
            "id": "deeper", "kind": "subworkflow", "workflow_template": "alpha-sub",
            "depends_on": [], "optional": false
        }
    ]);
    let nested_def = parse_workflow_definition(&nested.to_string()).unwrap();
    let mut looped = BTreeMap::new();
    looped.insert("alpha-sub".to_string(), nested_def);
    assert_eq!(
        expand_workflow_plan(&parent_def, &looped)
            .unwrap_err()
            .label(),
        "extension_workflow_depth"
    );

    assert_eq!(
        workflow_outcome(&[
            "completed".to_string(),
            "failed_optional".to_string(),
            "skipped_condition".to_string()
        ]),
        "completed"
    );
    assert_eq!(
        workflow_outcome(&["failed".to_string(), "cancelled".to_string()]),
        "failed"
    );
    assert_eq!(
        workflow_outcome(&["cancelled".to_string(), "skipped_budget".to_string()]),
        "cancelled"
    );
    assert_eq!(
        workflow_outcome(&["completed".to_string(), "skipped_budget".to_string()]),
        "budget_exhausted"
    );
    let digest = "a".repeat(64);
    assert!(validate_attempt_outcome("completed", "node_completed", &digest).is_ok());
    assert!(validate_attempt_outcome("failed", "worker_failed", "").is_ok());
    assert_eq!(
        validate_attempt_outcome("completed", "node_completed", "")
            .unwrap_err()
            .label(),
        "extension_workflow_evidence"
    );
    assert_eq!(
        validate_attempt_outcome("done", "node_completed", &digest)
            .unwrap_err()
            .label(),
        "extension_workflow_outcome"
    );
    assert_eq!(
        validate_attempt_outcome("failed", "bad reason", "")
            .unwrap_err()
            .label(),
        "extension_workflow_outcome"
    );
    assert_eq!(
        ParameterKind::from_label("boolean"),
        Some(ParameterKind::Boolean)
    );
}

fn hook_manifest_value(entry_points: Value) -> Value {
    json!({
        "schema_version": 1, "id": "alpha-hook", "type": "hook", "version": "0.1.0",
        "name": "Alpha hook", "description": "Hook fixture", "license": "Apache-2.0",
        "origin": "archive",
        "compatibility": {"min_extension_contract": 1, "platforms": ["any"]},
        "dependencies": [],
        "entry_points": entry_points,
        "tools": ["alpha_tool"], "permissions": [], "credentials": [],
        "resource_limits": {"max_context_tokens": 2000, "max_runtime_seconds": 30, "max_memory_mb": 64},
        "config_keys": [], "persistence": "none",
        "activation": {"languages": [], "phases": [], "roles": []}
    })
}

#[test]
fn declarative_manifest_entry_points_require_one_matching_entry_and_single_skill_md_instructions() {
    for valid in [
        json!([{"kind": "hook", "path": "hook.json"}]),
        json!([
            {"kind": "hook", "path": "hook.json"},
            {"kind": "instructions", "path": "SKILL.md"}
        ]),
    ] {
        parse_manifest(&hook_manifest_value(valid).to_string()).unwrap();
    }
    for invalid in [
        json!([{"kind": "instructions", "path": "SKILL.md"}]),
        json!([
            {"kind": "hook", "path": "hook.json"},
            {"kind": "instructions", "path": "GUIDE.md"}
        ]),
        json!([
            {"kind": "hook", "path": "hook.json"},
            {"kind": "instructions", "path": "SKILL.md"},
            {"kind": "instructions", "path": "NOTES.md"}
        ]),
        json!([
            {"kind": "hook", "path": "hook.json"},
            {"kind": "script", "path": "run.sh"}
        ]),
        json!([{"kind": "template", "path": "hook.json"}]),
    ] {
        assert_eq!(
            parse_manifest(&hook_manifest_value(invalid).to_string())
                .unwrap_err()
                .label(),
            "extension_entry_point"
        );
    }
}

#[test]
fn idempotent_duplicate_suppression_precedes_budget_exhaustion() {
    let m = hook_manifest();
    let mut limited = parse_hook_definition(&hook_definition().to_string(), &m).unwrap();
    limited.max_invocations = 1;
    let duplicate = evaluate_hook(&limited, 1, true);
    assert_eq!(duplicate.outcome, HookOutcome::Duplicate);
    assert!(!duplicate.record && !duplicate.debits_budget);
    let exhausted = evaluate_hook(&limited, 1, false);
    assert_eq!(exhausted.outcome, HookOutcome::SkippedBudget);
    assert!(exhausted.record && !exhausted.debits_budget);
}
