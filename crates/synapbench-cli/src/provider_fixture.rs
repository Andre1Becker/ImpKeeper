use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use synapbench_core::clock::{Clock, FixedClock};
use synapbench_core::ids::DeterministicRandom;
use synapbench_core::redaction::Redactor;
use synapbench_providers::adapters::{
    ProviderAdapter, declared_capabilities, fixture_model_id, sample_request,
};
use synapbench_providers::capability::{
    CapabilityRegistry, ConsentDecision, ModelCapabilities, ModelDescriptor, ProviderRuntimeGate,
    StructuredOutputSupport,
};
use synapbench_providers::client::{
    BrokerCredentialSource, CallContext, CredentialState, ProviderClient,
};
use synapbench_providers::contract::{
    Effort, ErrorKind, Modality, NormalizedEvent, ProviderKind, RouteClass, UsageSource,
};
use synapbench_providers::decision::{
    DecisionAdapter, DecisionClient, DecisionEffect, DecisionOutcome, sample_decision_request,
};
use synapbench_providers::fixture_server::{
    FixtureResponse, FixtureServer, ndjson_body, sse_data_body, sse_named_body,
};
use synapbench_providers::transport::{FixtureHttpTransport, Transport};
use synapbench_security::approvals::ApprovalStore;
use synapbench_security::audit::{AuditAction, AuditInput, AuditLog};
use synapbench_security::broker::{Broker, Grant, TargetRule};
use synapbench_security::scanner::SecretScanner;
use synapbench_security::vault::{KdfParams, UnlockMode, Vault};

const CANARY: &str = "CANARY_PROVIDER_KEY_WP03_5E1A";
const NOW: i64 = 1_767_225_600;

struct SharedClock(Arc<FixedClock>);
impl Clock for SharedClock {
    fn now_unix_seconds(&self) -> i64 {
        self.0.now_unix_seconds()
    }
}

fn check(condition: bool, name: &str) -> Result<(), Box<dyn std::error::Error>> {
    if condition {
        Ok(())
    } else {
        Err(format!("provider fixture check failed: {name}").into())
    }
}

fn chat_text_body() -> Vec<u8> {
    sse_data_body(&[
        r#"{"id":"chatcmpl_fixture","choices":[{"delta":{"content":"Hello "},"finish_reason":null}]}"#,
        r#"{"id":"chatcmpl_fixture","choices":[{"delta":{"content":"world"},"finish_reason":null}]}"#,
        r#"{"id":"chatcmpl_fixture","choices":[{"delta":{},"finish_reason":"stop"}]}"#,
        r#"{"id":"chatcmpl_fixture","choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3,"total_tokens":15}}"#,
        "[DONE]",
    ])
}

fn openai_responses_body(echo_canary: bool) -> Vec<u8> {
    let delta = if echo_canary {
        format!(
            r#"{{"type":"response.output_text.delta","output_index":0,"delta":"echo {CANARY}"}}"#
        )
    } else {
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"Hello world"}"#
            .to_string()
    };
    sse_named_body(&[
        ("response.output_text.delta", delta.as_str()),
        (
            "response.completed",
            r#"{"type":"response.completed","response":{"id":"resp_fixture","status":"completed","usage":{"input_tokens":12,"output_tokens":3,"total_tokens":15}}}"#,
        ),
    ])
}

fn anthropic_body() -> Vec<u8> {
    sse_named_body(&[
        (
            "message_start",
            r#"{"type":"message_start","message":{"id":"msg_fixture","usage":{"input_tokens":12}}}"#,
        ),
        (
            "content_block_delta",
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello world"}}"#,
        ),
        (
            "message_delta",
            r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}"#,
        ),
        ("message_stop", r#"{"type":"message_stop"}"#),
    ])
}

fn gemini_body() -> Vec<u8> {
    sse_data_body(&[
        r#"{"responseId":"gem_fixture","candidates":[{"content":{"parts":[{"text":"Hello world"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":3,"totalTokenCount":15}}"#,
    ])
}

fn ollama_body() -> Vec<u8> {
    ndjson_body(&[
        r#"{"model":"m","message":{"role":"assistant","content":"Hello world"},"done":false}"#,
        r#"{"model":"m","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":3}"#,
    ])
}

fn decision_answers(model: &str) -> Value {
    json!({
        "model_version": model,
        "answers": [
            {"id": "route", "type": "choice", "value": "escalate"},
            {"id": "confidence", "type": "score", "score": 0.91},
            {"id": "needs_review", "type": "noul", "value": true},
            {"id": "region", "type": "box", "box": [0.1, 0.2, 0.3, 0.4]}
        ],
        "usage": {"input_tokens": 42}
    })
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
    caps.with_all_provenance(synapbench_providers::capability::Provenance::Advertised)
}

fn generation_request(
    kind: ProviderKind,
    model_id: &str,
    model_version: &str,
) -> synapbench_providers::contract::ProviderRequest {
    let mut request = sample_request(model_id, model_version);
    request.project_id = "project-a".into();
    let _ = kind;
    request
}

/// Reproducible WP03 end-to-end fixture used by CI. Uses synthetic canaries,
/// an injected clock, generated local files and loopback fixture servers only.
pub fn run_provider_fixture(
    dir: &Path,
    audit_db: &Path,
) -> Result<Value, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(dir)?;
    let runtime = dir.join("runtime");
    std::fs::create_dir_all(&runtime)?;
    let catalog_db = dir.join("provider-catalog.db");
    if catalog_db.exists() {
        std::fs::remove_file(&catalog_db)?;
    }
    if audit_db.exists() {
        std::fs::remove_file(audit_db)?;
    }
    if let Some(parent) = audit_db.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let fixed = Arc::new(FixedClock::new(NOW));
    let clock_dyn: Arc<dyn Clock> = Arc::new(SharedClock(Arc::clone(&fixed)));
    let audit = Arc::new(AuditLog::open(audit_db, clock_dyn.clone())?);
    let mut checks = 0u32;

    let server = FixtureServer::start(vec![
        FixtureResponse::sse(openai_responses_body(true)),
        FixtureResponse::sse(anthropic_body()),
        FixtureResponse::sse(gemini_body()),
        FixtureResponse::sse(chat_text_body()),
        FixtureResponse::sse(chat_text_body()),
        FixtureResponse::sse(chat_text_body()),
        FixtureResponse::sse(chat_text_body()),
        FixtureResponse::ndjson(ollama_body()),
        FixtureResponse::sse(gemini_body()),
        FixtureResponse::json(200, &decision_answers("laya-fixture-1")),
        FixtureResponse::json(200, &decision_answers("jev-1.14.0")),
    ]);
    let port = server.port();

    // WP02 vault/broker wiring with a synthetic provider key.
    let vault_path = runtime.join("vault.syn");
    let mut random = DeterministicRandom::new(103);
    let kdf = KdfParams::fixture(&mut random)?;
    let mut vault = Vault::create(
        &vault_path,
        b"fixture-passphrase",
        &mut random,
        clock_dyn.clone(),
        kdf,
        UnlockMode::Manual,
    )?;
    vault.put_secret(
        "project-a",
        "provider-key",
        "provider_key",
        "Provider fixture key",
        CANARY.as_bytes(),
    )?;
    let approvals = Arc::new(ApprovalStore::new(Box::new(SharedClock(Arc::clone(
        &fixed,
    )))));
    let broker = Arc::new(Broker::new(
        vault,
        approvals,
        Arc::clone(&audit),
        clock_dyn.clone(),
        Redactor::new([CANARY])?,
    ));
    broker.store_grant(Grant {
        id: "grant-wp03-fixture".into(),
        credential_ref: "provider-key".into(),
        project_id: "project-a".into(),
        agent: "agent-fixture".into(),
        tool: "http".into(),
        operation: "generate".into(),
        target: TargetRule {
            allowed_hosts: vec!["127.0.0.1".into()],
            allowed_ports: vec![port],
            allowed_path_prefix: Some("/".into()),
            allowed_resolved_ips: vec!["127.0.0.1".into()],
        },
        task_id: Some("task-fixture".into()),
        workflow: None,
        expires_at: None,
        one_time: false,
        approval_id: None,
        created_at: NOW,
        revoked: false,
        consumed: false,
    })?;

    let registry = Arc::new(CapabilityRegistry::open(&catalog_db, clock_dyn.clone())?);
    let kinds = [
        ProviderKind::OpenAi,
        ProviderKind::Anthropic,
        ProviderKind::Gemini,
        ProviderKind::Mistral,
        ProviderKind::Kimi,
        ProviderKind::DeepSeek,
        ProviderKind::OpenAiCompatible,
        ProviderKind::OllamaLocal,
        ProviderKind::GeminiExperimental,
        ProviderKind::Laya,
        ProviderKind::Jev,
    ];
    let mut notifications = 0usize;
    for kind in kinds {
        let (model_id, model_version) = fixture_model_id(kind);
        let capabilities = if kind == ProviderKind::OpenAiCompatible {
            compatible_capabilities()
        } else {
            ModelCapabilities::fixture_for(kind)
        };
        let outcome = registry.apply_refresh(
            kind,
            "acct-1",
            "fixture-catalog",
            Ok(vec![ModelDescriptor {
                provider: kind,
                account_id: "acct-1".into(),
                model_id: model_id.into(),
                model_version: model_version.into(),
                capabilities,
            }]),
        )?;
        notifications += outcome.new_notifications.len();
    }
    check(notifications == kinds.len(), "initial_notifications")?;
    checks += 1;
    let mut dedup_notifications = 0usize;
    for kind in kinds {
        let (model_id, model_version) = fixture_model_id(kind);
        let capabilities = if kind == ProviderKind::OpenAiCompatible {
            compatible_capabilities()
        } else {
            ModelCapabilities::fixture_for(kind)
        };
        let outcome = registry.apply_refresh(
            kind,
            "acct-1",
            "fixture-catalog",
            Ok(vec![ModelDescriptor {
                provider: kind,
                account_id: "acct-1".into(),
                model_id: model_id.into(),
                model_version: model_version.into(),
                capabilities,
            }]),
        )?;
        dedup_notifications += outcome.new_notifications.len();
    }
    check(dedup_notifications == 0, "notification_dedupe")?;
    checks += 1;

    let failed = registry.apply_refresh(
        ProviderKind::OpenAi,
        "acct-1",
        "fixture-catalog",
        Err("fixture catalog unavailable".into()),
    )?;
    check(
        failed.failed_reason.is_some() && failed.catalog_count == kinds.len(),
        "failed_refresh_preserves_catalog",
    )?;
    checks += 1;

    // No consent: the prompt call is rejected with zero requests.
    let (openai_model, openai_version) = fixture_model_id(ProviderKind::OpenAi);
    let openai_caps = ModelCapabilities::fixture_for(ProviderKind::OpenAi);
    let openai_client = ProviderClient::new(
        ProviderAdapter::openai().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(BrokerCredentialSource::new(Arc::clone(&broker))),
        registry.clone(),
        openai_caps.clone(),
    );
    let context = CallContext::fixture("project-a", "acct-1");
    let openai_request = generation_request(ProviderKind::OpenAi, openai_model, openai_version);
    check(
        matches!(
            openai_client.call(&context, &openai_request),
            Err(synapbench_providers::client::ProviderError::ConsentRequired)
        ),
        "no_call_before_consent",
    )?;
    check(server.request_count() == 0, "zero_requests_before_consent")?;
    checks += 1;
    audit.append(AuditInput {
        project_id: Some("project-a".into()),
        actor: "runtime".into(),
        action: AuditAction::BlockedAction,
        target: format!("{}@{}", openai_model, openai_version),
        outcome: "consent_required".into(),
        detail: json!({"provider": "openai", "stage": "provider_fixture"}),
    })?;

    // Enable consent for every fixture model and record policy-change audit.
    for kind in kinds {
        let (model_id, model_version) = fixture_model_id(kind);
        registry.decide_consent(
            kind,
            "acct-1",
            model_id,
            model_version,
            ConsentDecision::Enabled,
        )?;
        audit.append(AuditInput {
            project_id: Some("project-a".into()),
            actor: "owner".into(),
            action: AuditAction::PolicyChange,
            target: format!("{}@{}", model_id, model_version),
            outcome: "model_consent_enabled".into(),
            detail: json!({"provider": kind.as_str(), "decision": "enabled"}),
        })?;
    }

    // Experimental Gemini route: visible label, manual opt-in required.
    registry.register_account_route(
        ProviderKind::GeminiExperimental,
        "acct-1",
        RouteClass::Experimental,
        false,
        "prohibited_for_third_party_without_written_authorization",
    )?;
    let (exp_model, exp_version) = fixture_model_id(ProviderKind::GeminiExperimental);
    let exp_caps = ModelCapabilities::fixture_for(ProviderKind::GeminiExperimental);
    let exp_request = generation_request(ProviderKind::GeminiExperimental, exp_model, exp_version);
    let no_opt_in_adapter = ProviderAdapter::gemini_experimental().with_base_url(server.base_url());
    let no_opt_in_client = ProviderClient::new(
        no_opt_in_adapter.clone(),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(BrokerCredentialSource::new(Arc::clone(&broker))),
        registry.clone(),
        exp_caps.clone(),
    );
    check(
        matches!(
            no_opt_in_client.call(&context, &exp_request),
            Err(synapbench_providers::client::ProviderError::ExperimentalOptInRequired)
        ),
        "experimental_opt_in_required",
    )?;
    check(server.request_count() == 0, "experimental_zero_requests")?;
    check(
        no_opt_in_adapter
            .experimental_notice()
            .is_some_and(|notice| notice.contains("experimental")),
        "experimental_label_visible",
    )?;
    checks += 1;
    audit.append(AuditInput {
        project_id: Some("project-a".into()),
        actor: "runtime".into(),
        action: AuditAction::BlockedAction,
        target: format!("{}@{}", exp_model, exp_version),
        outcome: "experimental_opt_in_required".into(),
        detail: json!({"provider": "gemini_experimental"}),
    })?;
    registry.set_experimental_opt_in(
        ProviderKind::GeminiExperimental,
        "acct-1",
        RouteClass::Experimental,
        true,
    )?;

    // Reopen registry to prove consent/route persistence across restart.
    drop(registry);
    let reopened = Arc::new(CapabilityRegistry::open(&catalog_db, clock_dyn.clone())?);
    let gate: Arc<dyn ProviderRuntimeGate> = reopened.clone();
    check(
        reopened.is_model_enabled(ProviderKind::OpenAi, "acct-1", openai_model, openai_version),
        "consent_persisted",
    )?;
    checks += 1;

    let credentials: Arc<dyn synapbench_providers::client::CredentialSource> =
        Arc::new(BrokerCredentialSource::new(Arc::clone(&broker)));
    let transport: Arc<dyn Transport> = Arc::new(FixtureHttpTransport::default());

    let call_generation = |kind: ProviderKind,
                           adapter: ProviderAdapter,
                           capabilities: ModelCapabilities,
                           expect_canary_redaction: bool|
     -> Result<(), Box<dyn std::error::Error>> {
        let (model_id, model_version) = fixture_model_id(kind);
        let request = generation_request(kind, model_id, model_version);
        let client = ProviderClient::new(
            adapter.with_base_url(server.base_url()),
            Arc::clone(&transport),
            Arc::clone(&credentials),
            Arc::clone(&gate),
            capabilities,
        );
        let events = client.call(&context, &request)?;
        let serialized = serde_json::to_string(&events)?;
        check(!serialized.contains(CANARY), "generation_canary_clean")?;
        let text: String = events
            .iter()
            .filter_map(|event| match event {
                NormalizedEvent::TextDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        if expect_canary_redaction {
            check(
                text.contains("[REDACTED]") && !text.contains(CANARY),
                "broker_redacted_echo",
            )?;
        } else {
            check(text.contains("Hello world"), "generation_text")?;
        }
        check(
            events
                .iter()
                .any(|event| matches!(event, NormalizedEvent::Done { .. })),
            "generation_done",
        )?;
        let usage_ok = events.iter().any(|event| {
            matches!(
                event,
                NormalizedEvent::Usage {
                    source: UsageSource::Reported | UsageSource::Calculated,
                    ..
                }
            )
        });
        check(usage_ok, "generation_usage")?;
        Ok(())
    };

    // 1 OpenAI Responses (with canary echo -> broker redaction)
    call_generation(
        ProviderKind::OpenAi,
        ProviderAdapter::openai(),
        declared_capabilities(&ProviderAdapter::openai()),
        true,
    )?;
    // 2 Anthropic
    call_generation(
        ProviderKind::Anthropic,
        ProviderAdapter::anthropic(),
        declared_capabilities(&ProviderAdapter::anthropic()),
        false,
    )?;
    // 3 Gemini
    call_generation(
        ProviderKind::Gemini,
        ProviderAdapter::gemini(),
        declared_capabilities(&ProviderAdapter::gemini()),
        false,
    )?;
    // 4 Mistral
    call_generation(
        ProviderKind::Mistral,
        ProviderAdapter::mistral(),
        declared_capabilities(&ProviderAdapter::mistral()),
        false,
    )?;
    // 5 Kimi
    call_generation(
        ProviderKind::Kimi,
        ProviderAdapter::kimi(),
        declared_capabilities(&ProviderAdapter::kimi()),
        false,
    )?;
    // 6 DeepSeek
    call_generation(
        ProviderKind::DeepSeek,
        ProviderAdapter::deepseek(),
        declared_capabilities(&ProviderAdapter::deepseek()),
        false,
    )?;
    // 7 compatible OpenAI endpoint
    call_generation(
        ProviderKind::OpenAiCompatible,
        ProviderAdapter::openai_compatible("http://127.0.0.1:1"),
        compatible_capabilities(),
        false,
    )?;
    // 8 local Ollama (no credential injection)
    call_generation(
        ProviderKind::OllamaLocal,
        ProviderAdapter::ollama_local(),
        declared_capabilities(&ProviderAdapter::ollama_local()),
        false,
    )?;
    // 9 experimental Gemini with persisted opt-in + visible label
    let exp_adapter = ProviderAdapter::gemini_experimental().with_experimental_opt_in(true);
    check(
        exp_adapter
            .experimental_notice()
            .is_some_and(|notice| notice.contains("experimental"))
            && exp_adapter.permission_status().contains("prohibit"),
        "experimental_status_recorded",
    )?;
    call_generation(
        ProviderKind::GeminiExperimental,
        exp_adapter,
        declared_capabilities(&ProviderAdapter::gemini_experimental()),
        false,
    )?;
    checks += 8; // 9 generation routes total incl. OpenAI below

    // 10/11 Laya and Jev distinct decision contracts.
    let decision_request = sample_decision_request();
    for (kind, adapter) in [
        (ProviderKind::Laya, DecisionAdapter::laya()),
        (ProviderKind::Jev, DecisionAdapter::jev()),
    ] {
        let (model_id, model_version) = fixture_model_id(kind);
        let client = DecisionClient::new(
            adapter.with_base_url(server.base_url()),
            Arc::clone(&transport),
            Arc::clone(&credentials),
            Arc::clone(&gate),
        );
        let outcome = client.call(&context, &decision_request, model_id, model_version)?;
        let serialized = serde_json::to_string(&outcome)?;
        check(!serialized.contains(CANARY), "decision_canary_clean")?;
        check(
            matches!(outcome, DecisionOutcome::Answers(_))
                && outcome.effect() == DecisionEffect::None,
            "decision_typed_no_authority",
        )?;
    }
    checks += 2;

    check(server.request_count() == 11, "eleven_route_requests")?;
    checks += 1;
    let captured = server.requests();
    let authorized_requests = captured
        .iter()
        .filter(|request| request.path != "/api/chat")
        .filter(|request| {
            request
                .header("authorization")
                .is_some_and(|value| value.contains(CANARY))
                || request
                    .header("x-api-key")
                    .is_some_and(|value| value.contains(CANARY))
                || request
                    .header("x-goog-api-key")
                    .is_some_and(|value| value.contains(CANARY))
        })
        .count();
    check(authorized_requests == 10, "broker_injected_all_credentials")?;
    checks += 1;

    // Expiry and revocation precheck produce normalized errors with no new call.
    let precheck_client = ProviderClient::new(
        ProviderAdapter::openai().with_base_url(server.base_url()),
        Arc::clone(&transport),
        Arc::clone(&credentials),
        Arc::clone(&gate),
        openai_caps,
    );
    let mut expired = context.clone();
    expired.credential_state = CredentialState::Expired;
    let events = precheck_client.call(&expired, &openai_request)?;
    check(
        events.iter().any(|event| {
            matches!(
                event,
                NormalizedEvent::Error {
                    kind: ErrorKind::AuthExpired,
                    ..
                }
            )
        }),
        "expired_credential_event",
    )?;
    let mut revoked = context.clone();
    revoked.credential_state = CredentialState::Revoked;
    let events = precheck_client.call(&revoked, &openai_request)?;
    check(
        events.iter().any(|event| {
            matches!(
                event,
                NormalizedEvent::Error {
                    kind: ErrorKind::AuthRevoked,
                    ..
                }
            )
        }),
        "revoked_credential_event",
    )?;
    check(
        server.request_count() == 11,
        "no_call_on_expired_or_revoked",
    )?;
    checks += 1;

    let entries = audit.verify_chain()?;
    let audit_export = audit.export_verified()?;
    check(
        !entries.is_empty() && !String::from_utf8_lossy(&audit_export).contains(CANARY),
        "audit_secret_free",
    )?;
    checks += 1;

    let scanner = SecretScanner::new([CANARY])?;
    let report = scanner.scan_dir(&runtime)?;
    let catalog_bytes = std::fs::read(&catalog_db)?;
    check(
        report.is_clean()
            && !catalog_bytes
                .windows(CANARY.len())
                .any(|window| window == CANARY.as_bytes()),
        "canary_scan_clean",
    )?;
    checks += 1;

    Ok(json!({
        "ok": true,
        "checks": checks,
        "adapters": 11,
        "notifications": notifications,
        "dedup_notifications": dedup_notifications,
        "catalog_count": opened_catalog_count(&reopened)?,
        "requests": server.request_count(),
        "audit_entries": entries.len(),
        "canary_findings": report.findings.len(),
    }))
}

fn opened_catalog_count(
    registry: &CapabilityRegistry,
) -> Result<usize, Box<dyn std::error::Error>> {
    Ok(registry.latest_snapshot_count()?)
}
