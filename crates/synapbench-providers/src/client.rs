use std::sync::Arc;

use thiserror::Error;

use crate::adapters::{AdapterError, classify_transport_error};
use crate::capability::{ModelCapabilities, ProviderRuntimeGate};
use crate::contract::{
    ErrorKind, NormalizedEvent, ProviderKind, ProviderRequest, RequestValidationError, RouteClass,
};
use crate::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use serde::{Deserialize, Serialize};
use synapbench_security::broker::{Broker, BrokerError, BrokerTarget, CredentialRequest};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialState {
    Valid,
    Expired,
    Revoked,
}

#[derive(Debug, Clone)]
pub struct CallContext {
    pub project_id: String,
    pub task_id: String,
    pub agent: String,
    pub tool: String,
    pub operation: String,
    pub account_id: String,
    pub credential_ref: Option<String>,
    pub credential_state: CredentialState,
    pub workflow: Option<String>,
}

impl CallContext {
    pub fn fixture(project_id: &str, account_id: &str) -> Self {
        Self {
            project_id: project_id.into(),
            task_id: "task-fixture".into(),
            agent: "agent-fixture".into(),
            tool: "http".into(),
            operation: "generate".into(),
            account_id: account_id.into(),
            credential_ref: Some("provider-key".into()),
            credential_state: CredentialState::Valid,
            workflow: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialAccess {
    pub project_id: String,
    pub task_id: String,
    pub agent: String,
    pub tool: String,
    pub operation: String,
    pub credential_ref: String,
    pub workflow: Option<String>,
    pub target: BrokerTarget,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CredentialError {
    #[error("credential unavailable")]
    Unavailable,
    #[error("credential waiting for unlock")]
    WaitingForCredential,
    #[error("credential or grant denied")]
    Denied,
    #[error("credential redaction failed")]
    RedactionFailed,
    #[error("transport error: {0}")]
    Transport(TransportError),
}

pub type BuildCall<'a> = dyn FnMut(&str) -> Result<HttpResponse, TransportError> + 'a;

pub trait CredentialSource: Send + Sync {
    fn execute(
        &self,
        access: &CredentialAccess,
        build: &mut BuildCall<'_>,
    ) -> Result<HttpResponse, CredentialError>;
}

/// Fixture credential source injecting a synthetic canary directly into the
/// request builder. Used by unit tests that are not testing the broker.
pub struct StaticCredentialSource {
    secret: String,
}

impl StaticCredentialSource {
    pub fn new(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
        }
    }
}

impl CredentialSource for StaticCredentialSource {
    fn execute(
        &self,
        _access: &CredentialAccess,
        build: &mut BuildCall<'_>,
    ) -> Result<HttpResponse, CredentialError> {
        build(&self.secret).map_err(CredentialError::Transport)
    }
}

/// WP02 broker credential source: the broker enforces project ownership,
/// grants, expiry, one-time consumption and output redaction; the secret is
/// only exposed inside the request-builder closure.
pub struct BrokerCredentialSource {
    broker: Arc<Broker>,
}

impl BrokerCredentialSource {
    pub fn new(broker: Arc<Broker>) -> Self {
        Self { broker }
    }
}

fn map_broker_error(error: BrokerError) -> CredentialError {
    match error {
        BrokerError::WaitingForCredential => CredentialError::WaitingForCredential,
        BrokerError::CredentialUnavailable => CredentialError::Unavailable,
        BrokerError::RedactionFailed => CredentialError::RedactionFailed,
        BrokerError::GrantDenied
        | BrokerError::GrantExpired
        | BrokerError::GrantConsumed
        | BrokerError::GrantRevoked
        | BrokerError::TargetDenied
        | BrokerError::RedirectDenied
        | BrokerError::ApprovalRequired
        | BrokerError::WorkerFailed
        | BrokerError::Vault(_)
        | BrokerError::AuditFailed
        | BrokerError::GrantStore => CredentialError::Denied,
    }
}

/// Transportable HTTP response shape used across the broker closure. The body
/// is carried as text so the broker redactor can scan and redact secret echoes
/// before the response is parsed back into normalized events.
#[derive(Debug, Deserialize, Serialize)]
struct BrokerHttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body_text: String,
    truncated: bool,
}

impl From<&HttpResponse> for BrokerHttpResponse {
    fn from(response: &HttpResponse) -> Self {
        Self {
            status: response.status,
            headers: response.headers.clone(),
            body_text: response.body_text_lossy(),
            truncated: response.truncated,
        }
    }
}

impl From<BrokerHttpResponse> for HttpResponse {
    fn from(response: BrokerHttpResponse) -> Self {
        Self {
            status: response.status,
            headers: response.headers,
            body: response.body_text.into_bytes(),
            truncated: response.truncated,
        }
    }
}

impl CredentialSource for BrokerCredentialSource {
    fn execute(
        &self,
        access: &CredentialAccess,
        build: &mut BuildCall<'_>,
    ) -> Result<HttpResponse, CredentialError> {
        let request = CredentialRequest {
            project_id: access.project_id.clone(),
            agent: access.agent.clone(),
            tool: access.tool.clone(),
            operation: access.operation.clone(),
            credential_ref: access.credential_ref.clone(),
            task_id: access.task_id.clone(),
            workflow: access.workflow.clone(),
            target: access.target.clone(),
            redirect_to: None,
            approval_scope: None,
        };
        let response = self
            .broker
            .request_credential(&request, &mut |secret| {
                let secret =
                    std::str::from_utf8(secret).map_err(|_| "secret not utf8".to_string())?;
                let http_response = build(secret).map_err(|err| err.to_string())?;
                let broker_response = BrokerHttpResponse::from(&http_response);
                serde_json::to_vec(&broker_response).map_err(|err| err.to_string())
            })
            .map_err(map_broker_error)?;
        let decoded: BrokerHttpResponse = serde_json::from_str(&response.sanitized_output)
            .map_err(|_| CredentialError::Denied)?;
        Ok(decoded.into())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProviderError {
    #[error("model consent required before inference")]
    ConsentRequired,
    #[error("experimental route requires explicit per-account opt-in")]
    ExperimentalOptInRequired,
    #[error("project policy denies provider: {0}")]
    ProjectPolicyDenied(&'static str),
    #[error("pinned model mismatch")]
    PinnedModelMismatch,
    #[error("unsupported feature: {0}")]
    UnsupportedFeature(String),
    #[error("invalid provider request: {0}")]
    RequestInvalid(String),
    #[error("credential unavailable")]
    CredentialUnavailable,
    #[error("credential waiting for unlock")]
    WaitingForCredential,
    #[error("transport refused: {0}")]
    TransportDenied(String),
    #[error("adapter error: {0}")]
    Adapter(AdapterError),
    #[error("credential error: {0}")]
    Credential(String),
}

pub(crate) fn map_validation_error(error: RequestValidationError) -> ProviderError {
    match error {
        RequestValidationError::UnsupportedFeature(feature) => {
            ProviderError::UnsupportedFeature(feature)
        }
        RequestValidationError::UnsupportedEffort => {
            ProviderError::UnsupportedFeature("effort".into())
        }
        other => ProviderError::RequestInvalid(other.to_string()),
    }
}

pub(crate) fn enforce_project_and_consent(
    kind: ProviderKind,
    gate: &Arc<dyn ProviderRuntimeGate>,
    context: &CallContext,
    model_id: &str,
    model_version: &str,
) -> Result<(), ProviderError> {
    if let Some(constraints) = gate.project_constraints(&context.project_id) {
        if constraints.local_only && !kind.is_local() {
            return Err(ProviderError::ProjectPolicyDenied("local_only"));
        }
        if let Some(allowed) = &constraints.allowed_providers
            && !allowed.contains(&kind)
        {
            return Err(ProviderError::ProjectPolicyDenied("provider_not_allowed"));
        }
        if let Some(pinned_id) = &constraints.pinned_model_id
            && (pinned_id != model_id
                || constraints.pinned_model_version.as_deref() != Some(model_version))
        {
            return Err(ProviderError::PinnedModelMismatch);
        }
    }
    if !gate.is_model_enabled(kind, &context.account_id, model_id, model_version) {
        return Err(ProviderError::ConsentRequired);
    }
    Ok(())
}

pub struct ProviderClient {
    adapter: crate::adapters::ProviderAdapter,
    transport: Arc<dyn Transport>,
    credentials: Arc<dyn CredentialSource>,
    gate: Arc<dyn ProviderRuntimeGate>,
    capabilities: ModelCapabilities,
}

impl ProviderClient {
    pub fn new(
        adapter: crate::adapters::ProviderAdapter,
        transport: Arc<dyn Transport>,
        credentials: Arc<dyn CredentialSource>,
        gate: Arc<dyn ProviderRuntimeGate>,
        capabilities: ModelCapabilities,
    ) -> Self {
        Self {
            adapter,
            transport,
            credentials,
            gate,
            capabilities,
        }
    }

    pub fn adapter(&self) -> &crate::adapters::ProviderAdapter {
        &self.adapter
    }

    /// Capabilities (including pricing) used to validate requests and compute
    /// live-smoke cost under the recorded ceilings.
    pub fn capabilities(&self) -> &ModelCapabilities {
        &self.capabilities
    }

    pub fn call(
        &self,
        context: &CallContext,
        request: &ProviderRequest,
    ) -> Result<Vec<NormalizedEvent>, ProviderError> {
        self.call_with_cancel(context, request, &|| false)
    }

    pub fn call_with_cancel(
        &self,
        context: &CallContext,
        request: &ProviderRequest,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<NormalizedEvent>, ProviderError> {
        self.call_inner(context, request, cancel, &mut None)
    }

    /// Like [`Self::call`], additionally reporting the HTTP status of the
    /// provider response. The status stays `None` when no response arrived.
    pub(crate) fn call_reporting_status(
        &self,
        context: &CallContext,
        request: &ProviderRequest,
    ) -> (Result<Vec<NormalizedEvent>, ProviderError>, Option<u16>) {
        let mut status = None;
        let events = self.call_inner(context, request, &|| false, &mut status);
        (events, status)
    }

    fn call_inner(
        &self,
        context: &CallContext,
        request: &ProviderRequest,
        cancel: &dyn Fn() -> bool,
        http_status: &mut Option<u16>,
    ) -> Result<Vec<NormalizedEvent>, ProviderError> {
        request.validate_bounds().map_err(map_validation_error)?;
        self.capabilities
            .validate_request(request)
            .map_err(map_validation_error)?;
        if !self.adapter.supports_history(request) {
            return Err(ProviderError::UnsupportedFeature("tool_history".into()));
        }

        if self.adapter.route_class() == RouteClass::Experimental
            && !(self.adapter.experimental_opt_in()
                && self
                    .gate
                    .experimental_opt_in(self.adapter.kind(), &context.account_id))
        {
            return Err(ProviderError::ExperimentalOptInRequired);
        }
        enforce_project_and_consent(
            self.adapter.kind(),
            &self.gate,
            context,
            &request.model_id,
            &request.model_version,
        )?;

        match context.credential_state {
            CredentialState::Valid => {}
            CredentialState::Expired => {
                return Ok(vec![NormalizedEvent::error(
                    ErrorKind::AuthExpired,
                    None,
                    None,
                )]);
            }
            CredentialState::Revoked => {
                return Ok(vec![NormalizedEvent::error(
                    ErrorKind::AuthRevoked,
                    None,
                    None,
                )]);
            }
        }
        if cancel() {
            return Ok(vec![NormalizedEvent::error(
                ErrorKind::Cancelled,
                None,
                None,
            )]);
        }

        let endpoint = self
            .adapter
            .endpoint_for(&request.model_id, request.stream)
            .map_err(ProviderError::Adapter)?;

        // Streaming requests use the incremental transport path: the cancel
        // signal is checked before every body chunk after the first, and an
        // aborted read stops reading without draining the connection.
        let aborted = std::cell::Cell::new(false);
        let transport = Arc::clone(&self.transport);
        let send_request = |http_request: &HttpRequest| -> Result<HttpResponse, TransportError> {
            if !request.stream {
                return transport.send(http_request);
            }
            let mut first_chunk = true;
            let streamed = transport.send_streaming(http_request, &mut |_chunk| {
                if first_chunk {
                    first_chunk = false;
                    return true;
                }
                !cancel()
            })?;
            aborted.set(streamed.aborted);
            Ok(streamed.response)
        };

        let response = if self.adapter.requires_credential() {
            let credential_ref = context
                .credential_ref
                .clone()
                .ok_or(ProviderError::CredentialUnavailable)?;
            let access = CredentialAccess {
                project_id: context.project_id.clone(),
                task_id: context.task_id.clone(),
                agent: context.agent.clone(),
                tool: context.tool.clone(),
                operation: context.operation.clone(),
                credential_ref,
                workflow: context.workflow.clone(),
                target: BrokerTarget {
                    host: endpoint.host.clone(),
                    port: endpoint.port,
                    path: endpoint.path.clone(),
                    host_header: endpoint.host.clone(),
                    resolved_ip: endpoint.host.clone(),
                },
            };
            let adapter = &self.adapter;
            self.credentials.execute(&access, &mut |secret| {
                let http_request = adapter
                    .build_http_request(request, Some(secret))
                    .map_err(|_| TransportError::InvalidBaseUrl)?;
                send_request(&http_request)
            })
        } else {
            let http_request = self
                .adapter
                .build_http_request(request, None)
                .map_err(ProviderError::Adapter)?;
            send_request(&http_request).map_err(CredentialError::Transport)
        };

        let response = match response {
            Ok(response) => response,
            Err(CredentialError::Transport(error)) => {
                if let Some(event) = classify_transport_error(&error) {
                    return Ok(vec![event]);
                }
                return Err(ProviderError::TransportDenied(error.to_string()));
            }
            Err(CredentialError::WaitingForCredential) => {
                return Err(ProviderError::WaitingForCredential);
            }
            Err(CredentialError::Unavailable) => return Err(ProviderError::CredentialUnavailable),
            Err(CredentialError::RedactionFailed) => {
                return Err(ProviderError::Credential("redaction failed".into()));
            }
            Err(CredentialError::Denied) => {
                return Err(ProviderError::Credential("denied".into()));
            }
        };

        *http_status = Some(response.status);
        Ok(self.adapter.parse_response_for_request_streamed(
            request,
            &response,
            cancel,
            aborted.get(),
        ))
    }
}

/// Helper to build the broker target for the fixture transport.
pub fn fixture_broker_target(host: &str, port: u16, path: &str) -> BrokerTarget {
    BrokerTarget {
        host: host.to_string(),
        port,
        path: path.to_string(),
        host_header: host.to_string(),
        resolved_ip: host.to_string(),
    }
}

/// Helper used by integration tests/fixtures to build an HTTP request body
/// preview without triggering construction errors.
pub fn preview_body(
    adapter: &crate::adapters::ProviderAdapter,
    request: &ProviderRequest,
) -> String {
    let http: Result<HttpRequest, AdapterError> =
        adapter.build_http_request(request, Some("preview"));
    http.ok()
        .and_then(|request| String::from_utf8(request.body).ok())
        .unwrap_or_default()
}
