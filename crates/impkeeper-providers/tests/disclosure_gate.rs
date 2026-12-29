//! Data class × disclosure profile gate of the provider client (Q278), over a
//! loopback provider with request counts.

use std::sync::Arc;

use impkeeper_core::clock::FixedClock;
use impkeeper_providers::adapters::ProviderAdapter;
use impkeeper_providers::capability::{
    CapabilityRegistry, ConsentDecision, ModelCapabilities, ModelDescriptor,
};
use impkeeper_providers::client::{
    CallContext, ProviderClient, ProviderError, StaticCredentialSource,
};
use impkeeper_providers::contract::{Message, ProviderKind, ProviderRequest, ResponseFormat, Role};
use impkeeper_providers::decision::{DecisionAdapter, DecisionClient, sample_decision_request};
use impkeeper_providers::fixture_server::{FixtureResponse, FixtureServer, sse_data_body};
use impkeeper_providers::transport::FixtureHttpTransport;
use impkeeper_security::disclosure::{DataClass, DisclosureProfile};

const KIND: ProviderKind = ProviderKind::OpenAiCompatible;
const ACCOUNT: &str = "acct-disclosure";
const MODEL: &str = "fixture-model";

fn registry(dir: &std::path::Path) -> Arc<CapabilityRegistry> {
    let registry = CapabilityRegistry::open(
        &dir.join("catalog.sqlite"),
        Arc::new(FixedClock::new(1_000)),
    )
    .expect("registry");
    registry
        .apply_refresh(
            KIND,
            ACCOUNT,
            "fixture-catalog",
            Ok(vec![ModelDescriptor {
                provider: KIND,
                account_id: ACCOUNT.into(),
                model_id: MODEL.into(),
                model_version: "1".into(),
                capabilities: ModelCapabilities {
                    streaming: true,
                    ..ModelCapabilities::default()
                },
            }]),
        )
        .expect("catalog");
    registry
        .decide_consent(KIND, ACCOUNT, MODEL, "1", ConsentDecision::Enabled)
        .expect("consent");
    Arc::new(registry)
}

fn complete() -> DisclosureProfile {
    DisclosureProfile {
        region: "eu".into(),
        retention: "none".into(),
        training_use: "none".into(),
        source: "fixture terms".into(),
        source_date: "2026-12-01".into(),
    }
}

fn record(registry: &CapabilityRegistry, profile: &DisclosureProfile) -> bool {
    registry
        .record_disclosure_profile(KIND, ACCOUNT, MODEL, "1", profile)
        .expect("record")
}

fn call(
    registry: &Arc<CapabilityRegistry>,
    server: &FixtureServer,
    data_class: DataClass,
) -> Result<(), ProviderError> {
    let client = ProviderClient::new(
        ProviderAdapter::openai_compatible(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new("fixture-value")),
        registry.clone(),
        ModelCapabilities {
            streaming: true,
            ..ModelCapabilities::default()
        },
    );
    let mut context = CallContext::fixture("project-a", ACCOUNT);
    context.data_class = data_class;
    let request = ProviderRequest {
        project_id: "project-a".into(),
        task_id: "task-fixture".into(),
        model_id: MODEL.into(),
        model_version: "1".into(),
        messages: vec![Message::new(Role::User, "PROMPT_CANARY_5521")],
        tools: Vec::new(),
        response_format: ResponseFormat::Text,
        modalities: Vec::new(),
        max_output_tokens: Some(16),
        stream: true,
        effort: None,
        metadata: Default::default(),
    };
    client.call(&context, &request).map(drop)
}

fn server() -> FixtureServer {
    let body = sse_data_body(&[r#"{"choices":[{"delta":{"content":"ok"}}]}"#, "[DONE]"]);
    FixtureServer::start(vec![FixtureResponse::sse(body)])
}

#[test]
fn unknown_terms_send_nothing_and_a_sourced_profile_lets_the_call_through() {
    let dir = tempfile::tempdir().expect("tempdir");
    let registry = registry(dir.path());
    let server = server();
    let refused = call(&registry, &server, DataClass::default()).expect_err("unknown");
    assert_eq!(
        refused,
        ProviderError::DisclosureRefused("disclosure_confidential_source")
    );
    assert!(!refused.to_string().contains("PROMPT_CANARY"));

    let mut partial = complete();
    partial.retention = "unknown".into();
    assert!(record(&registry, &partial));
    assert_eq!(
        call(&registry, &server, DataClass::Confidential),
        Err(ProviderError::DisclosureRefused(
            "disclosure_confidential_retention"
        ))
    );
    assert_eq!(server.request_count(), 0);

    assert!(record(&registry, &complete()));
    call(&registry, &server, DataClass::Confidential).expect("carried");
    assert_eq!(server.request_count(), 1);
}

#[test]
fn secret_data_reaches_no_route_at_any_profile() {
    let dir = tempfile::tempdir().expect("tempdir");
    let registry = registry(dir.path());
    assert!(record(&registry, &complete()));
    let server = server();
    assert_eq!(
        call(&registry, &server, DataClass::Secret),
        Err(ProviderError::DisclosureRefused(
            "disclosure_secret_never_sent"
        ))
    );
    assert_eq!(server.request_count(), 0);
    // The same route and server do answer, so the refusal is the class alone.
    call(&registry, &server, DataClass::Personal).expect("carried");
    assert_eq!(server.request_count(), 1);
}

#[test]
fn refused_profiles_are_not_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let registry = registry(dir.path());
    let oversized = DisclosureProfile {
        source: "s".repeat(201),
        ..complete()
    };
    let token = DisclosureProfile {
        source: format!("ghp_{}", "a".repeat(36)),
        ..complete()
    };
    for profile in [oversized, token] {
        let error = registry
            .record_disclosure_profile(KIND, ACCOUNT, MODEL, "1", &profile)
            .expect_err("refused");
        assert_eq!(
            error.to_string(),
            "invalid registry value: disclosure source"
        );
    }
    assert!(
        !registry
            .record_disclosure_profile(KIND, ACCOUNT, "uncatalogued", "1", &complete())
            .expect("uncatalogued")
    );
    assert_eq!(
        registry
            .recorded_disclosure(KIND, ACCOUNT, MODEL, "1")
            .expect("read"),
        None
    );
}

#[test]
fn decision_call_to_an_unsourced_route_sends_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let registry = registry(dir.path());
    let laya = ProviderKind::Laya;
    registry
        .apply_refresh(
            laya,
            ACCOUNT,
            "fixture-catalog",
            Ok(vec![ModelDescriptor {
                provider: laya,
                account_id: ACCOUNT.into(),
                model_id: MODEL.into(),
                model_version: "1".into(),
                capabilities: ModelCapabilities::fixture_for(laya),
            }]),
        )
        .expect("catalog");
    registry
        .decide_consent(laya, ACCOUNT, MODEL, "1", ConsentDecision::Enabled)
        .expect("consent");
    // The server answers, so only the disclosure check can keep it at zero.
    let server = server();
    let client = DecisionClient::new(
        DecisionAdapter::laya().with_base_url(server.base_url()),
        Arc::new(FixtureHttpTransport::default()),
        Arc::new(StaticCredentialSource::new("fixture-value")),
        registry.clone(),
    );
    let mut context = CallContext::fixture("project-a", ACCOUNT);
    context.data_class = DataClass::default();
    let request = sample_decision_request();
    let refused = client
        .call(&context, &request, MODEL, "1")
        .expect_err("unknown");
    assert!(
        refused
            .to_string()
            .contains("disclosure_confidential_source"),
        "{refused}"
    );
    assert_eq!(server.request_count(), 0);

    assert!(
        registry
            .record_disclosure_profile(laya, ACCOUNT, MODEL, "1", &complete())
            .expect("record")
    );
    // The canned body is not a decision answer; only the request matters.
    let _ = client.call(&context, &request, MODEL, "1");
    assert_eq!(server.request_count(), 1);
}
