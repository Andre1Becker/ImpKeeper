use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use impkeeper_core::clock::{Clock, FixedClock};
use impkeeper_core::ids::DeterministicRandom;
use impkeeper_core::redaction::Redactor;
use impkeeper_providers::adapters::{
    ProviderAdapter, declared_capabilities, fixture_model_id, sample_request,
};
use impkeeper_providers::capability::{
    CapabilityRegistry, ConsentDecision, ModelCapabilities, ModelDescriptor, ProjectConstraints,
    ProviderRuntimeGate, StructuredOutputSupport,
};
use impkeeper_providers::client::{
    BrokerCredentialSource, CallContext, CredentialState, ProviderClient, ProviderError,
    StaticCredentialSource,
};
use impkeeper_providers::contract::{
    Effort, ErrorKind, Modality, NormalizedEvent, ProviderKind, ProviderRequest, ResponseFormat,
    Role, RouteClass, UsageSource,
};
use impkeeper_providers::decision::{
    DecisionAdapter, DecisionAnswer, DecisionClient, DecisionEffect, DecisionOutcome,
    DecisionResult, sample_decision_request,
};
use impkeeper_providers::fixture_server::{
    FixtureResponse, FixtureServer, ndjson_body, sse_data_body, sse_named_body,
};
use impkeeper_providers::transport::{FixtureHttpTransport, HttpRequest, HttpResponse, Transport};
use impkeeper_security::approvals::ApprovalStore;
use impkeeper_security::audit::AuditLog;
use impkeeper_security::broker::{Broker, Grant, TargetRule};
use impkeeper_security::vault::{KdfParams, UnlockMode, Vault};
use serde_json::{Value, json};
use tempfile::TempDir;

const CANARY_KEY: &str = "CANARY_PROVIDER_KEY_WP03_5E1A";

fn open_registry(dir: &TempDir) -> Arc<CapabilityRegistry> {
    let path = dir.path().join("catalog.db");
    Arc::new(
        CapabilityRegistry::open(&path, Arc::new(FixedClock::new(1_767_225_600)))
            .expect("registry"),
    )
}

fn fixture_gate(
    dir: &TempDir,
    kind: ProviderKind,
    capabilities: Option<ModelCapabilities>,
) -> (Arc<CapabilityRegistry>, String, String) {
    let registry = open_registry(dir);
    let (model_id, model_version) = fixture_model_id(kind);
    let capabilities = capabilities.unwrap_or_else(|| ModelCapabilities::fixture_for(kind));
    let descriptor = ModelDescriptor {
        provider: kind,
        account_id: "acct-1".into(),
        model_id: model_id.into(),
        model_version: model_version.into(),
        capabilities,
    };
    registry
        .apply_refresh(kind, "acct-1", "fixture", Ok(vec![descriptor]))
        .expect("refresh");
    registry
        .decide_consent(
            kind,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Enabled,
        )
        .expect("consent");
    if kind == ProviderKind::GeminiExperimental {
        registry
            .register_account_route(
                kind,
                "acct-1",
                RouteClass::Experimental,
                true,
                "prohibited_for_third_party_without_written_authorization",
            )
            .expect("route");
    }
    (registry, model_id.into(), model_version.into())
}

fn client_for(
    adapter: ProviderAdapter,
    transport: Arc<dyn Transport>,
    credentials: Arc<dyn impkeeper_providers::client::CredentialSource>,
    gate: Arc<dyn ProviderRuntimeGate>,
    capabilities: ModelCapabilities,
) -> ProviderClient {
    ProviderClient::new(adapter, transport, credentials, gate, capabilities)
}

fn fixture_request(case: ProviderKind, model_id: &str, model_version: &str) -> ProviderRequest {
    let mut request = sample_request(model_id, model_version);
    request.project_id = "project-a".into();
    if case == ProviderKind::OpenAiCompatible {
        // Compatible endpoint capabilities are declared by the fixture.
    }
    request
}

fn compatible_capabilities() -> ModelCapabilities {
    let mut caps = ModelCapabilities::fixture_for(ProviderKind::OpenAiCompatible);
    caps.streaming = true;
    caps.tools = true;
    caps.structured_outputs = StructuredOutputSupport::JsonSchema;
    caps.modalities = vec![Modality::Text];
    caps.effort_levels = vec![
        Effort::Minimal,
        Effort::Low,
        Effort::Medium,
        Effort::High,
        Effort::ExtraHigh,
        Effort::Adaptive,
    ];
    caps.usage_reporting = true;
    caps.quota_reporting = true;
    caps.with_all_provenance(impkeeper_providers::capability::Provenance::Advertised)
}

fn openai_responses_text_body() -> Vec<u8> {
    sse_named_body(&[
        (
            "response.created",
            r#"{"type":"response.created","response":{"id":"resp_1","status":"in_progress"}}"#,
        ),
        (
            "response.output_text.delta",
            r#"{"type":"response.output_text.delta","output_index":0,"delta":"Hello "}"#,
        ),
        (
            "response.output_text.delta",
            r#"{"type":"response.output_text.delta","output_index":0,"delta":"world"}"#,
        ),
        (
            "response.completed",
            r#"{"type":"response.completed","response":{"id":"resp_1","status":"completed","usage":{"input_tokens":12,"output_tokens":3,"total_tokens":15,"input_tokens_details":{"cached_tokens":2},"output_tokens_details":{"reasoning_tokens":1}}}}"#,
        ),
    ])
}

fn openai_chat_text_body() -> Vec<u8> {
    sse_data_body(&[
        r#"{"id":"chatcmpl_1","choices":[{"delta":{"content":"Hello "},"finish_reason":null}]}"#,
        r#"{"id":"chatcmpl_1","choices":[{"delta":{"content":"world"},"finish_reason":null}]}"#,
        r#"{"id":"chatcmpl_1","choices":[{"delta":{},"finish_reason":"stop"}]}"#,
        r#"{"id":"chatcmpl_1","choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3,"total_tokens":15}}"#,
        "[DONE]",
    ])
}

fn anthropic_text_body() -> Vec<u8> {
    sse_named_body(&[
        (
            "message_start",
            r#"{"type":"message_start","message":{"id":"msg_1","usage":{"input_tokens":12,"cache_read_input_tokens":4,"cache_creation_input_tokens":1}}}"#,
        ),
        (
            "content_block_start",
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        ),
        (
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello "}}"#,
        ),
        (
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"world"}}"#,
        ),
        (
            "message_delta",
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ])
}

fn gemini_text_body() -> Vec<u8> {
    sse_data_body(&[
        r#"{"responseId":"gem_1","candidates":[{"content":{"parts":[{"text":"Hello "}]}}]}"#,
        r#"{"responseId":"gem_1","candidates":[{"content":{"parts":[{"text":"world"},{"text":"thinking","thought":true}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":3,"totalTokenCount":15,"cachedContentTokenCount":1,"thoughtsTokenCount":2}}"#,
    ])
}

fn ollama_text_body() -> Vec<u8> {
    ndjson_body(&[
        r#"{"model":"m","message":{"role":"assistant","content":"Hello "},"done":false}"#,
        r#"{"model":"m","message":{"role":"assistant","content":"world"},"done":false}"#,
        r#"{"model":"m","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":3}"#,
    ])
}

fn openai_responses_tool_body() -> Vec<u8> {
    sse_named_body(&[
        (
            "response.output_item.added",
            r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","call_id":"call_1","name":"read_file"}}"#,
        ),
        (
            "response.function_call_arguments.delta",
            r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"{\"path\":"}"#,
        ),
        (
            "response.function_call_arguments.delta",
            r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"\"test-report.txt\"}"}"#,
        ),
        (
            "response.completed",
            r#"{"type":"response.completed","response":{"id":"resp_tool","status":"completed","usage":{"input_tokens":10,"output_tokens":4,"total_tokens":14}}}"#,
        ),
    ])
}

fn openai_chat_tool_body() -> Vec<u8> {
    sse_data_body(&[
        r#"{"id":"chat1","choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read_file","arguments":"{\"path\":"}}]},"finish_reason":null}]}"#,
        r#"{"id":"chat1","choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"test-report.txt\"}"}}]},"finish_reason":null}]}"#,
        r#"{"id":"chat1","choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
        "[DONE]",
    ])
}

fn anthropic_tool_body() -> Vec<u8> {
    sse_named_body(&[
        (
            "message_start",
            r#"{"type":"message_start","message":{"id":"msg_tool","usage":{"input_tokens":10}}}"#,
        ),
        (
            "content_block_start",
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"read_file"}}"#,
        ),
        (
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"test-report.txt\"}"}}"#,
        ),
        (
            "message_delta",
            r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":4}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ])
}

fn gemini_tool_body() -> Vec<u8> {
    sse_data_body(&[
        r#"{"responseId":"gem_tool","candidates":[{"content":{"parts":[{"text":"Checking"},{"functionCall":{"name":"read_file","args":{"path":"test-report.txt"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":4,"totalTokenCount":14}}"#,
    ])
}

fn ollama_tool_body() -> Vec<u8> {
    ndjson_body(&[
        r#"{"model":"m","message":{"role":"assistant","content":"Checking","tool_calls":[{"function":{"name":"read_file","arguments":{"path":"test-report.txt"}}}]},"done":false}"#,
        r#"{"model":"m","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":10,"eval_count":4}"#,
    ])
}

fn text_of(events: &[NormalizedEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            NormalizedEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>()
}

fn usage_of(events: &[NormalizedEvent]) -> Option<&NormalizedEvent> {
    events
        .iter()
        .find(|event| matches!(event, NormalizedEvent::Usage { .. }))
}

fn done_of(events: &[NormalizedEvent]) -> Option<&NormalizedEvent> {
    events
        .iter()
        .find(|event| matches!(event, NormalizedEvent::Done { .. }))
}

fn error_of(events: &[NormalizedEvent]) -> Option<&NormalizedEvent> {
    events
        .iter()
        .find(|event| matches!(event, NormalizedEvent::Error { .. }))
}

fn event_json(events: &[NormalizedEvent]) -> String {
    serde_json::to_string(events).expect("serialize events")
}

#[test]
fn all_generation_adapters_normalize_text_stream_and_usage() {
    let temp = tempfile::tempdir().unwrap();
    let cases: Vec<(ProviderKind, ProviderAdapter, Vec<u8>)> = vec![
        (
            ProviderKind::OpenAi,
            ProviderAdapter::openai(),
            openai_responses_text_body(),
        ),
        (
            ProviderKind::Anthropic,
            ProviderAdapter::anthropic(),
            anthropic_text_body(),
        ),
        (
            ProviderKind::Gemini,
            ProviderAdapter::gemini(),
            gemini_text_body(),
        ),
        (
            ProviderKind::Mistral,
            ProviderAdapter::mistral(),
            openai_chat_text_body(),
        ),
        (
            ProviderKind::Kimi,
            ProviderAdapter::kimi(),
            openai_chat_text_body(),
        ),
        (
            ProviderKind::DeepSeek,
            ProviderAdapter::deepseek(),
            openai_chat_text_body(),
        ),
        (
            ProviderKind::OllamaLocal,
            ProviderAdapter::ollama_local(),
            ollama_text_body(),
        ),
        (
            ProviderKind::OpenAiCompatible,
            ProviderAdapter::openai_compatible("http://127.0.0.1:1"),
            openai_chat_text_body(),
        ),
        (
            ProviderKind::GeminiExperimental,
            ProviderAdapter::gemini_experimental().with_experimental_opt_in(true),
            gemini_text_body(),
        ),
    ];

    for (kind, adapter, body) in cases {
        let is_ollama = kind == ProviderKind::OllamaLocal;
        let is_sse = kind != ProviderKind::OllamaLocal;
        let server = FixtureServer::start(vec![if is_ollama {
            FixtureResponse::ndjson(body)
        } else {
            FixtureResponse::sse(body)
        }]);
        let adapter = adapter.with_base_url(server.base_url());
        let capabilities = if kind == ProviderKind::OpenAiCompatible {
            let mut caps = compatible_capabilities();
            caps.usage_reporting = true;
            caps
        } else {
            declared_capabilities(&adapter)
        };
        let (registry, model_id, model_version) =
            fixture_gate(&temp, kind, Some(capabilities.clone()));
        let client = client_for(
            adapter.clone(),
            Arc::new(FixtureHttpTransport::default()),
            Arc::new(StaticCredentialSource::new(CANARY_KEY)),
            registry.clone(),
            capabilities,
        );
        let request = fixture_request(kind, &model_id, &model_version);
        let events = client
            .call(&CallContext::fixture("project-a", "acct-1"), &request)
            .unwrap_or_else(|err| panic!("{kind}: call failed: {err}"));

        assert_eq!(text_of(&events), "Hello world", "{kind}");
        let usage = usage_of(&events).unwrap_or_else(|| panic!("{kind}: missing usage"));
        match usage {
            NormalizedEvent::Usage {
                input_tokens,
                output_tokens,
                source,
                ..
            } => {
                assert_eq!(*input_tokens, Some(12), "{kind}");
                assert_eq!(*output_tokens, Some(3), "{kind}");
                assert_ne!(*source, UsageSource::Unknown, "{kind}");
            }
            _ => unreachable!(),
        }
        let done = done_of(&events).unwrap_or_else(|| panic!("{kind}: missing done"));
        match done {
            NormalizedEvent::Done { stop_reason, .. } => assert_eq!(stop_reason, "stop", "{kind}"),
            _ => unreachable!(),
        }
        // Reasoning deltas stay out of persisted payloads.
        for event in &events {
            if matches!(event, NormalizedEvent::ReasoningDelta { .. }) {
                assert_eq!(
                    event.persistable_payload(),
                    json!({"type": "reasoning_delta", "present": true})
                );
            }
        }
        let requests = server.requests();
        assert_eq!(requests.len(), 1, "{kind}");
        if is_ollama {
            assert_eq!(requests[0].path, "/api/chat");
            assert!(requests[0].header("authorization").is_none());
        } else {
            assert!(
                requests[0].header("authorization").is_some()
                    || requests[0].header("x-api-key").is_some()
                    || requests[0].header("x-goog-api-key").is_some(),
                "{kind}"
            );
            assert!(is_sse);
        }
    }
}

#[test]
fn tool_calls_normalize_with_validated_json_arguments() {
    let temp = tempfile::tempdir().unwrap();
    let cases: Vec<(ProviderKind, ProviderAdapter, Vec<u8>)> = vec![
        (
            ProviderKind::OpenAi,
            ProviderAdapter::openai(),
            openai_responses_tool_body(),
        ),
        (
            ProviderKind::Mistral,
            ProviderAdapter::mistral(),
            openai_chat_tool_body(),
        ),
        (
            ProviderKind::Anthropic,
            ProviderAdapter::anthropic(),
            anthropic_tool_body(),
        ),
        (
            ProviderKind::Gemini,
            ProviderAdapter::gemini(),
            gemini_tool_body(),
        ),
        (
            ProviderKind::OllamaLocal,
            ProviderAdapter::ollama_local(),
            ollama_tool_body(),
        ),
    ];

    for (kind, adapter, body) in cases {
        let server = FixtureServer::start(vec![if kind == ProviderKind::OllamaLocal {
            FixtureResponse::ndjson(body)
        } else {
            FixtureResponse::sse(body)
        }]);
        let adapter = adapter.with_base_url(server.base_url());
        let capabilities = declared_capabilities(&adapter);
        let (registry, model_id, model_version) =
            fixture_gate(&temp, kind, Some(capabilities.clone()));
        let client = client_for(
            adapter,
            Arc::new(FixtureHttpTransport::default()),
            Arc::new(StaticCredentialSource::new(CANARY_KEY)),
            registry,
            capabilities,
        );
        let mut request = fixture_request(kind, &model_id, &model_version);
        request.tools = vec![impkeeper_providers::contract::ToolSpec {
            name: "read_file".into(),
            description: "Read a report".into(),
            schema: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        }];
        let events = client
            .call(&CallContext::fixture("project-a", "acct-1"), &request)
            .unwrap_or_else(|err| panic!("{kind}: {err}"));
        let tool = events
            .iter()
            .find_map(|event| match event {
                NormalizedEvent::ToolCall {
                    name,
                    arguments_json,
                    ..
                } => Some((name.clone(), arguments_json.clone())),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{kind}: missing tool call"));
        assert_eq!(tool.0, "read_file", "{kind}");
        assert_eq!(tool.1["path"], "test-report.txt", "{kind}");
        match done_of(&events).expect("done") {
            NormalizedEvent::Done { stop_reason, .. } => {
                assert_eq!(stop_reason, "tool_use", "{kind}")
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn rate_limit_retry_after_and_authoritative_reset_are_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let adapter = ProviderAdapter::mistral();
    let capabilities = declared_capabilities(&adapter);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::Mistral, Some(capabilities.clone()));

    // Known retry-after header.
    let server = FixtureServer::start(vec![
        FixtureResponse::json(
            429,
            &json!({"error": {"code": "rate_limit_exceeded", "message": "slow down"}}),
        )
        .with_header("Retry-After", "12"),
    ]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let request = fixture_request(ProviderKind::Mistral, &model_id, &model_version);
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    match error_of(&events).expect("error event") {
        NormalizedEvent::Error {
            kind,
            retry_after_s,
            reset_at,
            ..
        } => {
            assert_eq!(*kind, ErrorKind::RateLimited);
            assert_eq!(*retry_after_s, Some(12));
            assert_eq!(*reset_at, None);
        }
        _ => unreachable!(),
    }
    assert!(done_of(&events).is_none());

    // Unknown reset: no invented retry or reset values.
    let server = FixtureServer::start(vec![FixtureResponse::json(
        429,
        &json!({"error": {"code": "rate_limit_exceeded"}}),
    )]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    match error_of(&events).expect("error event") {
        NormalizedEvent::Error {
            kind,
            retry_after_s,
            reset_at,
            ..
        } => {
            assert_eq!(*kind, ErrorKind::RateLimited);
            assert_eq!(*retry_after_s, None);
            assert_eq!(*reset_at, None);
        }
        _ => unreachable!(),
    }

    // Authoritative RFC 3339 reset header is preserved.
    let reset_text = "2026-12-16T12:00:00Z";
    let expected_reset = reset_text.parse::<jiff::Timestamp>().unwrap().as_second();
    let server = FixtureServer::start(vec![
        FixtureResponse::json(429, &json!({"error": {"type": "rate_limit_error"}}))
            .with_header("anthropic-ratelimit-tokens-reset", reset_text)
            .with_header("Retry-After", "5"),
    ]);
    let anthropic = ProviderAdapter::anthropic();
    let caps = declared_capabilities(&anthropic);
    let (registry_a, anth_model, anth_version) =
        fixture_gate(&temp, ProviderKind::Anthropic, Some(caps.clone()));
    let client = client_for(
        anthropic.with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry_a,
        caps,
    );
    let anth_request = fixture_request(ProviderKind::Anthropic, &anth_model, &anth_version);
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &anth_request)
        .unwrap();
    match error_of(&events).expect("error event") {
        NormalizedEvent::Error {
            kind,
            retry_after_s,
            reset_at,
            ..
        } => {
            assert_eq!(*kind, ErrorKind::RateLimited);
            assert_eq!(*retry_after_s, Some(5));
            assert_eq!(*reset_at, Some(expected_reset));
        }
        _ => unreachable!(),
    }
}

#[test]
fn quota_exhaustion_never_substitutes_a_paid_route() {
    let temp = tempfile::tempdir().unwrap();
    let adapter = ProviderAdapter::mistral();
    let capabilities = declared_capabilities(&adapter);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::Mistral, Some(capabilities.clone()));
    let server = FixtureServer::start(vec![FixtureResponse::json(
        429,
        &json!({"error": {"code": "insufficient_quota", "message": CANARY_KEY}}),
    )]);
    let client = client_for(
        adapter.with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let request = fixture_request(ProviderKind::Mistral, &model_id, &model_version);
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    match error_of(&events).expect("error event") {
        NormalizedEvent::Error {
            kind,
            retry_after_s,
            reset_at,
            sanitized_message,
        } => {
            assert_eq!(*kind, ErrorKind::QuotaExhausted);
            assert_eq!(*retry_after_s, None);
            assert_eq!(*reset_at, None);
            assert_eq!(
                sanitized_message,
                ErrorKind::QuotaExhausted.default_message()
            );
        }
        _ => unreachable!(),
    }
    // No fallback request and no raw provider body/canary in events.
    assert_eq!(server.request_count(), 1);
    let serialized = event_json(&events);
    assert!(!serialized.contains(CANARY_KEY));
    assert!(!serialized.contains("insufficient_quota"));
}

#[test]
fn malformed_partial_disconnect_and_timeout_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let adapter = ProviderAdapter::mistral();
    let capabilities = declared_capabilities(&adapter);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::Mistral, Some(capabilities.clone()));
    let request = fixture_request(ProviderKind::Mistral, &model_id, &model_version);

    // Malformed stream chunk -> terminal malformed error, no done.
    let server = FixtureServer::start(vec![FixtureResponse::sse(sse_data_body(&[
        r#"{"choices":[{"delta":{"content":"partial"}}]}"#,
        "{not json",
    ]))]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    assert_eq!(text_of(&events), "partial");
    assert!(done_of(&events).is_none());
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));

    // Stream ends without terminal marker -> disconnected, partial not confirmed.
    let server = FixtureServer::start(vec![FixtureResponse::sse(sse_data_body(&[
        r#"{"choices":[{"delta":{"content":"Hello "},"finish_reason":null}]}"#,
        r#"{"choices":[{"delta":{"content":"world"},"finish_reason":"stop"}]}"#,
    ]))]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    assert_eq!(text_of(&events), "Hello world");
    assert!(done_of(&events).is_none());
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Disconnected,
            ..
        })
    ));

    // Read timeout -> timeout error event.
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(openai_chat_text_body()).with_delay_ms(250),
    ]);
    let client = client_for(
        adapter.with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::new(80)),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    assert!(done_of(&events).is_none());
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Timeout,
            ..
        })
    ));
}

#[test]
fn auth_errors_are_sanitized_and_canary_never_leaks_in_events() {
    let temp = tempfile::tempdir().unwrap();
    let adapter = ProviderAdapter::openai();
    let capabilities = declared_capabilities(&adapter);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::OpenAi, Some(capabilities.clone()));
    let request = fixture_request(ProviderKind::OpenAi, &model_id, &model_version);

    let server = FixtureServer::start(vec![FixtureResponse::json(
        401,
        &json!({"error": {"code": "invalid_api_key", "message": format!("bad key {CANARY_KEY}")}}),
    )]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    match error_of(&events).expect("error") {
        NormalizedEvent::Error {
            kind,
            sanitized_message,
            ..
        } => {
            assert_eq!(*kind, ErrorKind::AuthExpired);
            assert_eq!(sanitized_message, ErrorKind::AuthExpired.default_message());
        }
        _ => unreachable!(),
    }
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].header("authorization"),
        Some(format!("Bearer {CANARY_KEY}").as_str())
    );
    let serialized = event_json(&events);
    assert!(!serialized.contains(CANARY_KEY));

    // 403 permission_error -> auth_revoked with sanitized message.
    let server = FixtureServer::start(vec![FixtureResponse::json(
        403,
        &json!({"error": {"type": "permission_error", "message": CANARY_KEY}}),
    )]);
    let client = client_for(
        adapter.with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::AuthRevoked,
            ..
        })
    ));
    assert!(!event_json(&events).contains(CANARY_KEY));
}

#[test]
fn credential_expiry_and_revocation_reject_without_outbound_call() {
    let temp = tempfile::tempdir().unwrap();
    let adapter = ProviderAdapter::mistral();
    let capabilities = declared_capabilities(&adapter);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::Mistral, Some(capabilities.clone()));
    // The scripted response must never be consumed.
    let server = FixtureServer::start(vec![FixtureResponse::sse(openai_chat_text_body())]);
    let client = client_for(
        adapter.with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let request = fixture_request(ProviderKind::Mistral, &model_id, &model_version);
    let mut context = CallContext::fixture("project-a", "acct-1");
    context.credential_state = CredentialState::Expired;
    let events = client.call(&context, &request).unwrap();
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::AuthExpired,
            ..
        })
    ));
    assert_eq!(server.request_count(), 0);

    context.credential_state = CredentialState::Revoked;
    let events = client.call(&context, &request).unwrap();
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::AuthRevoked,
            ..
        })
    ));
    assert_eq!(server.request_count(), 0);
    assert!(done_of(&events).is_none());
}

#[test]
fn cancellation_stops_stream_without_done_and_pre_call_cancel_makes_no_request() {
    let temp = tempfile::tempdir().unwrap();
    let adapter = ProviderAdapter::mistral();
    let capabilities = declared_capabilities(&adapter);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::Mistral, Some(capabilities.clone()));
    let request = fixture_request(ProviderKind::Mistral, &model_id, &model_version);

    // Cancel after the first stream line: partial text is returned with a
    // terminal cancelled error and no done event.
    let server = FixtureServer::start(vec![FixtureResponse::sse(openai_chat_text_body())]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let calls = AtomicUsize::new(0);
    let cancel = || calls.fetch_add(1, Ordering::SeqCst) >= 3;
    let events = client
        .call_with_cancel(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &cancel,
        )
        .unwrap();
    assert_eq!(text_of(&events), "Hello ");
    assert!(done_of(&events).is_none());
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Cancelled,
            ..
        })
    ));
    assert_eq!(server.request_count(), 1);

    // Already-cancelled call does not reach the credential or network layer.
    let server = FixtureServer::start(vec![FixtureResponse::sse(openai_chat_text_body())]);
    let client = client_for(
        adapter.with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let events = client
        .call_with_cancel(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &|| true,
        )
        .unwrap();
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Cancelled,
            ..
        })
    ));
    assert!(done_of(&events).is_none());
    assert_eq!(server.request_count(), 0);
}

#[test]
fn streaming_transport_delivers_chunks_and_aborts_before_a_declined_chunk() {
    let frame1 = b"data: {\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n".to_vec();
    let frame2 = b"data: {\"choices\":[{\"delta\":{\"content\":\"world\"}}]}\n\n".to_vec();
    let frame3 = b"data: [DONE]\n\n".to_vec();
    let request = |server: &FixtureServer| {
        HttpRequest::post(
            "127.0.0.1",
            server.port(),
            "/v1/chat/completions",
            b"{}".to_vec(),
        )
    };

    // A declined later chunk stops the read before that chunk: the response is
    // reported aborted with exactly the accepted chunks and the status/headers.
    let server = FixtureServer::start(vec![FixtureResponse::stream_chunks(vec![
        (frame1.clone(), 0),
        (frame2.clone(), 0),
        (frame3.clone(), 0),
    ])]);
    let transport = FixtureHttpTransport::new(2_000);
    let mut delivered: Vec<Vec<u8>> = Vec::new();
    let mut calls = 0usize;
    let streamed = transport
        .send_streaming(&request(&server), &mut |chunk| {
            calls += 1;
            if delivered.len() == 1 {
                return false;
            }
            delivered.push(chunk.to_vec());
            true
        })
        .expect("streamed");
    assert!(streamed.aborted);
    // The declined chunk is the last callback invocation: the later chunk is
    // never delivered after the read stops.
    assert_eq!(calls, 2);
    assert_eq!(streamed.response.status, 200);
    assert_eq!(delivered, vec![frame1.clone()]);
    assert_eq!(streamed.response.body, frame1);

    // Accepting every chunk completes unchanged and keeps the full body.
    let server = FixtureServer::start(vec![FixtureResponse::stream_chunks(vec![
        (frame1.clone(), 0),
        (frame2.clone(), 0),
        (frame3.clone(), 0),
    ])]);
    let mut delivered: Vec<Vec<u8>> = Vec::new();
    let mut complete_calls = 0usize;
    let complete = transport
        .send_streaming(&request(&server), &mut |chunk| {
            complete_calls += 1;
            delivered.push(chunk.to_vec());
            true
        })
        .expect("streamed");
    assert!(!complete.aborted);
    assert_eq!(delivered.len(), 3);
    assert_eq!(complete_calls, 3);
    let mut expected = frame1.clone();
    expected.extend_from_slice(&frame2);
    expected.extend_from_slice(&frame3);
    assert_eq!(complete.response.body, expected);

    // The response size bound fails closed on the streaming path too.
    let oversized = vec![b'a'; 64];
    let server = FixtureServer::start(vec![FixtureResponse::stream_chunks(vec![(oversized, 0)])]);
    let bounded = FixtureHttpTransport {
        default_timeout_ms: 2_000,
        max_response_bytes: 16,
    };
    let error = bounded
        .send_streaming(&request(&server), &mut |_| true)
        .expect_err("oversized chunked body must fail");
    assert_eq!(
        error,
        impkeeper_providers::transport::TransportError::ResponseTooLarge
    );

    // Content-length bodies accept the whole body as one chunk or abort with an
    // empty accepted body when that chunk is declined.
    let body = openai_chat_text_body();
    let server = FixtureServer::start(vec![FixtureResponse::sse(body.clone())]);
    let declined = transport
        .send_streaming(&request(&server), &mut |_| false)
        .expect("streamed");
    assert!(declined.aborted);
    assert!(declined.response.body.is_empty());

    // A zero-length content-length body never invokes the callback.
    let server = FixtureServer::start(vec![FixtureResponse::sse(Vec::new())]);
    let mut empty_calls = 0usize;
    let empty = transport
        .send_streaming(&request(&server), &mut |_| {
            empty_calls += 1;
            false
        })
        .expect("streamed");
    assert!(!empty.aborted);
    assert!(empty.response.body.is_empty());
    assert_eq!(empty_calls, 0);
}

#[test]
fn midstream_abort_returns_partial_text_without_done_or_usage() {
    let temp = tempfile::tempdir().unwrap();
    let adapter = ProviderAdapter::mistral();
    let capabilities = declared_capabilities(&adapter);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::Mistral, Some(capabilities.clone()));
    let request = fixture_request(ProviderKind::Mistral, &model_id, &model_version);

    let full = openai_chat_text_body();
    let frame1 = sse_data_body(&[
        r#"{"id":"chatcmpl_1","choices":[{"delta":{"content":"Hello "},"finish_reason":null}]}"#,
    ]);
    assert!(full.starts_with(&frame1));
    let rest = full[frame1.len()..].to_vec();

    // Cancel turns true before the second body chunk: the chunk is declined,
    // only the first chunk's frame is parsed and the sequence ends cancelled.
    let server = FixtureServer::start(vec![FixtureResponse::stream_chunks(vec![
        (frame1.clone(), 0),
        (rest.clone(), 0),
    ])]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let calls = AtomicUsize::new(0);
    let cancel = || calls.fetch_add(1, Ordering::SeqCst) >= 2;
    let events = client
        .call_with_cancel(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &cancel,
        )
        .unwrap();
    assert_eq!(text_of(&events), "Hello ");
    assert!(done_of(&events).is_none());
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, NormalizedEvent::Usage { .. }))
    );
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Cancelled,
            ..
        })
    ));
    assert_eq!(server.request_count(), 1);

    // An abort whose accepted partial body already holds a complete
    // usage/done completion still never emits usage or done.
    let server = FixtureServer::start(vec![FixtureResponse::stream_chunks(vec![
        (full.clone(), 0),
        (b"data: {}\n\n".to_vec(), 0),
    ])]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let calls = AtomicUsize::new(0);
    let cancel = || calls.fetch_add(1, Ordering::SeqCst) >= 2;
    let events = client
        .call_with_cancel(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &cancel,
        )
        .unwrap();
    assert_eq!(text_of(&events), "Hello world");
    assert!(done_of(&events).is_none());
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, NormalizedEvent::Usage { .. }))
    );
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Cancelled,
            ..
        })
    ));

    // An unterminated trailing SSE line in the accepted partial body is
    // discarded instead of parsed malformed.
    let mut truncated = frame1.clone();
    truncated.extend_from_slice(b"data: {\"choices\":[{\"delta\":");
    let server = FixtureServer::start(vec![FixtureResponse::stream_chunks(vec![
        (truncated, 0),
        (rest.clone(), 0),
    ])]);
    let client = client_for(
        adapter.clone().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let calls = AtomicUsize::new(0);
    let cancel = || calls.fetch_add(1, Ordering::SeqCst) >= 2;
    let events = client
        .call_with_cancel(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &cancel,
        )
        .unwrap();
    assert_eq!(text_of(&events), "Hello ");
    assert!(done_of(&events).is_none());
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Cancelled,
            ..
        })
    ));

    // A terminal malformed frame in the accepted complete lines is kept.
    let server = FixtureServer::start(vec![FixtureResponse::stream_chunks(vec![
        (b"data: not-json\n\n".to_vec(), 0),
        (rest, 0),
    ])]);
    let client = client_for(
        adapter.with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let calls = AtomicUsize::new(0);
    let cancel = || calls.fetch_add(1, Ordering::SeqCst) >= 2;
    let events = client
        .call_with_cancel(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &cancel,
        )
        .unwrap();
    assert!(done_of(&events).is_none());
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
}

#[test]
fn experimental_gemini_requires_visible_per_account_opt_in() {
    let temp = tempfile::tempdir().unwrap();
    let registry = open_registry(&temp);
    let (model_id, model_version) = fixture_model_id(ProviderKind::GeminiExperimental);
    let capabilities = ModelCapabilities::fixture_for(ProviderKind::GeminiExperimental);
    registry
        .apply_refresh(
            ProviderKind::GeminiExperimental,
            "acct-1",
            "fixture",
            Ok(vec![ModelDescriptor {
                provider: ProviderKind::GeminiExperimental,
                account_id: "acct-1".into(),
                model_id: model_id.into(),
                model_version: model_version.into(),
                capabilities: capabilities.clone(),
            }]),
        )
        .unwrap();
    registry
        .decide_consent(
            ProviderKind::GeminiExperimental,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Enabled,
        )
        .unwrap();
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(gemini_text_body()),
        FixtureResponse::sse(gemini_text_body()),
    ]);
    let adapter = ProviderAdapter::gemini_experimental().with_base_url(server.base_url());
    assert_eq!(adapter.route_class(), RouteClass::Experimental);
    assert!(
        adapter
            .experimental_notice()
            .unwrap()
            .contains("experimental")
    );
    assert!(adapter.permission_status().contains("prohibit"));
    let request = fixture_request(ProviderKind::GeminiExperimental, model_id, model_version);

    // Adapter opt-in alone is not enough; per-account registry opt-in is absent.
    let client = client_for(
        adapter.clone(),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    assert!(matches!(
        client.call(&CallContext::fixture("project-a", "acct-1"), &request),
        Err(ProviderError::ExperimentalOptInRequired)
    ));
    assert_eq!(server.request_count(), 0);

    // Register without opt-in, enable adapter flag: still blocked.
    registry
        .register_account_route(
            ProviderKind::GeminiExperimental,
            "acct-1",
            RouteClass::Experimental,
            false,
            "prohibited_for_third_party_without_written_authorization",
        )
        .unwrap();
    let opted_adapter = ProviderAdapter::gemini_experimental()
        .with_base_url(server.base_url())
        .with_experimental_opt_in(true);
    let client = client_for(
        opted_adapter.clone(),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    assert!(matches!(
        client.call(&CallContext::fixture("project-a", "acct-1"), &request),
        Err(ProviderError::ExperimentalOptInRequired)
    ));
    assert_eq!(server.request_count(), 0);

    // Per-account opt-in persisted; new registry open still allows the route.
    registry
        .set_experimental_opt_in(
            ProviderKind::GeminiExperimental,
            "acct-1",
            RouteClass::Experimental,
            true,
        )
        .unwrap();
    drop(registry);
    let reopened = Arc::new(
        CapabilityRegistry::open(
            &temp.path().join("catalog.db"),
            Arc::new(FixedClock::new(1_767_225_600)),
        )
        .unwrap(),
    );
    assert!(reopened.experimental_opt_in(ProviderKind::GeminiExperimental, "acct-1"));
    let client = client_for(
        opted_adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        reopened,
        capabilities,
    );
    let events = client
        .call(&CallContext::fixture("project-a", "acct-1"), &request)
        .unwrap();
    assert_eq!(text_of(&events), "Hello world");
    assert_eq!(server.request_count(), 1);
}

#[test]
fn unsupported_features_are_refused_before_any_http_call() {
    let temp = tempfile::tempdir().unwrap();
    let server = FixtureServer::start(vec![FixtureResponse::sse(openai_chat_text_body())]);

    // Compatible endpoint declared without tools blocks a tool request.
    let mut caps = compatible_capabilities();
    caps.tools = false;
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::OpenAiCompatible, Some(caps.clone()));
    let adapter = ProviderAdapter::openai_compatible(server.base_url());
    let client = client_for(
        adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        caps,
    );
    let mut request = fixture_request(ProviderKind::OpenAiCompatible, &model_id, &model_version);
    request.tools = vec![impkeeper_providers::contract::ToolSpec {
        name: "read_file".into(),
        description: "Read".into(),
        schema: json!({"type": "object"}),
    }];
    assert!(matches!(
        client.call(&CallContext::fixture("project-a", "acct-1"), &request),
        Err(ProviderError::UnsupportedFeature(feature)) if feature == "tools"
    ));
    assert_eq!(server.request_count(), 0);

    // DeepSeek supports JSON object mode but not JSON schema structured output.
    let deepseek = ProviderAdapter::deepseek().with_base_url(server.base_url());
    let deep_caps = declared_capabilities(&deepseek);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::DeepSeek, Some(deep_caps.clone()));
    let client = client_for(
        deepseek,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        deep_caps,
    );
    let mut request = fixture_request(ProviderKind::DeepSeek, &model_id, &model_version);
    request.response_format = ResponseFormat::JsonSchema {
        name: "report".into(),
        schema: json!({"type": "object"}),
    };
    assert!(matches!(
        client.call(&CallContext::fixture("project-a", "acct-1"), &request),
        Err(ProviderError::UnsupportedFeature(feature)) if feature.contains("json_schema")
    ));
    assert_eq!(server.request_count(), 0);

    // Unsupported effort level for the model is refused.
    let mut caps = declared_capabilities(&ProviderAdapter::mistral());
    caps.effort_levels = vec![Effort::Medium];
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::Mistral, Some(caps.clone()));
    let client = client_for(
        ProviderAdapter::mistral().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        caps,
    );
    let mut request = fixture_request(ProviderKind::Mistral, &model_id, &model_version);
    request.effort = Some(Effort::Minimal);
    assert_eq!(
        client.call(&CallContext::fixture("project-a", "acct-1"), &request),
        Err(ProviderError::UnsupportedFeature("effort".into()))
    );
    assert_eq!(server.request_count(), 0);

    // Local-only project denies an external provider.
    let (registry, model_id, model_version) = fixture_gate(
        &temp,
        ProviderKind::Mistral,
        Some(declared_capabilities(&ProviderAdapter::mistral())),
    );
    registry
        .set_project_constraints(&ProjectConstraints {
            project_id: "project-local".into(),
            local_only: true,
            allowed_providers: None,
            pinned_model_id: None,
            pinned_model_version: None,
            spending_limit_eur: None,
        })
        .unwrap();
    let caps = declared_capabilities(&ProviderAdapter::mistral());
    let client = client_for(
        ProviderAdapter::mistral().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        caps,
    );
    let request = fixture_request(ProviderKind::Mistral, &model_id, &model_version);
    assert_eq!(
        client.call(&CallContext::fixture("project-local", "acct-1"), &request),
        Err(ProviderError::ProjectPolicyDenied("local_only"))
    );
    assert_eq!(server.request_count(), 0);
}

#[test]
fn model_consent_lifecycle_deduplicates_persists_and_keeps_constraints() {
    let temp = tempfile::tempdir().unwrap();
    let db_path = temp.path().join("catalog.db");
    let clock = Arc::new(FixedClock::new(1_767_225_600));
    let registry = Arc::new(CapabilityRegistry::open(&db_path, clock.clone()).unwrap());
    let (model_id, model_version) = fixture_model_id(ProviderKind::OpenAi);
    let capabilities = ModelCapabilities::fixture_for(ProviderKind::OpenAi);
    let descriptor = ModelDescriptor {
        provider: ProviderKind::OpenAi,
        account_id: "acct-1".into(),
        model_id: model_id.into(),
        model_version: model_version.into(),
        capabilities: capabilities.clone(),
    };
    let constraints = ProjectConstraints {
        project_id: "project-a".into(),
        local_only: false,
        allowed_providers: Some(vec![ProviderKind::OpenAi, ProviderKind::Anthropic]),
        pinned_model_id: Some(model_id.into()),
        pinned_model_version: Some(model_version.into()),
        spending_limit_eur: Some(5.0),
    };
    registry.set_project_constraints(&constraints).unwrap();
    let refresh = registry
        .apply_refresh(
            ProviderKind::OpenAi,
            "acct-1",
            "fixture",
            Ok(vec![descriptor.clone()]),
        )
        .unwrap();
    assert_eq!(refresh.new_notifications.len(), 1);
    assert_eq!(refresh.new_notifications[0].model_id, model_id);
    assert!(refresh.new_notifications[0].source.contains("fixture"));
    // Repeated refresh before any decision does not duplicate the notification.
    let repeated = registry
        .apply_refresh(
            ProviderKind::OpenAi,
            "acct-1",
            "fixture",
            Ok(vec![descriptor.clone()]),
        )
        .unwrap();
    assert!(repeated.new_notifications.is_empty());

    let server = FixtureServer::start(vec![
        FixtureResponse::sse(openai_responses_text_body()),
        FixtureResponse::sse(openai_responses_text_body()),
    ]);
    let adapter = ProviderAdapter::openai().with_base_url(server.base_url());
    let client = client_for(
        adapter.clone(),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    let request = fixture_request(ProviderKind::OpenAi, model_id, model_version);
    let context = CallContext::fixture("project-a", "acct-1");

    // No prompt call before consent.
    assert_eq!(
        client.call(&context, &request),
        Err(ProviderError::ConsentRequired)
    );
    assert_eq!(server.request_count(), 0);

    // Not now keeps the model unapproved and suppresses re-notification.
    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::NotNow,
        )
        .unwrap();
    assert_eq!(
        client.call(&context, &request),
        Err(ProviderError::ConsentRequired)
    );
    assert_eq!(server.request_count(), 0);
    let refresh_after_not_now = registry
        .apply_refresh(
            ProviderKind::OpenAi,
            "acct-1",
            "fixture",
            Ok(vec![descriptor.clone()]),
        )
        .unwrap();
    assert!(refresh_after_not_now.new_notifications.is_empty());

    // Decline persists across restart and successful later discovery refresh.
    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Declined,
        )
        .unwrap();
    drop(client);
    drop(registry);
    let reopened = Arc::new(CapabilityRegistry::open(&db_path, clock).unwrap());
    assert_eq!(
        reopened
            .consent_decision(ProviderKind::OpenAi, "acct-1", model_id, model_version)
            .unwrap(),
        Some(ConsentDecision::Declined)
    );
    let refresh_after_decline = reopened
        .apply_refresh(
            ProviderKind::OpenAi,
            "acct-1",
            "fixture",
            Ok(vec![descriptor.clone()]),
        )
        .unwrap();
    assert!(refresh_after_decline.new_notifications.is_empty());
    let client = client_for(
        adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        reopened.clone(),
        capabilities,
    );
    assert_eq!(
        client.call(&context, &request),
        Err(ProviderError::ConsentRequired)
    );
    assert_eq!(server.request_count(), 0);

    // Failed refresh is missing evidence, never an empty catalog.
    let failed = reopened
        .apply_refresh(
            ProviderKind::OpenAi,
            "acct-1",
            "fixture",
            Err("catalog endpoint unavailable".into()),
        )
        .unwrap();
    assert_eq!(
        failed.failed_reason.as_deref(),
        Some("catalog endpoint unavailable")
    );
    assert_eq!(failed.catalog_count, 1);
    assert_eq!(
        reopened
            .latest_snapshots(ProviderKind::OpenAi, "acct-1")
            .unwrap()
            .len(),
        1
    );

    // Later opt-in works and consumes exactly one call.
    reopened
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Enabled,
        )
        .unwrap();
    let events = client.call(&context, &request).unwrap();
    assert_eq!(text_of(&events), "Hello world");
    assert_eq!(server.request_count(), 1);
    // Enabling did not alter project restrictions, pinning or spending limits.
    assert_eq!(
        reopened.project_constraints("project-a").unwrap(),
        Some(constraints)
    );
    // A request for a different (unpinned) model is still denied by the pin.
    let mut other = request.clone();
    other.model_id = "other-model".into();
    assert_eq!(
        client.call(&context, &other),
        Err(ProviderError::PinnedModelMismatch)
    );
    assert_eq!(server.request_count(), 1);
    // New model version in the catalog needs a new consent decision.
    let mut new_version = descriptor;
    new_version.model_version = "2026-02".into();
    let new_refresh = reopened
        .apply_refresh(
            ProviderKind::OpenAi,
            "acct-1",
            "fixture",
            Ok(vec![new_version]),
        )
        .unwrap();
    assert_eq!(new_refresh.new_notifications.len(), 1);
    assert_eq!(new_refresh.new_notifications[0].model_version, "2026-02");
    assert!(!reopened.is_model_enabled(ProviderKind::OpenAi, "acct-1", model_id, "2026-02"));
}

#[test]
fn broker_credential_injection_redacts_echo_and_audit_is_secret_free() {
    let temp = tempfile::tempdir().unwrap();
    let registry = open_registry(&temp);
    let (model_id, model_version) = fixture_model_id(ProviderKind::OpenAi);
    let capabilities = ModelCapabilities::fixture_for(ProviderKind::OpenAi);
    registry
        .apply_refresh(
            ProviderKind::OpenAi,
            "acct-1",
            "fixture",
            Ok(vec![ModelDescriptor {
                provider: ProviderKind::OpenAi,
                account_id: "acct-1".into(),
                model_id: model_id.into(),
                model_version: model_version.into(),
                capabilities: capabilities.clone(),
            }]),
        )
        .unwrap();
    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Enabled,
        )
        .unwrap();

    let server = {
        let delta =
            format!(r#"{{"type":"response.output_text.delta","delta":"echo {CANARY_KEY}"}}"#);
        let body = sse_named_body(&[
            ("response.output_text.delta", delta.as_str()),
            (
                "response.completed",
                r#"{"type":"response.completed","response":{"id":"resp_broker","status":"completed","usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}}"#,
            ),
        ]);
        FixtureServer::start(vec![FixtureResponse::sse(body)])
    };
    let port = server.port();

    let fixed = Arc::new(FixedClock::new(1_767_225_600));
    struct SharedClock(Arc<FixedClock>);
    impl Clock for SharedClock {
        fn now_unix_seconds(&self) -> i64 {
            self.0.now_unix_seconds()
        }
    }
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(&fixed)));
    let audit_path = temp.path().join("audit.db");
    let audit = Arc::new(AuditLog::open(&audit_path, clock_dyn.clone()).unwrap());
    let vault_path = temp.path().join("vault.syn");
    let mut random = DeterministicRandom::new(31);
    let kdf = KdfParams::fixture(&mut random).unwrap();
    let mut vault = Vault::create(
        &vault_path,
        b"owner-pass",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .unwrap();
    vault
        .put_secret(
            "project-a",
            "provider-key",
            "provider_key",
            "Provider fixture key",
            CANARY_KEY.as_bytes(),
        )
        .unwrap();
    vault.unlock(b"owner-pass").unwrap();
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(Arc::clone(
        &fixed,
    )))));
    let broker = Arc::new(Broker::new(
        vault,
        approvals,
        Arc::clone(&audit),
        clock_dyn,
        Redactor::new([CANARY_KEY]).unwrap(),
    ));
    broker
        .store_grant(Grant {
            id: "grant-wp03".into(),
            credential_ref: "provider-key".into(),
            project_id: "project-a".into(),
            agent: "agent-fixture".into(),
            tool: "http".into(),
            operation: "generate".into(),
            target: TargetRule {
                allowed_hosts: vec!["127.0.0.1".into()],
                allowed_ports: vec![port],
                allowed_path_prefix: Some("/v1/".into()),
                allowed_resolved_ips: vec!["127.0.0.1".into()],
            },
            task_id: Some("task-fixture".into()),
            workflow: None,
            expires_at: None,
            one_time: true,
            approval_id: None,
            created_at: 1_767_225_600,
            revoked: false,
            consumed: false,
        })
        .unwrap();

    let adapter = ProviderAdapter::openai().with_base_url(server.base_url());
    let client = client_for(
        adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(BrokerCredentialSource::new(broker)),
        registry,
        capabilities,
    );
    let request = fixture_request(ProviderKind::OpenAi, model_id, model_version);
    let context = CallContext::fixture("project-a", "acct-1");
    let events = client.call(&context, &request).unwrap();
    let text = text_of(&events);
    assert!(text.contains("[REDACTED]"));
    assert!(!text.contains(CANARY_KEY));
    let serialized = event_json(&events);
    assert!(!serialized.contains(CANARY_KEY));
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].header("authorization"),
        Some(format!("Bearer {CANARY_KEY}").as_str())
    );

    // One-time grant is consumed atomically: second call denied before HTTP.
    assert!(matches!(
        client.call(&context, &request),
        Err(ProviderError::Credential(_))
    ));
    assert_eq!(server.request_count(), 1);

    let entries = audit.verify_chain().unwrap();
    assert!(entries.iter().any(|entry| entry.action == "credential_use"));
    let export = audit.export_verified().unwrap();
    assert!(!String::from_utf8_lossy(&export).contains(CANARY_KEY));
}

#[test]
fn broker_credential_split_across_tool_arguments_drops_the_call() {
    let temp = tempfile::tempdir().unwrap();
    let registry = open_registry(&temp);
    let (model_id, model_version) = fixture_model_id(ProviderKind::OpenAiCompatible);
    let mut capabilities = ModelCapabilities::fixture_for(ProviderKind::OpenAiCompatible);
    capabilities.streaming = true;
    registry
        .apply_refresh(
            ProviderKind::OpenAiCompatible,
            "acct-1",
            "fixture",
            Ok(vec![ModelDescriptor {
                provider: ProviderKind::OpenAiCompatible,
                account_id: "acct-1".into(),
                model_id: model_id.into(),
                model_version: model_version.into(),
                capabilities: capabilities.clone(),
            }]),
        )
        .unwrap();
    registry
        .decide_consent(
            ProviderKind::OpenAiCompatible,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Enabled,
        )
        .unwrap();

    let server = {
        let (head, tail) = CANARY_KEY.split_at(CANARY_KEY.len() / 2);
        let chunk = |value: serde_json::Value| value.to_string();
        let call = |name: &str, index: u64, arguments: String| {
            chunk(serde_json::json!({"choices": [{"delta": {"tool_calls": [
                {"index": index, "id": name, "function": {"name": name, "arguments": arguments}}
            ]}}]}))
        };
        let body = sse_data_body(&[
            call("leaking", 0, format!("{{\"goal\":\"{head}")).as_str(),
            call("leaking", 0, format!("{tail}\"}}")).as_str(),
            call("clean", 1, "{\"goal\":\"read the report\"}".into()).as_str(),
            r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            "[DONE]",
        ]);
        FixtureServer::start(vec![FixtureResponse::sse(body)])
    };
    let port = server.port();

    let fixed = Arc::new(FixedClock::new(1_767_225_600));
    struct SharedClock(Arc<FixedClock>);
    impl Clock for SharedClock {
        fn now_unix_seconds(&self) -> i64 {
            self.0.now_unix_seconds()
        }
    }
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(&fixed)));
    let audit_path = temp.path().join("audit.db");
    let audit = Arc::new(AuditLog::open(&audit_path, clock_dyn.clone()).unwrap());
    let vault_path = temp.path().join("vault.syn");
    let mut random = DeterministicRandom::new(31);
    let kdf = KdfParams::fixture(&mut random).unwrap();
    let mut vault = Vault::create(
        &vault_path,
        b"owner-pass",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .unwrap();
    vault
        .put_secret(
            "project-a",
            "provider-key",
            "provider_key",
            "Provider fixture key",
            CANARY_KEY.as_bytes(),
        )
        .unwrap();
    vault.unlock(b"owner-pass").unwrap();
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(Arc::clone(
        &fixed,
    )))));
    let broker = Arc::new(Broker::new(
        vault,
        approvals,
        Arc::clone(&audit),
        clock_dyn,
        Redactor::new([CANARY_KEY]).unwrap(),
    ));
    broker
        .store_grant(Grant {
            id: "grant-wp03".into(),
            credential_ref: "provider-key".into(),
            project_id: "project-a".into(),
            agent: "agent-fixture".into(),
            tool: "http".into(),
            operation: "generate".into(),
            target: TargetRule {
                allowed_hosts: vec!["127.0.0.1".into()],
                allowed_ports: vec![port],
                allowed_path_prefix: Some("/v1/".into()),
                allowed_resolved_ips: vec!["127.0.0.1".into()],
            },
            task_id: Some("task-fixture".into()),
            workflow: None,
            expires_at: None,
            one_time: true,
            approval_id: None,
            created_at: 1_767_225_600,
            revoked: false,
            consumed: false,
        })
        .unwrap();

    let adapter = ProviderAdapter::openai_compatible(server.base_url());
    let client = client_for(
        adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(BrokerCredentialSource::new(broker)),
        registry,
        capabilities,
    );
    let mut request = fixture_request(ProviderKind::OpenAiCompatible, model_id, model_version);
    request.effort = None;
    let context = CallContext::fixture("project-a", "acct-1");
    let events = client
        .call_streaming(&context, &request, &|| false, &mut |_| {})
        .unwrap();
    let names: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            NormalizedEvent::ToolCall { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["clean"]);
    assert!(!event_json(&events).contains(CANARY_KEY));
}

#[test]
fn broker_credential_source_midstream_abort_is_cancelled_without_leaking_the_canary() {
    let temp = tempfile::tempdir().unwrap();
    let adapter = ProviderAdapter::openai();
    let capabilities = declared_capabilities(&adapter);
    let (registry, model_id, model_version) =
        fixture_gate(&temp, ProviderKind::OpenAi, Some(capabilities.clone()));

    let server = {
        let delta = format!(
            r#"{{"type":"response.output_text.delta","output_index":0,"delta":"echo {CANARY_KEY}"}}"#
        );
        let frame1 = sse_named_body(&[("response.output_text.delta", delta.as_str())]);
        let rest = sse_named_body(&[(
            "response.completed",
            r#"{"type":"response.completed","response":{"id":"resp_broker","status":"completed","usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}}}"#,
        )]);
        FixtureServer::start(vec![FixtureResponse::stream_chunks(vec![
            (frame1, 0),
            (rest, 0),
        ])])
    };
    let port = server.port();

    let fixed = Arc::new(FixedClock::new(1_767_225_600));
    struct SharedClock(Arc<FixedClock>);
    impl Clock for SharedClock {
        fn now_unix_seconds(&self) -> i64 {
            self.0.now_unix_seconds()
        }
    }
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(&fixed)));
    let audit_path = temp.path().join("audit.db");
    let audit = Arc::new(AuditLog::open(&audit_path, clock_dyn.clone()).unwrap());
    let vault_path = temp.path().join("vault.syn");
    let mut random = DeterministicRandom::new(31);
    let kdf = KdfParams::fixture(&mut random).unwrap();
    let mut vault = Vault::create(
        &vault_path,
        b"owner-pass",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )
    .unwrap();
    vault
        .put_secret(
            "project-a",
            "provider-key",
            "provider_key",
            "Provider fixture key",
            CANARY_KEY.as_bytes(),
        )
        .unwrap();
    vault.unlock(b"owner-pass").unwrap();
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(Arc::clone(
        &fixed,
    )))));
    let broker = Arc::new(Broker::new(
        vault,
        approvals,
        Arc::clone(&audit),
        clock_dyn,
        Redactor::new([CANARY_KEY]).unwrap(),
    ));
    broker
        .store_grant(Grant {
            id: "grant-wp03-abort".into(),
            credential_ref: "provider-key".into(),
            project_id: "project-a".into(),
            agent: "agent-fixture".into(),
            tool: "http".into(),
            operation: "generate".into(),
            target: TargetRule {
                allowed_hosts: vec!["127.0.0.1".into()],
                allowed_ports: vec![port],
                allowed_path_prefix: Some("/v1/".into()),
                allowed_resolved_ips: vec!["127.0.0.1".into()],
            },
            task_id: Some("task-fixture".into()),
            workflow: None,
            expires_at: None,
            one_time: true,
            approval_id: None,
            created_at: 1_767_225_600,
            revoked: false,
            consumed: false,
        })
        .unwrap();

    let client = client_for(
        adapter.with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(BrokerCredentialSource::new(broker)),
        registry,
        capabilities,
    );
    let request = fixture_request(ProviderKind::OpenAi, &model_id, &model_version);
    let context = CallContext::fixture("project-a", "acct-1");
    let calls = AtomicUsize::new(0);
    let cancel = || calls.fetch_add(1, Ordering::SeqCst) >= 2;
    let events = client
        .call_with_cancel(&context, &request, &cancel)
        .unwrap();
    let text = text_of(&events);
    assert!(text.contains("echo [REDACTED]"));
    assert!(!text.contains(CANARY_KEY));
    assert!(done_of(&events).is_none());
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, NormalizedEvent::Usage { .. }))
    );
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Cancelled,
            ..
        })
    ));
    assert_eq!(server.request_count(), 1);
    let serialized = event_json(&events);
    assert!(!serialized.contains(CANARY_KEY));
    assert!(!serialized.contains("echo CANARY"));
    assert!(!String::from_utf8_lossy(&audit.export_verified().unwrap()).contains(CANARY_KEY));
    // The one-time grant was consumed by the aborted call.
    assert!(matches!(
        client.call(&context, &request),
        Err(ProviderError::Credential(_))
    ));
    assert_eq!(server.request_count(), 1);
}

#[test]
fn laya_and_jev_decision_contracts_are_distinct_and_never_grant_authority() {
    let temp = tempfile::tempdir().unwrap();
    let laya = DecisionAdapter::laya();
    let jev = DecisionAdapter::jev();
    assert_ne!(laya.base_url(), jev.base_url());
    assert_ne!(laya.auth_style(), jev.auth_style());
    assert_eq!(laya.provider(), ProviderKind::Laya);
    assert_eq!(jev.provider(), ProviderKind::Jev);

    let answers_json = json!({
        "model_version": "model-v1",
        "model": "decision-model",
        "answers": [
            {"id": "route", "type": "choice", "value": "escalate"},
            {"id": "confidence", "type": "score", "score": 0.92},
            {"id": "needs_review", "type": "noul", "value": true},
            {"id": "region", "type": "box", "box": [0.1, 0.2, 0.3, 0.4]}
        ],
        "usage": {"input_tokens": 42}
    });
    let request = sample_decision_request();
    let server = FixtureServer::start(vec![
        FixtureResponse::json(200, &answers_json),
        FixtureResponse::json(200, &answers_json),
    ]);

    // Laya fixture uses x-api-key and its own endpoint.
    let laya_adapter = laya.clone().with_base_url(server.base_url());
    let build = laya_adapter
        .build_http_request(&request, CANARY_KEY)
        .unwrap();
    assert_eq!(build.header_value("x-api-key"), Some(CANARY_KEY));
    assert!(build.header_value("authorization").is_none());
    let body: Value = serde_json::from_slice(&build.body).unwrap();
    assert_eq!(body["state"], request.state);
    assert_eq!(body["questions"].as_array().unwrap().len(), 4);
    assert_eq!(body["questions"][0]["type"], "choice");

    let jev_adapter = jev.clone().with_base_url(server.base_url());
    let build = jev_adapter
        .build_http_request(&request, CANARY_KEY)
        .unwrap();
    assert_eq!(
        build.header_value("authorization"),
        Some(format!("Bearer {CANARY_KEY}").as_str())
    );
    assert!(build.header_value("x-api-key").is_none());

    let registry = open_registry(&temp);
    let model_for = |kind: ProviderKind| -> (String, String) {
        let (model_id, version) = fixture_model_id(kind);
        (model_id.into(), version.into())
    };
    let (laya_model, laya_version) = model_for(ProviderKind::Laya);
    let (jev_model, jev_version) = model_for(ProviderKind::Jev);
    for (kind, model_id, version) in [
        (
            ProviderKind::Laya,
            laya_model.as_str(),
            laya_version.as_str(),
        ),
        (ProviderKind::Jev, jev_model.as_str(), jev_version.as_str()),
    ] {
        registry
            .apply_refresh(
                kind,
                "acct-1",
                "fixture",
                Ok(vec![ModelDescriptor {
                    provider: kind,
                    account_id: "acct-1".into(),
                    model_id: model_id.into(),
                    model_version: version.into(),
                    capabilities: ModelCapabilities::fixture_for(kind),
                }]),
            )
            .unwrap();
        registry
            .decide_consent(kind, "acct-1", model_id, version, ConsentDecision::Enabled)
            .unwrap();
    }
    let client = DecisionClient::new(
        laya_adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
    );
    let outcome = client
        .call(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &laya_model,
            &laya_version,
        )
        .unwrap();
    match &outcome {
        DecisionOutcome::Answers(result) => {
            assert_eq!(result.provider, ProviderKind::Laya);
            assert_eq!(result.model_version, "model-v1");
            assert_eq!(result.usage_input_tokens, Some(42));
            assert_eq!(result.usage_source, UsageSource::Reported);
            assert_eq!(result.answers.len(), 4);
            let score = result.answer("confidence").unwrap();
            assert!(matches!(
                score,
                DecisionAnswer::Score { score, .. } if (*score - 0.92).abs() < f64::EPSILON
            ));
            // A high score never creates permission.
            assert_eq!(score.effect(), DecisionEffect::None);
            assert_eq!(result.effect(), DecisionEffect::None);
            assert_eq!(outcome.effect(), DecisionEffect::None);
        }
        other => panic!("expected typed answers, got {other:?}"),
    }
    assert_eq!(server.requests()[0].path, "/v1/systemone");
    assert_eq!(server.requests()[0].header("x-api-key"), Some(CANARY_KEY));

    let jev_adapter = jev.with_base_url(server.base_url());
    let client = DecisionClient::new(
        jev_adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
    );
    let outcome = client
        .call(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &jev_model,
            &jev_version,
        )
        .unwrap();
    assert!(matches!(
        outcome,
        DecisionOutcome::Answers(DecisionResult {
            provider: ProviderKind::Jev,
            ..
        })
    ));
    assert_eq!(server.requests()[1].path, "/v1/systemone");
    assert_eq!(
        server.requests()[1].header("authorization"),
        Some(format!("Bearer {CANARY_KEY}").as_str())
    );

    // Invalid answer (choice outside options) falls back to rules explicitly.
    let invalid = json!({
        "model_version": "model-v1",
        "answers": [
            {"id": "route", "type": "choice", "value": "not-an-option"},
            {"id": "confidence", "type": "score", "score": 0.5},
            {"id": "needs_review", "type": "noul", "value": false},
            {"id": "region", "type": "box", "box": [0.0, 0.0, 1.0, 1.0]}
        ]
    });
    let invalid_server = FixtureServer::start(vec![FixtureResponse::json(200, &invalid)]);
    let client = DecisionClient::new(
        DecisionAdapter::laya().with_base_url(invalid_server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
    );
    let outcome = client
        .call(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &laya_model,
            &laya_version,
        )
        .unwrap();
    assert!(matches!(
        outcome,
        DecisionOutcome::FallbackToRules {
            kind: ErrorKind::Malformed,
            ..
        }
    ));

    // Provider outage yields an explicit rule fallback, not a silent swap.
    let outage_server = FixtureServer::start(vec![FixtureResponse::json(
        503,
        &json!({"error": {"type": "overloaded_error"}}),
    )]);
    let client = DecisionClient::new(
        DecisionAdapter::jev().with_base_url(outage_server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
    );
    let outcome = client
        .call(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &jev_model,
            &jev_version,
        )
        .unwrap();
    assert!(matches!(
        outcome,
        DecisionOutcome::FallbackToRules {
            kind: ErrorKind::ServerError,
            ..
        }
    ));
}

#[test]
fn request_bodies_reflect_provider_specific_shapes() {
    let mut request = sample_request("model-x", "1");
    request.tools = vec![impkeeper_providers::contract::ToolSpec {
        name: "read_file".into(),
        description: "Read a file".into(),
        schema: json!({"type": "object"}),
    }];
    request.response_format = ResponseFormat::JsonSchema {
        name: "answer".into(),
        schema: json!({"type": "object", "properties": {"line": {"type": "integer"}}}),
    };
    request.effort = Some(Effort::High);
    request.max_output_tokens = Some(512);

    let openai = ProviderAdapter::openai();
    let http = openai.build_http_request(&request, Some("secret")).unwrap();
    assert_eq!(http.path, "/v1/responses");
    let body: Value = serde_json::from_slice(&http.body).unwrap();
    assert_eq!(body["reasoning"]["effort"], "high");
    assert_eq!(body["text"]["format"]["type"], "json_schema");
    assert_eq!(body["tools"][0]["name"], "read_file");

    let anthropic = ProviderAdapter::anthropic();
    let http = anthropic
        .build_http_request(&request, Some("secret"))
        .unwrap();
    assert_eq!(http.path, "/v1/messages");
    assert_eq!(http.header_value("anthropic-version"), Some("2023-06-01"));
    let body: Value = serde_json::from_slice(&http.body).unwrap();
    assert_eq!(body["output_config"]["effort"], "high");
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");

    request.response_format = ResponseFormat::JsonObject;
    request.effort = Some(Effort::Adaptive);
    let gemini = ProviderAdapter::gemini();
    let http = gemini.build_http_request(&request, Some("secret")).unwrap();
    assert!(
        http.path
            .starts_with("/v1beta/models/model-x:streamGenerateContent")
    );
    let body: Value = serde_json::from_slice(&http.body).unwrap();
    assert_eq!(
        body["generationConfig"]["responseMimeType"],
        "application/json"
    );
    assert!(body["generationConfig"].get("thinkingConfig").is_none());
    assert_eq!(
        body["tools"][0]["functionDeclarations"][0]["name"],
        "read_file"
    );

    let deepseek = ProviderAdapter::deepseek();
    let http = deepseek
        .build_http_request(&request, Some("secret"))
        .unwrap();
    assert_eq!(http.path, "/chat/completions");
    let body: Value = serde_json::from_slice(&http.body).unwrap();
    assert_eq!(body["response_format"]["type"], "json_object");

    let ollama = ProviderAdapter::ollama_local();
    let http = ollama.build_http_request(&request, None).unwrap();
    assert_eq!(http.path, "/api/chat");
    let body: Value = serde_json::from_slice(&http.body).unwrap();
    assert_eq!(body["format"], "json");
    assert_eq!(body["options"]["num_predict"], 512);

    // Every provider role round-trips through request validation helpers.
    assert_eq!(
        impkeeper_providers::adapters::message_role_name(
            &impkeeper_providers::contract::Message::new(Role::System, "s")
        ),
        "system"
    );
}

#[test]
fn normalized_event_metadata_fields_are_stable() {
    // Ensures fixture test helper types stay compatible with BTreeMap metadata.
    let request = ProviderRequest {
        project_id: "p".into(),
        task_id: "t".into(),
        model_id: "m".into(),
        model_version: "1".into(),
        messages: vec![impkeeper_providers::contract::Message::new(
            Role::User,
            "hi",
        )],
        tools: vec![],
        response_format: ResponseFormat::Text,
        modalities: vec![Modality::Text],
        max_output_tokens: None,
        stream: true,
        effort: None,
        metadata: BTreeMap::from([("trace".into(), "value".into())]),
    };
    assert!(request.metadata.contains_key("trace"));
    assert_eq!(impkeeper_providers::PROVIDER_CONTRACT_VERSION, 9);
}

fn b64url_no_pad(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut index = 0;
    while index < bytes.len() {
        let chunk = &bytes[index..(index + 3).min(bytes.len())];
        let mut buffer = [0u8; 3];
        buffer[..chunk.len()].copy_from_slice(chunk);
        let value =
            (u32::from(buffer[0]) << 16) | (u32::from(buffer[1]) << 8) | u32::from(buffer[2]);
        let chars = match chunk.len() {
            3 => 4,
            2 => 3,
            _ => 2,
        };
        for position in 0..chars {
            let shift = 18 - 6 * position;
            out.push(TABLE[((value >> shift) & 0x3f) as usize] as char);
        }
        index += 3;
    }
    out
}

#[test]
fn experimental_subscription_adapters_carry_identity_and_require_opt_in() {
    use impkeeper_providers::adapters::{AuthStyle, WireFamily};

    let payload = br#"{"exp":1767229200,"https://api.openai.com/auth":{"chatgpt_account_id":"acct-1","chatgpt_data_residency":"de"}}"#;
    let jwt = format!("eyJhbGciOiJub25lIn0.{}.sig", b64url_no_pad(payload));

    let openai = ProviderAdapter::openai_subscription();
    assert_eq!(openai.kind(), ProviderKind::OpenAi);
    assert_eq!(openai.family(), WireFamily::OpenAiResponses);
    assert_eq!(openai.base_url(), "https://chatgpt.com/backend-api/codex");
    assert_eq!(openai.auth_style(), AuthStyle::Bearer);
    assert_eq!(openai.route_class(), RouteClass::Experimental);
    assert!(
        openai
            .experimental_notice()
            .expect("notice")
            .contains("experimental")
    );
    assert!(
        openai
            .permission_status()
            .contains("restricted_experimental")
    );
    assert!(!openai.supports_route());
    assert!(!openai.experimental_opt_in());
    assert!(
        openai
            .clone()
            .with_experimental_opt_in(true)
            .supports_route()
    );
    let (model_id, model_version) = fixture_model_id(ProviderKind::OpenAi);
    assert_eq!(
        openai.endpoint(model_id).expect("endpoint").path,
        "/backend-api/codex/responses"
    );
    let request = fixture_request(ProviderKind::OpenAi, model_id, model_version);
    let http = openai
        .build_http_request(&request, Some(&jwt))
        .expect("http");
    let header = |name: &str| {
        http.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(
        header("Authorization"),
        Some(format!("Bearer {jwt}").as_str())
    );
    assert_eq!(header("originator"), Some("synapbench"));
    assert_eq!(header("User-Agent"), Some("SynapBench/0.1"));
    assert_eq!(header("ChatGPT-Account-ID"), Some("acct-1"));
    assert_eq!(header("x-openai-internal-codex-residency"), Some("de"));
    let opaque = openai
        .build_http_request(&request, Some("opaque-token"))
        .expect("http");
    assert!(
        opaque
            .headers
            .iter()
            .all(|(name, _)| !name.eq_ignore_ascii_case("ChatGPT-Account-ID"))
    );

    let anthropic = ProviderAdapter::anthropic_subscription();
    assert_eq!(anthropic.kind(), ProviderKind::Anthropic);
    assert_eq!(anthropic.family(), WireFamily::AnthropicMessages);
    assert_eq!(anthropic.base_url(), "https://api.anthropic.com");
    assert_eq!(anthropic.auth_style(), AuthStyle::Bearer);
    assert_eq!(anthropic.route_class(), RouteClass::Experimental);
    assert!(
        anthropic
            .permission_status()
            .contains("restricted_experimental")
    );
    let (a_model, a_version) = fixture_model_id(ProviderKind::Anthropic);
    assert_eq!(
        anthropic.endpoint(a_model).expect("endpoint").path,
        "/v1/messages"
    );
    let a_request = fixture_request(ProviderKind::Anthropic, a_model, a_version);
    let a_http = anthropic
        .build_http_request(&a_request, Some("sk-ant-oat01-token"))
        .expect("http");
    let a_header = |name: &str| {
        a_http
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(a_header("Authorization"), Some("Bearer sk-ant-oat01-token"));
    assert_eq!(a_header("x-api-key"), None);
    assert_eq!(a_header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(
        a_header("anthropic-beta"),
        Some("claude-code-20250219,oauth-2025-04-20")
    );
    assert_eq!(
        a_header("user-agent"),
        Some("claude-code/2.1.332 (external, cli)")
    );
    assert_eq!(a_header("x-app"), Some("cli"));

    // Codex backend wire identity: `instructions`, `store: false` and typed
    // input parts; the official OpenAI Responses route keeps the string
    // content shorthand.
    let codex_body: serde_json::Value = serde_json::from_slice(&http.body).expect("codex body");
    assert_eq!(
        codex_body["instructions"],
        serde_json::json!(impkeeper_providers::subscription::CODEX_BACKEND_INSTRUCTIONS)
    );
    assert_eq!(codex_body["store"], false);
    let codex_input = codex_body["input"].as_array().expect("input array");
    assert!(!codex_input.is_empty());
    assert!(
        codex_input.iter().all(|item| {
            item["content"].is_array()
                && item["content"][0]["type"] == "input_text"
                && item["content"][0]["text"].is_string()
        }),
        "codex input content must be typed input_text parts"
    );

    // Claude Code OAuth identity: the system field opens with the Claude Code
    // system block.
    let anthropic_body: serde_json::Value =
        serde_json::from_slice(&a_http.body).expect("anthropic body");
    assert_eq!(anthropic_body["system"][0]["type"], "text");
    assert_eq!(
        anthropic_body["system"][0]["text"],
        serde_json::json!(impkeeper_providers::subscription::CLAUDE_CODE_SYSTEM_PREFIX)
    );

    // Provider client: experimental opt-in is required from both the adapter
    // and the per-account runtime gate before any transport call.
    let temp = tempfile::tempdir().unwrap();
    let registry = open_registry(&temp);
    registry
        .apply_refresh(
            ProviderKind::OpenAi,
            "acct-1",
            "fixture",
            Ok(vec![ModelDescriptor {
                provider: ProviderKind::OpenAi,
                account_id: "acct-1".into(),
                model_id: model_id.into(),
                model_version: model_version.into(),
                capabilities: ModelCapabilities::fixture_for(ProviderKind::OpenAi),
            }]),
        )
        .unwrap();
    registry
        .decide_consent(
            ProviderKind::OpenAi,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Enabled,
        )
        .unwrap();
    registry
        .register_account_route(
            ProviderKind::OpenAi,
            "acct-1",
            RouteClass::Experimental,
            false,
            "restricted_experimental",
        )
        .unwrap();

    let server = FixtureServer::start(vec![
        FixtureResponse::sse(openai_responses_text_body()),
        FixtureResponse::sse(openai_responses_text_body()),
    ]);
    let capabilities = ModelCapabilities::fixture_for(ProviderKind::OpenAi);
    let ctx = CallContext::fixture("project-a", "acct-1");

    let plain = ProviderAdapter::openai_subscription().with_base_url(server.base_url());
    let client = client_for(
        plain,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    assert!(matches!(
        client.call(&ctx, &request),
        Err(ProviderError::ExperimentalOptInRequired)
    ));
    assert_eq!(server.request_count(), 0);

    let opted_adapter = ProviderAdapter::openai_subscription()
        .with_base_url(server.base_url())
        .with_experimental_opt_in(true);
    let client = client_for(
        opted_adapter.clone(),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    assert!(matches!(
        client.call(&ctx, &request),
        Err(ProviderError::ExperimentalOptInRequired)
    ));
    assert_eq!(server.request_count(), 0);

    registry
        .set_experimental_opt_in(
            ProviderKind::OpenAi,
            "acct-1",
            RouteClass::Experimental,
            true,
        )
        .unwrap();
    let client = client_for(
        opted_adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let events = client.call(&ctx, &request).expect("call");
    assert!(done_of(&events).is_some());
    assert_eq!(server.request_count(), 1);
    let captured = server.requests();
    assert_eq!(captured[0].path, "/responses");
    assert_eq!(
        captured[0].header("authorization"),
        Some(format!("Bearer {CANARY_KEY}").as_str())
    );
    assert_eq!(captured[0].header("originator"), Some("synapbench"));
    assert_eq!(captured[0].header("x-app"), None);
}

#[test]
fn gemini_antigravity_cloudcode_envelope_wrapped_stream_and_opt_in_gate() {
    use impkeeper_providers::adapters::{AuthStyle, WireFamily};
    use impkeeper_providers::transport::HttpResponse;

    let adapter = ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project");
    assert_eq!(adapter.kind(), ProviderKind::Gemini);
    assert_eq!(adapter.family(), WireFamily::GeminiCloudCode);
    assert_eq!(adapter.base_url(), "https://cloudcode-pa.googleapis.com");
    assert_eq!(adapter.auth_style(), AuthStyle::Bearer);
    assert_eq!(adapter.route_class(), RouteClass::Experimental);
    assert!(
        adapter
            .experimental_notice()
            .expect("notice")
            .contains("experimental")
    );
    assert!(
        adapter
            .permission_status()
            .contains("restricted_experimental")
    );
    assert!(!adapter.supports_route());
    assert!(
        adapter
            .clone()
            .with_experimental_opt_in(true)
            .supports_route()
    );
    let (model_id, model_version) = fixture_model_id(ProviderKind::Gemini);
    assert_eq!(
        adapter.endpoint(model_id).expect("endpoint").path,
        "/v1internal:streamGenerateContent?alt=sse"
    );
    let mut request = fixture_request(ProviderKind::Gemini, model_id, model_version);
    request.max_output_tokens = Some(16);
    let http = adapter
        .build_http_request(&request, Some(CANARY_KEY))
        .expect("http");
    let header = |name: &str| {
        http.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(
        header("Authorization"),
        Some(format!("Bearer {CANARY_KEY}").as_str())
    );
    assert_eq!(header("User-Agent"), Some("antigravity/cli/1.5.18"));
    assert_eq!(header("Accept"), Some("text/event-stream"));
    assert_eq!(header("Content-Type"), Some("application/json"));
    assert_eq!(header("x-goog-api-client"), None);
    assert_eq!(header("Client-Metadata"), None);
    let body: Value = serde_json::from_slice(&http.body).expect("body json");
    let keys = body
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>();
    assert_eq!(keys.len(), 6);
    for key in [
        "project",
        "model",
        "request",
        "requestType",
        "userAgent",
        "requestId",
    ] {
        assert!(body.get(key).is_some(), "missing {key}");
    }
    assert_eq!(body["project"], "fixture-cloud-project");
    assert_eq!(body["model"], model_id);
    assert_eq!(body["requestType"], "agent");
    assert_eq!(body["userAgent"], "antigravity");
    assert_eq!(body["request"]["generationConfig"]["maxOutputTokens"], 16);
    assert_eq!(body["request"]["contents"][0]["role"], "user");
    assert!(
        body["request"]["contents"][0]["parts"][0]["text"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
    );
    let request_id = body["requestId"].as_str().expect("request id");
    assert!(!request_id.is_empty() && request_id.len() <= 96);
    assert!(
        request_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    );
    // The request id is deterministic for the same request; another task id
    // yields another request id.
    let again = adapter
        .build_http_request(&request, Some(CANARY_KEY))
        .expect("http again");
    let again_body: Value = serde_json::from_slice(&again.body).expect("body json");
    assert_eq!(again_body["requestId"], body["requestId"]);
    let mut other = fixture_request(ProviderKind::Gemini, model_id, model_version);
    other.task_id = "other-task".into();
    other.max_output_tokens = Some(16);
    let other_http = adapter
        .build_http_request(&other, Some(CANARY_KEY))
        .expect("http other");
    let other_body: Value = serde_json::from_slice(&other_http.body).expect("body json");
    assert_ne!(other_body["requestId"], body["requestId"]);
    // An invalid or absent project id fails closed before any request is built.
    for bad in ["", "bad project", &"a".repeat(65)] {
        let invalid = ProviderAdapter::gemini_antigravity_subscription(bad);
        assert!(matches!(
            invalid.endpoint(model_id),
            Err(impkeeper_providers::adapters::AdapterError::InvalidProject)
        ));
        assert!(matches!(
            invalid.build_http_request(&request, Some(CANARY_KEY)),
            Err(impkeeper_providers::adapters::AdapterError::InvalidProject)
        ));
    }

    let sse = |body: String| HttpResponse {
        status: 200,
        headers: vec![("Content-Type".into(), "text/event-stream".into())],
        body: body.into_bytes(),
        truncated: false,
    };
    let wrapped = sse(
        [
            r#"data: {"response":{"responseId":"resp-cloud-1","candidates":[{"content":{"parts":[{"text":"Hel"}]}}]}}"#,
            "",
            r#"data: {"response":{"responseId":"resp-cloud-1","candidates":[{"content":{"parts":[{"text":"lo","thought":true},{"text":" answer"}]}}]}}"#,
            "",
            r#"data: {"response":{"candidates":[{"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":2,"totalTokenCount":14}}}"#,
            "",
        ]
        .join("\n"),
    );
    let events = adapter.parse_response(&wrapped);
    assert_eq!(text_of(&events), "Hel answer");
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ReasoningDelta { text } if text == "lo"
    )));
    // Reasoning text is persisted only as a presence marker.
    let persisted = events
        .iter()
        .filter_map(|event| match event {
            NormalizedEvent::ReasoningDelta { .. } => Some(event.persistable_payload()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].get("present"), Some(&json!(true)));
    assert!(persisted[0].to_string().find("text").is_none());
    let done = done_of(&events).expect("done");
    assert!(matches!(
        done,
        NormalizedEvent::Done { stop_reason, provider_request_id }
            if stop_reason == "stop"
                && provider_request_id.as_deref() == Some("resp-cloud-1")
    ));
    let usage = usage_of(&events).expect("usage");
    assert!(matches!(
        usage,
        NormalizedEvent::Usage {
            input_tokens: Some(12),
            output_tokens: Some(2),
            total_tokens: Some(14),
            ..
        }
    ));

    // Direct (unwrapped) Gemini chunk is accepted as well.
    let direct = sse(
        [
            r#"data: {"candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"MAX_TOKENS"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":1,"totalTokenCount":4}}"#,
            "",
        ]
        .join("\n"),
    );
    let direct_events = adapter.parse_response(&direct);
    assert_eq!(text_of(&direct_events), "ok");
    assert!(matches!(
        done_of(&direct_events),
        Some(NormalizedEvent::Done { stop_reason, .. }) if stop_reason == "length"
    ));

    // Fail-closed stream paths: malformed JSON, duplicate keys, unexpected
    // envelope, error frame and a stream without a terminal finish reason.
    let malformed = sse("data: {not json\n\n".into());
    let events = adapter.parse_response(&malformed);
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    assert!(done_of(&events).is_none());
    let duplicate = sse(r#"data: {"response":{"responseId":"a","responseId":"b"}}"#.to_string());
    assert!(matches!(
        error_of(&adapter.parse_response(&duplicate)),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    let unexpected = sse(r#"data: {"traceId":"t-1"}"#.to_string());
    assert!(matches!(
        error_of(&adapter.parse_response(&unexpected)),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    let error_frame = sse(
        r#"data: {"error":{"code":429,"status":"RESOURCE_EXHAUSTED","message":"canary echo"}}"#
            .to_string(),
    );
    let events = adapter.parse_response(&error_frame);
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::QuotaExhausted,
            ..
        })
    ));
    assert!(!event_json(&events).contains("canary echo"));
    let partial = sse(
        r#"data: {"response":{"candidates":[{"content":{"parts":[{"text":"ok"}]}}]}}"#.to_string(),
    );
    assert!(matches!(
        error_of(&adapter.parse_response(&partial)),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Disconnected,
            ..
        })
    ));
    // HTTP status classification of the Cloud Code route.
    let http_error = |status: u16, body: &str| HttpResponse {
        status,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
        truncated: false,
    };
    assert!(matches!(
        error_of(&adapter.parse_response(&http_error(
            429,
            r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED"}}"#
        ))),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::QuotaExhausted,
            ..
        })
    ));
    assert!(matches!(
        error_of(&adapter.parse_response(&http_error(401, r#"{"error":"unauthorized"}"#))),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::AuthExpired,
            ..
        })
    ));
    assert!(matches!(
        error_of(&adapter.parse_response(&http_error(403, r#"{"error":"blocked"}"#))),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::AuthRevoked,
            ..
        })
    ));
    assert!(matches!(
        error_of(&adapter.parse_response(&http_error(500, r#"{"error":"internal"}"#))),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::ServerError,
            ..
        })
    ));
    assert!(matches!(
        error_of(&adapter.parse_response(&http_error(404, r#"{"error":"not found"}"#))),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::InvalidRequest,
            ..
        })
    ));
    // A bare/other HTTP 429 stays rate_limited on the Cloud Code route.
    assert!(matches!(
        error_of(&adapter.parse_response(&http_error(429, "<html>too many requests</html>"))),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::RateLimited,
            ..
        })
    ));
    // The official Gemini route keeps the shared HTTP classification
    // unchanged for the same Google error body.
    let official = ProviderAdapter::gemini();
    let official_response = HttpResponse {
        status: 429,
        headers: Vec::new(),
        body: br#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED"}}"#.to_vec(),
        truncated: false,
    };
    assert!(matches!(
        error_of(&official.parse_response(&official_response)),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::RateLimited,
            ..
        })
    ));
    // finishReason safety class maps to content_filter.
    let filtered = sse(
        r#"data: {"response":{"candidates":[{"content":{"parts":[]},"finishReason":"SAFETY"}]}}"#
            .to_string(),
    );
    assert!(matches!(
        done_of(&adapter.parse_response(&filtered)),
        Some(NormalizedEvent::Done { stop_reason, .. }) if stop_reason == "content_filter"
    ));
    // In-stream Google error status/code names map to the documented kinds.
    for (frame, expected) in [
        (
            r#"data: {"error":{"code":401,"status":"UNAUTHENTICATED"}}"#,
            ErrorKind::AuthExpired,
        ),
        (
            r#"data: {"error":{"code":403,"status":"PERMISSION_DENIED"}}"#,
            ErrorKind::AuthRevoked,
        ),
        (
            r#"data: {"error":{"code":404,"status":"NOT_FOUND"}}"#,
            ErrorKind::InvalidRequest,
        ),
        (r#"data: {"error":{"code":429}}"#, ErrorKind::QuotaExhausted),
    ] {
        let events = adapter.parse_response(&sse(format!("{frame}\n\n")));
        assert!(
            matches!(error_of(&events), Some(NormalizedEvent::Error { kind, .. }) if *kind == expected),
            "frame {frame}"
        );
    }

    // The experimental route requires both adapter and runtime-gate opt-in.
    let temp = tempfile::tempdir().unwrap();
    let registry = open_registry(&temp);
    let capabilities = ModelCapabilities::fixture_for(ProviderKind::Gemini);
    registry
        .apply_refresh(
            ProviderKind::Gemini,
            "acct-1",
            "fixture",
            Ok(vec![ModelDescriptor {
                provider: ProviderKind::Gemini,
                account_id: "acct-1".into(),
                model_id: model_id.into(),
                model_version: model_version.into(),
                capabilities: capabilities.clone(),
            }]),
        )
        .expect("refresh");
    registry
        .decide_consent(
            ProviderKind::Gemini,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Enabled,
        )
        .expect("consent");
    registry
        .register_account_route(
            ProviderKind::Gemini,
            "acct-1",
            RouteClass::Experimental,
            false,
            "restricted_experimental",
        )
        .expect("route");
    let server = FixtureServer::start(vec![
        FixtureResponse::sse(
            [
                r#"data: {"response":{"responseId":"resp-cloud-1","candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":1,"totalTokenCount":4}}}"#,
                "",
            ]
            .join("\n"),
        ),
        FixtureResponse::sse(
            [
                r#"data: {"response":{"responseId":"resp-cloud-2","candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":1,"totalTokenCount":4}}}"#,
                "",
            ]
            .join("\n"),
        ),
    ]);
    let ctx = CallContext::fixture("project-a", "acct-1");
    let plain = ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project")
        .with_base_url(server.base_url());
    let client = client_for(
        plain.clone(),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    assert!(matches!(
        client.call(&ctx, &request),
        Err(ProviderError::ExperimentalOptInRequired)
    ));
    assert_eq!(server.request_count(), 0);
    let opted = adapter
        .clone()
        .with_base_url(server.base_url())
        .with_experimental_opt_in(true);
    let client = client_for(
        opted.clone(),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry.clone(),
        capabilities.clone(),
    );
    assert!(matches!(
        client.call(&ctx, &request),
        Err(ProviderError::ExperimentalOptInRequired)
    ));
    assert_eq!(server.request_count(), 0);
    registry
        .set_experimental_opt_in(
            ProviderKind::Gemini,
            "acct-1",
            RouteClass::Experimental,
            true,
        )
        .expect("opt-in");
    let client = client_for(
        opted,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let events = client.call(&ctx, &request).expect("call");
    assert!(done_of(&events).is_some());
    assert_eq!(server.request_count(), 1);
    let captured = server.requests();
    assert_eq!(
        captured[0].path,
        "/v1internal:streamGenerateContent?alt=sse"
    );
    assert_eq!(
        captured[0].header("authorization"),
        Some(format!("Bearer {CANARY_KEY}").as_str())
    );
}

fn non_streaming_request(
    kind: ProviderKind,
    adapter: &ProviderAdapter,
) -> (ProviderRequest, String) {
    let (model_id, model_version) = fixture_model_id(kind);
    let mut request = fixture_request(kind, model_id, model_version);
    request.stream = false;
    let _ = adapter;
    (request, model_id.to_string())
}

fn json_response(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: body.as_bytes().to_vec(),
        truncated: false,
    }
}

fn header_of(request: &impkeeper_providers::transport::HttpRequest, name: &str) -> Option<String> {
    request
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

#[test]
fn non_streaming_requests_build_stream_false_bodies_and_generate_endpoints() {
    // OpenAI Responses keeps its endpoint and sends stream=false.
    let openai = ProviderAdapter::openai();
    let (request, model_id) = non_streaming_request(ProviderKind::OpenAi, &openai);
    let http = openai
        .build_http_request(&request, Some(CANARY_KEY))
        .expect("openai http");
    assert_eq!(http.path, "/v1/responses");
    let body: Value = serde_json::from_slice(&http.body).expect("body");
    assert_eq!(body["stream"], json!(false));
    assert_eq!(body["model"], json!(model_id));
    assert_eq!(
        openai.endpoint_for(&model_id, false).unwrap().path,
        "/v1/responses"
    );

    // OpenAI Chat drops stream_options and carries stream=false.
    let deepseek = ProviderAdapter::deepseek();
    let (request, model_id) = non_streaming_request(ProviderKind::DeepSeek, &deepseek);
    let http = deepseek
        .build_http_request(&request, Some(CANARY_KEY))
        .expect("deepseek http");
    assert_eq!(http.path, "/chat/completions");
    let body: Value = serde_json::from_slice(&http.body).expect("body");
    assert_eq!(body["stream"], json!(false));
    assert!(body.get("stream_options").is_none());
    assert_eq!(
        deepseek.endpoint_for(&model_id, false).unwrap().path,
        "/chat/completions"
    );
    let mut streaming = request.clone();
    streaming.stream = true;
    let streaming_body: Value = serde_json::from_slice(
        &deepseek
            .build_http_request(&streaming, Some(CANARY_KEY))
            .expect("streaming http")
            .body,
    )
    .expect("body");
    assert_eq!(streaming_body["stream"], json!(true));
    assert_eq!(
        streaming_body["stream_options"]["include_usage"],
        json!(true)
    );

    // Anthropic Messages sends stream=false on the same endpoint.
    let anthropic = ProviderAdapter::anthropic();
    let (request, _) = non_streaming_request(ProviderKind::Anthropic, &anthropic);
    let http = anthropic
        .build_http_request(&request, Some(CANARY_KEY))
        .expect("anthropic http");
    assert_eq!(http.path, "/v1/messages");
    let body: Value = serde_json::from_slice(&http.body).expect("body");
    assert_eq!(body["stream"], json!(false));

    // Official Gemini switches from streamGenerateContent?alt=sse to generateContent.
    let gemini = ProviderAdapter::gemini();
    let (request, model_id) = non_streaming_request(ProviderKind::Gemini, &gemini);
    let http = gemini
        .build_http_request(&request, Some(CANARY_KEY))
        .expect("gemini http");
    assert_eq!(
        http.path,
        format!("/v1beta/models/{model_id}:generateContent")
    );
    assert_eq!(
        gemini.endpoint_for(&model_id, true).unwrap().path,
        format!("/v1beta/models/{model_id}:streamGenerateContent?alt=sse")
    );
    let body: Value = serde_json::from_slice(&http.body).expect("body");
    assert!(body.get("stream").is_none());

    // Cloud Code switches to /v1internal:generateContent with a JSON Accept header.
    let cloudcode = ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project");
    let (request, model_id) = non_streaming_request(ProviderKind::Gemini, &cloudcode);
    let http = cloudcode
        .build_http_request(&request, Some(CANARY_KEY))
        .expect("cloudcode http");
    assert_eq!(http.path, "/v1internal:generateContent");
    assert_eq!(
        header_of(&http, "Accept").as_deref(),
        Some("application/json")
    );
    assert_eq!(
        cloudcode.endpoint_for(&model_id, true).unwrap().path,
        "/v1internal:streamGenerateContent?alt=sse"
    );
    let mut streaming = request.clone();
    streaming.stream = true;
    let streaming = cloudcode
        .build_http_request(&streaming, Some(CANARY_KEY))
        .expect("cloudcode streaming http");
    assert_eq!(
        header_of(&streaming, "Accept").as_deref(),
        Some("text/event-stream")
    );

    // Local Ollama sends stream=false.
    let ollama = ProviderAdapter::ollama_local();
    let (request, _) = non_streaming_request(ProviderKind::OllamaLocal, &ollama);
    let http = ollama
        .build_http_request(&request, None)
        .expect("ollama http");
    assert_eq!(http.path, "/api/chat");
    let body: Value = serde_json::from_slice(&http.body).expect("body");
    assert_eq!(body["stream"], json!(false));
}

#[test]
fn non_streaming_responses_normalize_like_streams() {
    // OpenAI Chat: text, reasoning marker, tool call and reported usage.
    let chat = ProviderAdapter::deepseek();
    let (request, _) = non_streaming_request(ProviderKind::DeepSeek, &chat);
    let response = json_response(
        200,
        r#"{"id":"chatcmpl-1","choices":[{"message":{"role":"assistant","content":"hello","reasoning_content":"think","tool_calls":[{"id":"call_1","type":"function","function":{"name":"report","arguments":"{\"path\":\"a.txt\"}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":14}}"#,
    );
    let events = chat.parse_response_for_request(&request, &response);
    assert_eq!(text_of(&events), "hello");
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ReasoningDelta { text } if text == "think"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ToolCall { id, name, arguments_json }
            if id == "call_1" && name == "report" && arguments_json == &json!({"path":"a.txt"})
    )));
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, provider_request_id })
            if stop_reason == "tool_use" && provider_request_id.as_deref() == Some("chatcmpl-1")
    ));
    assert!(matches!(
        usage_of(&events),
        Some(NormalizedEvent::Usage {
            input_tokens: Some(10),
            output_tokens: Some(4),
            total_tokens: Some(14),
            source: UsageSource::Reported,
            ..
        })
    ));
    assert_eq!(events.iter().filter(|event| event.is_terminal()).count(), 1);

    // OpenAI Responses: message text, function call, reasoning summary.
    let openai = ProviderAdapter::openai();
    let (request, _) = non_streaming_request(ProviderKind::OpenAi, &openai);
    let response = json_response(
        200,
        r#"{"id":"resp-1","status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"answer"}]},{"type":"function_call","call_id":"fc_1","name":"lookup","arguments":"{\"q\":1}"},{"type":"reasoning","summary":[{"type":"summary_text","text":"hmm"}]}],"usage":{"input_tokens":5,"output_tokens":3,"total_tokens":8}}"#,
    );
    let events = openai.parse_response_for_request(&request, &response);
    assert_eq!(text_of(&events), "answer");
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ToolCall { id, name, arguments_json }
            if id == "fc_1" && name == "lookup" && arguments_json == &json!({"q":1})
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ReasoningDelta { text } if text == "hmm"
    )));
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, provider_request_id })
            if stop_reason == "tool_use" && provider_request_id.as_deref() == Some("resp-1")
    ));
    assert!(matches!(
        usage_of(&events),
        Some(NormalizedEvent::Usage {
            input_tokens: Some(5),
            output_tokens: Some(3),
            total_tokens: Some(8),
            ..
        })
    ));

    // Anthropic: text, thinking and tool_use blocks with calculated total.
    let anthropic = ProviderAdapter::anthropic();
    let (request, _) = non_streaming_request(ProviderKind::Anthropic, &anthropic);
    let response = json_response(
        200,
        r#"{"type":"message","id":"msg_1","role":"assistant","content":[{"type":"text","text":"hi"},{"type":"thinking","thinking":"deep"},{"type":"tool_use","id":"toolu_1","name":"search","input":{"q":"x"}}],"stop_reason":"tool_use","usage":{"input_tokens":7,"output_tokens":2}}"#,
    );
    let events = anthropic.parse_response_for_request(&request, &response);
    assert_eq!(text_of(&events), "hi");
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ReasoningDelta { text } if text == "deep"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ToolCall { id, name, arguments_json }
            if id == "toolu_1" && name == "search" && arguments_json == &json!({"q":"x"})
    )));
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, provider_request_id })
            if stop_reason == "tool_use" && provider_request_id.as_deref() == Some("msg_1")
    ));
    assert!(matches!(
        usage_of(&events),
        Some(NormalizedEvent::Usage {
            input_tokens: Some(7),
            output_tokens: Some(2),
            total_tokens: Some(9),
            source: UsageSource::Calculated,
            ..
        })
    ));

    // Gemini official: text, thought part, functionCall and reported usage.
    let gemini = ProviderAdapter::gemini();
    let (request, _) = non_streaming_request(ProviderKind::Gemini, &gemini);
    let response = json_response(
        200,
        r#"{"responseId":"g-1","candidates":[{"content":{"parts":[{"text":"gem"},{"text":"think","thought":true},{"functionCall":{"name":"fn","args":{"k":2}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":4,"candidatesTokenCount":2,"totalTokenCount":6}}"#,
    );
    let events = gemini.parse_response_for_request(&request, &response);
    assert_eq!(text_of(&events), "gem");
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ReasoningDelta { text } if text == "think"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ToolCall { id, name, arguments_json }
            if id == "gemini-tool-1" && name == "fn" && arguments_json == &json!({"k":2})
    )));
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, provider_request_id })
            if stop_reason == "tool_use" && provider_request_id.as_deref() == Some("g-1")
    ));
    assert!(matches!(
        usage_of(&events),
        Some(NormalizedEvent::Usage {
            input_tokens: Some(4),
            output_tokens: Some(2),
            total_tokens: Some(6),
            ..
        })
    ));

    // Cloud Code wrapped non-streaming body.
    let cloudcode = ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project");
    let (request, _) = non_streaming_request(ProviderKind::Gemini, &cloudcode);
    let response = json_response(
        200,
        r#"{"response":{"responseId":"g-2","candidates":[{"content":{"parts":[{"text":"wrapped"}]},"finishReason":"MAX_TOKENS"}]}}"#,
    );
    let events = cloudcode.parse_response_for_request(&request, &response);
    assert_eq!(text_of(&events), "wrapped");
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, provider_request_id })
            if stop_reason == "length" && provider_request_id.as_deref() == Some("g-2")
    ));

    // Ollama full response with tool call and calculated usage total.
    let ollama = ProviderAdapter::ollama_local();
    let (request, _) = non_streaming_request(ProviderKind::OllamaLocal, &ollama);
    let response = json_response(
        200,
        r#"{"model":"m","message":{"role":"assistant","content":"local","thinking":"t","tool_calls":[{"function":{"name":"read","arguments":{"p":"x"}}}]},"done":true,"done_reason":"stop","prompt_eval_count":6,"eval_count":2}"#,
    );
    let events = ollama.parse_response_for_request(&request, &response);
    assert_eq!(text_of(&events), "local");
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ReasoningDelta { text } if text == "t"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        NormalizedEvent::ToolCall { id, name, arguments_json }
            if id == "ollama-tool-1" && name == "read" && arguments_json == &json!({"p":"x"})
    )));
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, .. }) if stop_reason == "tool_use"
    ));
    assert!(matches!(
        usage_of(&events),
        Some(NormalizedEvent::Usage {
            input_tokens: Some(6),
            output_tokens: Some(2),
            total_tokens: Some(8),
            source: UsageSource::Calculated,
            ..
        })
    ));
}

#[test]
fn non_streaming_malformed_and_partial_bodies_fail_closed() {
    let cases: Vec<(&str, ProviderAdapter, ProviderKind)> = vec![
        (
            "openai-chat",
            ProviderAdapter::deepseek(),
            ProviderKind::DeepSeek,
        ),
        (
            "openai-responses",
            ProviderAdapter::openai(),
            ProviderKind::OpenAi,
        ),
        (
            "anthropic",
            ProviderAdapter::anthropic(),
            ProviderKind::Anthropic,
        ),
        ("gemini", ProviderAdapter::gemini(), ProviderKind::Gemini),
        (
            "cloudcode",
            ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project"),
            ProviderKind::Gemini,
        ),
        (
            "ollama",
            ProviderAdapter::ollama_local(),
            ProviderKind::OllamaLocal,
        ),
    ];
    for (label, adapter, kind) in &cases {
        let (request, _) = non_streaming_request(*kind, adapter);
        for body in ["", "{", "[]", r#"{"id":"a","id":"b"}"#] {
            let response = json_response(200, body);
            let events = adapter.parse_response_for_request(&request, &response);
            assert_eq!(
                events.len(),
                1,
                "{label} body {body:?} should fail closed with one event"
            );
            assert!(
                matches!(
                    error_of(&events),
                    Some(NormalizedEvent::Error {
                        kind: ErrorKind::Malformed,
                        ..
                    })
                ),
                "{label} body {body:?}"
            );
            assert!(done_of(&events).is_none(), "{label} body {body:?}");
        }
    }

    // Missing terminal state per family.
    let missing: Vec<(&str, ProviderAdapter, ProviderKind, &str)> = vec![
        (
            "openai-chat",
            ProviderAdapter::deepseek(),
            ProviderKind::DeepSeek,
            r#"{"choices":[]}"#,
        ),
        (
            "openai-chat-no-finish",
            ProviderAdapter::deepseek(),
            ProviderKind::DeepSeek,
            r#"{"choices":[{"message":{"content":"x"}}]}"#,
        ),
        (
            "openai-responses-no-status",
            ProviderAdapter::openai(),
            ProviderKind::OpenAi,
            r#"{"output":[]}"#,
        ),
        (
            "openai-responses-no-output",
            ProviderAdapter::openai(),
            ProviderKind::OpenAi,
            r#"{"status":"completed"}"#,
        ),
        (
            "anthropic-no-stop",
            ProviderAdapter::anthropic(),
            ProviderKind::Anthropic,
            r#"{"type":"message","content":[]}"#,
        ),
        (
            "anthropic-no-content",
            ProviderAdapter::anthropic(),
            ProviderKind::Anthropic,
            r#"{"type":"message","stop_reason":"end_turn"}"#,
        ),
        (
            "gemini-no-finish",
            ProviderAdapter::gemini(),
            ProviderKind::Gemini,
            r#"{"candidates":[{"content":{"parts":[{"text":"x"}]}}]}"#,
        ),
        (
            "cloudcode-no-finish",
            ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project"),
            ProviderKind::Gemini,
            r#"{"response":{"candidates":[{"content":{"parts":[{"text":"x"}]}}]}}"#,
        ),
        (
            "cloudcode-unexpected-envelope",
            ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project"),
            ProviderKind::Gemini,
            r#"{"traceId":"t-1"}"#,
        ),
        (
            "ollama-not-done",
            ProviderAdapter::ollama_local(),
            ProviderKind::OllamaLocal,
            r#"{"message":{"content":"x"},"done":false}"#,
        ),
    ];
    for (label, adapter, kind, body) in &missing {
        let (request, _) = non_streaming_request(*kind, adapter);
        let events = adapter.parse_response_for_request(&request, &json_response(200, body));
        assert!(
            matches!(
                error_of(&events),
                Some(NormalizedEvent::Error {
                    kind: ErrorKind::Malformed,
                    ..
                })
            ),
            "{label}"
        );
        assert!(done_of(&events).is_none(), "{label}");
        assert_eq!(
            events.iter().filter(|event| event.is_terminal()).count(),
            1,
            "{label}"
        );
        assert!(
            events
                .last()
                .is_some_and(impkeeper_providers::contract::NormalizedEvent::is_terminal),
            "{label}"
        );
    }

    // Invalid tool-call arguments never become a tool call or done.
    let chat = ProviderAdapter::deepseek();
    let (request, _) = non_streaming_request(ProviderKind::DeepSeek, &chat);
    let response = json_response(
        200,
        r#"{"choices":[{"message":{"content":"","tool_calls":[{"id":"call_1","function":{"name":"report","arguments":"not json"}}]},"finish_reason":"tool_calls"}]}"#,
    );
    let events = chat.parse_response_for_request(&request, &response);
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    assert!(done_of(&events).is_none());

    // HTTP status classification is shared with the streaming path.
    let (request, _) = non_streaming_request(ProviderKind::DeepSeek, &chat);
    let rate_limited =
        chat.parse_response_for_request(&request, &json_response(429, r#"{"error":"slow down"}"#));
    assert!(matches!(
        error_of(&rate_limited),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::RateLimited,
            ..
        })
    ));
    let revoked = chat
        .parse_response_for_request(&request, &json_response(401, r#"{"error":"unauthorized"}"#));
    assert!(matches!(
        error_of(&revoked),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::AuthExpired,
            ..
        })
    ));
    let cloudcode = ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project");
    let (request, _) = non_streaming_request(ProviderKind::Gemini, &cloudcode);
    let exhausted = cloudcode.parse_response_for_request(
        &request,
        &json_response(
            429,
            r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED"}}"#,
        ),
    );
    assert!(matches!(
        error_of(&exhausted),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::QuotaExhausted,
            ..
        })
    ));
}

#[test]
fn non_streaming_capability_and_client_path_work_together() {
    // Capability validation gates only streaming requests.
    let mut caps = ModelCapabilities::fixture_for(ProviderKind::OpenAi);
    caps.streaming = false;
    let (mut request, _) = non_streaming_request(ProviderKind::OpenAi, &ProviderAdapter::openai());
    assert!(caps.validate_request(&request).is_ok());
    request.stream = true;
    assert!(matches!(
        caps.validate_request(&request),
        Err(impkeeper_providers::contract::RequestValidationError::UnsupportedFeature(feature))
            if feature == "streaming"
    ));

    // ProviderClient passes the non-streaming mode to endpoint, body and parser.
    let server = FixtureServer::start(vec![FixtureResponse::json(
        200,
        &json!({
            "id": "resp-client-1",
            "status": "completed",
            "output": [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "ok"}]}],
            "usage": {"input_tokens": 3, "output_tokens": 1, "total_tokens": 4}
        }),
    )]);
    let temp = tempfile::tempdir().unwrap();
    let (registry, model_id, model_version) = fixture_gate(&temp, ProviderKind::OpenAi, None);
    let capabilities = ModelCapabilities::fixture_for(ProviderKind::OpenAi);
    let adapter = ProviderAdapter::openai().with_base_url(server.base_url());
    let client = client_for(
        adapter,
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new(CANARY_KEY)),
        registry,
        capabilities,
    );
    let mut request = fixture_request(ProviderKind::OpenAi, &model_id, &model_version);
    request.stream = false;
    let ctx = CallContext::fixture("project-a", "acct-1");
    let events = client.call(&ctx, &request).expect("non-streaming call");
    assert_eq!(text_of(&events), "ok");
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, provider_request_id })
            if stop_reason == "stop" && provider_request_id.as_deref() == Some("resp-client-1")
    ));
    assert_eq!(server.request_count(), 1);
    let captured = server.requests();
    assert_eq!(captured[0].path, "/v1/responses");
    let body: Value = serde_json::from_slice(&captured[0].body).expect("captured body");
    assert_eq!(body["stream"], json!(false));
}

#[test]
fn non_streaming_review_regressions_fail_closed_and_keep_streaming_semantics() {
    // A failure inside a multi-part body never leaves non-terminal events after
    // the terminal error (Gemini and Ollama share the collector helpers).
    let gemini = ProviderAdapter::gemini();
    let (request, _) = non_streaming_request(ProviderKind::Gemini, &gemini);
    let response = json_response(
        200,
        r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"","args":{}}},{"text":"x"}]},"finishReason":"STOP"}]}"#,
    );
    let events = gemini.parse_response_for_request(&request, &response);
    assert!(matches!(
        events.last(),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    assert_eq!(events.iter().filter(|event| event.is_terminal()).count(), 1);

    let ollama = ProviderAdapter::ollama_local();
    let (request, _) = non_streaming_request(ProviderKind::OllamaLocal, &ollama);
    let response = json_response(
        200,
        r#"{"message":{"content":"hi","tool_calls":[{"function":{"name":"","arguments":{}}},{"function":{"name":"ok","arguments":{}}}]},"done":true}"#,
    );
    let events = ollama.parse_response_for_request(&request, &response);
    assert!(matches!(
        events.last(),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, NormalizedEvent::ToolCall { .. }))
    );

    // Oversized non-streaming text and tool arguments fail closed.
    let chat = ProviderAdapter::deepseek();
    let (request, _) = non_streaming_request(ProviderKind::DeepSeek, &chat);
    let oversized_tool = json!({
        "choices": [{
            "finish_reason": "tool_calls",
            "message": {
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "function": {
                        "name": "report",
                        "arguments": "a".repeat(
                            impkeeper_providers::contract::MAX_TOOL_ARGUMENTS_BYTES + 1
                        )
                    }
                }]
            }
        }]
    })
    .to_string();
    let events = chat.parse_response_for_request(&request, &json_response(200, &oversized_tool));
    assert!(matches!(
        events.last(),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, NormalizedEvent::ToolCall { .. }))
    );
    assert!(done_of(&events).is_none());

    let oversized_text = json!({
        "choices": [{
            "finish_reason": "stop",
            "message": {"content": "a".repeat(impkeeper_providers::contract::MAX_TEXT_BYTES + 1)}
        }]
    })
    .to_string();
    let events = chat.parse_response_for_request(&request, &json_response(200, &oversized_text));
    assert!(matches!(
        events.last(),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    assert!(done_of(&events).is_none());

    // Null optional fields from real providers are accepted.
    let response = json_response(
        200,
        r#"{"id":"chat-null","error":null,"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"ok","tool_calls":null}}]}"#,
    );
    let events = chat.parse_response_for_request(&request, &response);
    assert_eq!(text_of(&events), "ok");
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, provider_request_id })
            if stop_reason == "stop" && provider_request_id.as_deref() == Some("chat-null")
    ));

    // Escaped surrogate pairs in provider JSON are valid.
    let response = json_response(
        200,
        r#"{"id":"emoji","choices":[{"finish_reason":"stop","message":{"content":"\uD83D\uDE00"}}]}"#,
    );
    let events = chat.parse_response_for_request(&request, &response);
    assert_eq!(text_of(&events), "😀");
    assert!(done_of(&events).is_some());

    // OpenAI Responses incomplete maps to length; failed without error maps
    // to server_error like the streaming path.
    let openai = ProviderAdapter::openai();
    let (request, _) = non_streaming_request(ProviderKind::OpenAi, &openai);
    let incomplete = json_response(
        200,
        r#"{"id":"resp-2","status":"incomplete","output":[{"type":"message","content":[{"type":"output_text","text":"part"}]}]}"#,
    );
    let events = openai.parse_response_for_request(&request, &incomplete);
    assert_eq!(text_of(&events), "part");
    assert!(matches!(
        done_of(&events),
        Some(NormalizedEvent::Done { stop_reason, .. }) if stop_reason == "length"
    ));
    let failed = json_response(200, r#"{"id":"resp-3","status":"failed","output":[]}"#);
    let events = openai.parse_response_for_request(&request, &failed);
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::ServerError,
            ..
        })
    ));
    assert!(done_of(&events).is_none());

    // Invalid tool arguments fail closed for Responses and Ollama too.
    let bad_args = json_response(
        200,
        r#"{"id":"resp-bad","status":"completed","output":[{"type":"function_call","call_id":"fc","name":"f","arguments":"{"}]}"#,
    );
    let events = openai.parse_response_for_request(&request, &bad_args);
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));
    let (request, _) = non_streaming_request(ProviderKind::OllamaLocal, &ollama);
    let bad_ollama = json_response(
        200,
        r#"{"message":{"content":"","tool_calls":[{"function":{"name":"f","arguments":"{"}}]},"done":true}"#,
    );
    let events = ollama.parse_response_for_request(&request, &bad_ollama);
    assert!(matches!(
        error_of(&events),
        Some(NormalizedEvent::Error {
            kind: ErrorKind::Malformed,
            ..
        })
    ));

    // Cloud Code direct (unwrapped) non-streaming chunk is accepted.
    let cloudcode = ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project");
    let (request, _) = non_streaming_request(ProviderKind::Gemini, &cloudcode);
    let direct = json_response(
        200,
        r#"{"responseId":"g-direct","candidates":[{"content":{"parts":[{"text":"ok"}]},"finishReason":"STOP"}]}"#,
    );
    let events = cloudcode.parse_response_for_request(&request, &direct);
    assert_eq!(text_of(&events), "ok");
    assert!(done_of(&events).is_some());

    // Anthropic interleaved blocks emit tools after text like the SSE path.
    let anthropic = ProviderAdapter::anthropic();
    let (request, _) = non_streaming_request(ProviderKind::Anthropic, &anthropic);
    let interleaved = json_response(
        200,
        r#"{"type":"message","id":"msg-2","content":[{"type":"tool_use","id":"toolu_2","name":"search","input":{"q":"x"}},{"type":"text","text":"tail"}],"stop_reason":"tool_use"}"#,
    );
    let events = anthropic.parse_response_for_request(&request, &interleaved);
    let text_index = events
        .iter()
        .position(|event| matches!(event, NormalizedEvent::TextDelta { text } if text == "tail"))
        .expect("text");
    let tool_index = events
        .iter()
        .position(|event| matches!(event, NormalizedEvent::ToolCall { id, .. } if id == "toolu_2"))
        .expect("tool");
    assert!(text_index < tool_index);

    // HTTP status classification covers 403, 404 and 5xx as on the stream path.
    let (request, _) = non_streaming_request(ProviderKind::DeepSeek, &chat);
    for (status, expected) in [
        (403, ErrorKind::AuthRevoked),
        (404, ErrorKind::InvalidRequest),
        (500, ErrorKind::ServerError),
    ] {
        let events = chat.parse_response_for_request(
            &request,
            &json_response(status, r#"{"error":"provider failure"}"#),
        );
        assert!(
            matches!(error_of(&events), Some(NormalizedEvent::Error { kind, .. }) if *kind == expected),
            "status {status}"
        );
    }
}

#[test]
fn replayed_tool_history_is_refused_outside_the_chat_wire_family() {
    use impkeeper_providers::adapters::{AdapterError, ProviderAdapter};
    use impkeeper_providers::contract::{Message, MessageToolCall, ProviderRequest, Role};

    let request = ProviderRequest {
        project_id: "project-a".into(),
        task_id: "task-1".into(),
        model_id: "fixture-model".into(),
        model_version: "1".into(),
        messages: vec![Message {
            tool_calls: vec![MessageToolCall {
                id: "synread01".into(),
                name: "read_test_report".into(),
                arguments: serde_json::json!({"project": "project-a"}),
            }],
            ..Message::new(Role::Assistant, "")
        }],
        tools: Vec::new(),
        response_format: Default::default(),
        modalities: Vec::new(),
        max_output_tokens: None,
        stream: true,
        effort: None,
        metadata: Default::default(),
    };
    for adapter in [
        ProviderAdapter::openai(),
        ProviderAdapter::anthropic(),
        ProviderAdapter::gemini(),
        ProviderAdapter::ollama_local(),
    ] {
        assert_eq!(
            adapter
                .build_http_request(&request, Some("synthetic"))
                .err(),
            Some(AdapterError::UnsupportedToolHistory)
        );
    }
    assert!(
        ProviderAdapter::mistral()
            .build_http_request(&request, Some("synthetic"))
            .is_ok()
    );
}

#[test]
fn reported_usage_precedes_the_error_of_a_failed_turn() {
    let usage = r#"{"choices":[],"usage":{"prompt_tokens":11,"completion_tokens":7}}"#;
    let adapter = ProviderAdapter::openai_compatible("http://127.0.0.1:1");
    for tail in [
        "",
        "data: not-json\n\n",
        "data: {\"error\":{\"code\":\"insufficient_quota\",\"message\":\"x\"}}\n\n",
    ] {
        let events = adapter.parse_response(&HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: format!("data: {usage}\n\n{tail}").into_bytes(),
            truncated: false,
        });
        assert!(
            matches!(
                events.as_slice(),
                [
                    NormalizedEvent::Usage {
                        input_tokens: Some(11),
                        output_tokens: Some(7),
                        ..
                    },
                    NormalizedEvent::Error { .. },
                ]
            ),
            "{tail:?}: {events:?}"
        );
    }
}

/// Accepts one request, writes `head` and then nothing until the client closes.
fn stalled_server(head: &'static str) -> (u16, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request);
        stream.write_all(head.as_bytes()).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(20)))
            .unwrap();
        while matches!(stream.read(&mut request), Ok(read) if read > 0) {}
    });
    (port, handle)
}

/// Reports a failed exchange as the WP02 broker does: as a denied worker.
struct OpaqueCredentialSource;

impl impkeeper_providers::client::CredentialSource for OpaqueCredentialSource {
    fn execute(
        &self,
        _access: &impkeeper_providers::client::CredentialAccess,
        build: &mut impkeeper_providers::client::BuildCall<'_>,
    ) -> Result<HttpResponse, impkeeper_providers::client::CredentialError> {
        build("synthetic").map_err(|_| impkeeper_providers::client::CredentialError::Denied)
    }
}

#[test]
fn a_stalled_response_is_cancelled_before_its_timeout() {
    let temp = TempDir::new().unwrap();
    let (registry, model_id, model_version) = fixture_gate(
        &temp,
        ProviderKind::OpenAiCompatible,
        Some(ModelCapabilities {
            streaming: true,
            ..ModelCapabilities::fixture_for(ProviderKind::OpenAiCompatible)
        }),
    );
    let registry: Arc<dyn ProviderRuntimeGate> = registry;
    let adapter = ProviderAdapter::openai_compatible("http://127.0.0.1:1");
    let capabilities = ModelCapabilities {
        streaming: true,
        ..declared_capabilities(&adapter)
    };
    let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    let sources: [(&str, Arc<dyn impkeeper_providers::client::CredentialSource>); 3] = [
        ("", Arc::new(StaticCredentialSource::new("synthetic"))),
        (chunked, Arc::new(StaticCredentialSource::new("synthetic"))),
        (chunked, Arc::new(OpaqueCredentialSource)),
    ];
    for (head, source) in sources {
        let (port, server) = stalled_server(head);
        let client = client_for(
            ProviderAdapter::openai_compatible(format!("http://127.0.0.1:{port}")),
            Arc::new(FixtureHttpTransport::new(20_000)),
            source,
            Arc::clone(&registry),
            capabilities.clone(),
        );
        let mut request = sample_request(&model_id, &model_version);
        request.effort = None;
        let context = CallContext::fixture("project-a", "acct-1");
        let started = std::time::Instant::now();
        let cancel = || started.elapsed() > std::time::Duration::from_millis(300);
        let events = client
            .call_with_cancel(&context, &request, &cancel)
            .unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(matches!(
            events[0],
            NormalizedEvent::Error {
                kind: ErrorKind::Cancelled,
                ..
            }
        ));
        drop(client);
        server.join().unwrap();
    }
}

/// A signal that never fires leaves the request timeout in place.
#[test]
fn an_idle_cancellable_response_still_times_out() {
    let (port, server) = stalled_server("");
    let mut request = HttpRequest::post("127.0.0.1", port, "/v1/x", b"{}".to_vec());
    request.timeout_ms = 400;
    let started = std::time::Instant::now();
    let result =
        FixtureHttpTransport::default().send_cancellable(&request, &mut |_| true, &|| false);
    assert_eq!(
        result,
        Err(impkeeper_providers::transport::TransportError::Timeout)
    );
    assert!(started.elapsed() >= std::time::Duration::from_millis(400));
    server.join().unwrap();
}

#[test]
fn streamed_text_needs_a_success_status_and_the_openai_chat_family() {
    let temp = tempfile::tempdir().unwrap();
    for (adapter, kind) in [
        (ProviderAdapter::mistral(), ProviderKind::Mistral),
        (ProviderAdapter::anthropic(), ProviderKind::Anthropic),
    ] {
        let capabilities = declared_capabilities(&adapter);
        let (registry, model_id, model_version) =
            fixture_gate(&temp, kind, Some(capabilities.clone()));
        let request = fixture_request(kind, &model_id, &model_version);
        let server = FixtureServer::start(vec![FixtureResponse {
            status: 500,
            ..FixtureResponse::sse(openai_chat_text_body())
        }]);
        let client = client_for(
            adapter.with_base_url(server.base_url()),
            Arc::new(FixtureHttpTransport::default()),
            Arc::new(StaticCredentialSource::new(CANARY_KEY)),
            registry,
            capabilities,
        );
        let mut text = String::new();
        let result = client.call_streaming(
            &CallContext::fixture("project-a", "acct-1"),
            &request,
            &|| false,
            &mut |piece| text.push_str(piece),
        );
        assert_eq!(text, "");
        if kind == ProviderKind::Mistral {
            assert!(error_of(&result.unwrap()).is_some());
        } else {
            assert!(matches!(result, Err(ProviderError::UnsupportedFeature(_))));
            assert_eq!(server.request_count(), 0);
        }
    }
}
