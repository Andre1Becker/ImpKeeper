use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use serde_json::json;
use synapbench_providers::contract::{
    Message, NormalizedEvent, ProviderRequest, ResponseFormat, Role, ToolSpec,
};
use synapbench_runtime::{
    Citation, DispatchControls, Outcome, ToolJob, run_report, run_report_continuation,
};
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
        report_read: None,
        continuation_gate: None,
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
        report_read: None,
        continuation_gate: None,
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

fn citation() -> Citation {
    Citation {
        test: "rejects_empty_name".into(),
        file: "src/validation.rs".into(),
        line: 27,
    }
}

#[test]
fn report_read_hook_runs_once_between_read_and_continuation() {
    let called = Arc::new(AtomicBool::new(false));
    let turns = Arc::new(AtomicU32::new(0));
    let turn_counter = turns.clone();
    let hook_turns = turns.clone();
    let hook_calls = Arc::new(AtomicU32::new(0));
    let hook_counter = hook_calls.clone();
    let hook_citation = Arc::new(std::sync::Mutex::new(None));
    let hook_record = hook_citation.clone();
    let policy = PolicyEngine::new();
    let controls = DispatchControls {
        isolation_required: false,
        isolation_satisfied: true,
        approval: None,
        credential: None,
        dispatch_gate: None,
        report_read: Some(Box::new(move |seen: &Citation| {
            hook_counter.fetch_add(1, Ordering::SeqCst);
            *hook_record.lock().expect("lock") = Some(seen.clone());
            if hook_turns.load(Ordering::SeqCst) != 1 {
                return Err("hook_order");
            }
            Ok(())
        })),
        continuation_gate: None,
        deadline: None,
        clock: None,
    };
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
    assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        hook_citation.lock().expect("lock").clone(),
        Some(citation())
    );
    assert_eq!(turns.load(Ordering::SeqCst), 2);
    assert!(result.events.contains(&"report_read"));
    assert!(result.events.contains(&"report_recorded"));
    assert!(called.load(Ordering::SeqCst));
}

#[test]
fn report_read_hook_error_fails_closed_without_continuation_turn() {
    let turns = Arc::new(AtomicU32::new(0));
    let turn_counter = turns.clone();
    let policy = PolicyEngine::new();
    let controls = DispatchControls {
        isolation_required: false,
        isolation_satisfied: true,
        approval: None,
        credential: None,
        dispatch_gate: None,
        report_read: Some(Box::new(|_| Err("checkpoint_failed"))),
        continuation_gate: None,
        deadline: None,
        clock: None,
    };
    let result = run_report(
        request(),
        &policy,
        controls,
        move |_| {
            turn_counter.fetch_add(1, Ordering::SeqCst);
            tool_turn()
        },
        read_job(Arc::new(AtomicBool::new(false))),
        || false,
    );
    assert_eq!(result.outcome, Outcome::HookFailed);
    assert_eq!(result.denial_reason, Some("checkpoint_failed"));
    assert_eq!(turns.load(Ordering::SeqCst), 1);
    assert_eq!(
        result.events,
        vec!["provider_started", "report_read", "failed"]
    );
    assert!(result.answer.is_none());
}

#[test]
fn run_report_continuation_completes_from_retained_citation_without_tool() {
    let citation = citation();
    let mut continuation = request();
    continuation.tools.clear();
    continuation.messages.push(Message {
        role: Role::Tool,
        content: serde_json::to_string(&citation).expect("citation json"),
    });
    let seen_tools = Arc::new(std::sync::Mutex::new(None));
    let seen = seen_tools.clone();
    let turns = Arc::new(AtomicU32::new(0));
    let counter = turns.clone();
    let result = run_report_continuation(
        continuation,
        &citation,
        move |provider_request| {
            counter.fetch_add(1, Ordering::SeqCst);
            *seen.lock().expect("lock") = Some(provider_request.tools.len());
            citation_turn()
        },
        || false,
    );
    assert_eq!(result.outcome, Outcome::Completed);
    assert_eq!(
        result.answer.as_deref(),
        Some("`rejects_empty_name` failed at `src/validation.rs:27`.")
    );
    assert_eq!(turns.load(Ordering::SeqCst), 1);
    assert_eq!(*seen_tools.lock().expect("lock"), Some(0));
    assert_eq!(result.events, vec!["provider_started", "completed"]);
}

#[test]
fn run_report_continuation_rejects_mismatched_citation() {
    let citation = citation();
    let mut continuation = request();
    continuation.tools.clear();
    continuation.messages.push(Message {
        role: Role::Tool,
        content: serde_json::to_string(&citation).expect("citation json"),
    });
    let result = run_report_continuation(
        continuation,
        &citation,
        |_| {
            vec![
                NormalizedEvent::TextDelta {
                    text: r#"{"test":"rejects_empty_name","file":"src/validation.rs","line":28}"#
                        .into(),
                },
                NormalizedEvent::Done {
                    stop_reason: "stop".into(),
                    provider_request_id: None,
                },
            ]
        },
        || false,
    );
    assert_eq!(result.outcome, Outcome::CitationMismatch);
    assert!(result.answer.is_none());
    assert_eq!(result.events, vec!["provider_started", "failed"]);
}

#[test]
fn continuation_gate_denial_ends_run_with_hook_failed_without_continuation_turn() {
    let turns = Arc::new(AtomicU32::new(0));
    let gate_calls = Arc::new(AtomicU32::new(0));
    let turn_counter = turns.clone();
    let turn_state = turns.clone();
    let gate_counter = gate_calls.clone();
    let policy = PolicyEngine::new();
    let controls = DispatchControls {
        isolation_required: false,
        isolation_satisfied: true,
        approval: None,
        credential: None,
        dispatch_gate: None,
        report_read: None,
        continuation_gate: Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Err("emergency_stop_active")
        })),
        deadline: None,
        clock: None,
    };
    let called = Arc::new(AtomicBool::new(false));
    let result = run_report(
        request(),
        &policy,
        controls,
        move |_| {
            turn_counter.fetch_add(1, Ordering::SeqCst);
            if turn_state.load(Ordering::SeqCst) == 1 {
                tool_turn()
            } else {
                citation_turn()
            }
        },
        read_job(called.clone()),
        || false,
    );
    assert_eq!(result.outcome, Outcome::HookFailed);
    assert_eq!(result.denial_reason, Some("emergency_stop_active"));
    assert_eq!(gate_calls.load(Ordering::SeqCst), 1);
    assert_eq!(turns.load(Ordering::SeqCst), 1);
    assert!(result.answer.is_none());
    assert_eq!(
        result.events,
        vec!["provider_started", "report_read", "failed"]
    );
    assert!(called.load(Ordering::SeqCst));
}

#[test]
fn continuation_gate_allows_continuation_with_fixed_event() {
    let gate_calls = Arc::new(AtomicU32::new(0));
    let gate_counter = gate_calls.clone();
    let policy = PolicyEngine::new();
    let controls = DispatchControls {
        isolation_required: false,
        isolation_satisfied: true,
        approval: None,
        credential: None,
        dispatch_gate: None,
        report_read: None,
        continuation_gate: Some(Box::new(move || {
            gate_counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })),
        deadline: None,
        clock: None,
    };
    let turns = Arc::new(AtomicU32::new(0));
    let turn_counter = turns.clone();
    let turn_state = turns.clone();
    let result = run_report(
        request(),
        &policy,
        controls,
        move |_| {
            turn_counter.fetch_add(1, Ordering::SeqCst);
            if turn_state.load(Ordering::SeqCst) == 1 {
                tool_turn()
            } else {
                citation_turn()
            }
        },
        read_job(Arc::new(AtomicBool::new(false))),
        || false,
    );
    assert_eq!(result.outcome, Outcome::Completed);
    assert_eq!(gate_calls.load(Ordering::SeqCst), 1);
    assert_eq!(turns.load(Ordering::SeqCst), 2);
    assert!(result.answer.is_some());
    assert_eq!(
        result.events,
        vec![
            "provider_started",
            "report_read",
            "continuation_gate_allowed",
            "provider_started",
            "completed"
        ]
    );
}
