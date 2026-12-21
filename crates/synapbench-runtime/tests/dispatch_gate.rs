use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use serde_json::json;
use synapbench_providers::contract::{
    Message, NormalizedEvent, ProviderRequest, ResponseFormat, Role, ToolSpec,
};
use synapbench_runtime::{DispatchControls, Outcome, ToolJob, run_report};
use synapbench_security::policy::PolicyEngine;

fn request() -> ProviderRequest {
    ProviderRequest {
        project_id: "project-a".into(),
        task_id: "task-1".into(),
        model_id: "fixture-model".into(),
        model_version: "1".into(),
        messages: vec![Message {
            role: Role::User,
            content: "Read the report".into(),
        }],
        tools: vec![ToolSpec {
            name: "unused".into(),
            description: "unused".into(),
            schema: json!({"type": "object"}),
        }],
        response_format: ResponseFormat::Text,
        modalities: Vec::new(),
        max_output_tokens: Some(64),
        stream: true,
        effort: None,
        metadata: Default::default(),
    }
}

fn tool_turn() -> Vec<NormalizedEvent> {
    vec![
        NormalizedEvent::ToolCall {
            id: "call-1".into(),
            name: "read_test_report".into(),
            arguments_json: json!({"project": "project-a"}),
        },
        NormalizedEvent::Done {
            stop_reason: "tool_use".into(),
            provider_request_id: None,
        },
    ]
}

fn citation_turn() -> Vec<NormalizedEvent> {
    vec![
        NormalizedEvent::TextDelta {
            text: r#"{"test":"rejects_empty_name","file":"src/validation.rs","line":27}"#.into(),
        },
        NormalizedEvent::Done {
            stop_reason: "stop".into(),
            provider_request_id: None,
        },
    ]
}

fn read_job(called: Arc<AtomicBool>) -> ToolJob {
    ToolJob::InProcess(Box::new(move |ctx| {
        called.store(true, Ordering::SeqCst);
        ctx.started();
        Some(br#"{"test":"rejects_empty_name","file":"src/validation.rs","line":27}"#.to_vec())
    }))
}

#[test]
fn dispatch_gate_error_denies_with_fixed_label_and_no_tool_io() {
    let called = Arc::new(AtomicBool::new(false));
    let policy = PolicyEngine::new();
    let controls = DispatchControls {
        isolation_required: false,
        isolation_satisfied: true,
        approval: None,
        credential: None,
        dispatch_gate: Some(Box::new(|| Err("journal_conflict"))),
        deadline: None,
        clock: None,
    };
    let result = run_report(
        request(),
        &policy,
        controls,
        |_| tool_turn(),
        read_job(called.clone()),
        || false,
    );
    assert_eq!(result.outcome, Outcome::ToolDenied);
    assert_eq!(result.denial_reason, Some("journal_conflict"));
    assert_eq!(result.events, vec!["provider_started", "tool_denied"]);
    assert!(
        !called.load(Ordering::SeqCst),
        "dispatch happened after gate denial"
    );
}

#[test]
fn dispatch_gate_success_allows_single_dispatch_and_continuation() {
    let called = Arc::new(AtomicBool::new(false));
    let gate_calls = Arc::new(AtomicU32::new(0));
    let gate_counter = gate_calls.clone();
    let policy = PolicyEngine::new();
    let controls = DispatchControls {
        isolation_required: false,
        isolation_satisfied: true,
        approval: None,
        credential: None,
        dispatch_gate: Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })),
        deadline: None,
        clock: None,
    };
    let turns = Arc::new(AtomicU32::new(0));
    let turn_counter = turns.clone();
    let result = run_report(
        request(),
        &policy,
        controls,
        move |_| {
            let turn = turn_counter.fetch_add(1, Ordering::SeqCst) + 1;
            if turn == 1 {
                tool_turn()
            } else {
                citation_turn()
            }
        },
        read_job(called.clone()),
        || false,
    );
    assert_eq!(result.outcome, Outcome::Completed);
    assert_eq!(
        result.answer.as_deref(),
        Some("`rejects_empty_name` failed at `src/validation.rs:27`.")
    );
    assert!(
        called.load(Ordering::SeqCst),
        "gate success should reach the tool job"
    );
    assert_eq!(
        gate_calls.load(Ordering::SeqCst),
        1,
        "gate must run exactly once"
    );
    assert_eq!(turns.load(Ordering::SeqCst), 2);
    assert!(result.events.contains(&"dispatch_gate_allowed"));
}
