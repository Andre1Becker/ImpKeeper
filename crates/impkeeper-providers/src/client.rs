use std::sync::Arc;

use thiserror::Error;

use impkeeper_core::redaction::{Redactor, StreamRedactor};

use crate::adapters::WireFamily;
use crate::adapters::{AdapterError, classify_transport_error};
use crate::capability::{ModelCapabilities, ProviderRuntimeGate};
use crate::contract::{
    ErrorKind, NormalizedEvent, ProviderKind, ProviderRequest, RequestValidationError, RouteClass,
};
use crate::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use impkeeper_security::broker::{
    Broker, BrokerError, BrokerHttpResponse, BrokerTarget, CredentialRequest,
};
use impkeeper_security::disclosure::{DataClass, check_disclosure};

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
    /// Class of the data this call sends (Q278). Use the default,
    /// `confidential`, for anything not classified.
    pub data_class: DataClass,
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
            // Fixture prompts are synthetic.
            data_class: DataClass::Public,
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
        let mut response = self
            .broker
            .request_http_credential(&request, |secret| {
                let secret =
                    std::str::from_utf8(secret).map_err(|_| "secret not utf8".to_string())?;
                let response = build(secret).map_err(|err| err.to_string())?;
                Ok(BrokerHttpResponse {
                    status: response.status,
                    headers: response.headers,
                    body: response.body,
                    truncated: response.truncated,
                })
            })
            .map_err(map_broker_error)?;
        Ok(HttpResponse {
            status: response.status,
            headers: std::mem::take(&mut response.headers),
            body: std::mem::take(&mut response.body),
            truncated: response.truncated,
        })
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
    /// The route's disclosure profile does not carry the data class; holds a
    /// fixed label naming the class and the profile field.
    #[error("disclosure refused: {0}")]
    DisclosureRefused(&'static str),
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
    check_disclosure(
        context.data_class,
        gate.disclosure_profile(kind, &context.account_id, model_id, model_version)
            .as_ref(),
    )
    .map_err(ProviderError::DisclosureRefused)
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
        self.call_inner(context, request, cancel, &mut None, None)
    }

    /// Like [`Self::call_with_cancel`], additionally handing over reply text
    /// while the response arrives. The handed-over text is redacted against the
    /// credential of this call, also across pieces; the returned events are
    /// not, so persist the handed-over text. Lines are parsed batch by batch,
    /// which fits wire formats whose text lines stand alone, so only OpenAI
    /// chat is accepted. A non-2xx response hands over no text. A returned
    /// tool call that holds the credential of this call is dropped.
    pub fn call_streaming(
        &self,
        context: &CallContext,
        request: &ProviderRequest,
        cancel: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Vec<NormalizedEvent>, ProviderError> {
        if self.adapter.family() != WireFamily::OpenAiChat {
            return Err(ProviderError::UnsupportedFeature("streamed_text".into()));
        }
        self.call_inner(context, request, cancel, &mut None, Some(on_text))
    }

    /// Like [`Self::call`], additionally reporting the HTTP status of the
    /// provider response. The status stays `None` when no response arrived.
    pub(crate) fn call_reporting_status(
        &self,
        context: &CallContext,
        request: &ProviderRequest,
    ) -> (Result<Vec<NormalizedEvent>, ProviderError>, Option<u16>) {
        let mut status = None;
        let events = self.call_inner(context, request, &|| false, &mut status, None);
        (events, status)
    }

    fn call_inner(
        &self,
        context: &CallContext,
        request: &ProviderRequest,
        cancel: &dyn Fn() -> bool,
        http_status: &mut Option<u16>,
        on_text: Option<&mut dyn FnMut(&str)>,
    ) -> Result<Vec<NormalizedEvent>, ProviderError> {
        // Latched: an exchange abandoned on the signal stays `cancelled` even
        // when the credential broker reports it as a worker failure.
        let cancelled = std::cell::Cell::new(false);
        let signal = cancel;
        let cancel = &|| {
            cancelled.set(cancelled.get() || signal());
            cancelled.get()
        };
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
        let screen_tools = on_text.is_some();
        // This call's credential, to screen the tool calls of a streamed reply.
        let used_secret = std::cell::RefCell::new(None);
        let on_text = std::cell::RefCell::new(on_text);
        let send_request = |http_request: &HttpRequest,
                            secret: Option<&str>|
         -> Result<HttpResponse, TransportError> {
            let mut first_chunk = true;
            if screen_tools {
                *used_secret.borrow_mut() = secret.map(|secret| Redactor::new([secret]).ok());
            }
            let scoped = match secret {
                Some(secret) => Redactor::new([secret]).ok(),
                None => Some(Redactor::empty()),
            };
            let mut filter = scoped.as_ref().map(StreamRedactor::new);
            let mut partial_line = Vec::new();
            let text_of = |bytes: Vec<u8>| {
                let lines = HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: bytes,
                    truncated: false,
                };
                self.adapter
                    .parse_response_for_request_streamed(request, &lines, &|| false, true)
                    .into_iter()
                    .filter_map(|event| match event {
                        NormalizedEvent::TextDelta { text } => Some(text),
                        _ => None,
                    })
                    .collect::<String>()
            };
            let streamed = transport.send_cancellable(
                http_request,
                &mut |chunk| {
                    let mut listener = on_text.borrow_mut();
                    if let (Some(listener), Some(filter), true) =
                        (listener.as_mut(), filter.as_mut(), request.stream)
                    {
                        partial_line.extend_from_slice(chunk);
                        // Complete lines only; the rest waits for its end.
                        if let Some(end) = partial_line.iter().rposition(|b| *b == b'\n') {
                            let text = filter.push(&text_of(partial_line.drain(..=end).collect()));
                            if !text.is_empty() {
                                listener(&text);
                            }
                        }
                    }
                    if first_chunk || !request.stream {
                        first_chunk = false;
                        return true;
                    }
                    !cancel()
                },
                cancel,
            );
            // Releases an unterminated last line and the tail held back for
            // redaction, also after an error.
            if let (Some(listener), Some(filter)) = (on_text.borrow_mut().as_mut(), filter.as_mut())
            {
                let mut tail = String::new();
                if !partial_line.is_empty() {
                    partial_line.push(b'\n');
                    tail = filter.push(&text_of(std::mem::take(&mut partial_line)));
                }
                tail.push_str(&filter.finish());
                if !tail.is_empty() {
                    listener(&tail);
                }
            }
            let streamed = streamed?;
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
                send_request(&http_request, Some(secret))
            })
        } else {
            let http_request = self
                .adapter
                .build_http_request(request, None)
                .map_err(ProviderError::Adapter)?;
            send_request(&http_request, None).map_err(CredentialError::Transport)
        };

        let response = match response {
            Ok(response) => response,
            // An aborted stream returns `Ok`; an error after the signal fired
            // is the abandoned exchange.
            Err(_) if cancelled.get() => {
                return Ok(vec![NormalizedEvent::error(
                    ErrorKind::Cancelled,
                    None,
                    None,
                )]);
            }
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
        let mut events = self.adapter.parse_response_for_request_streamed(
            request,
            &response,
            cancel,
            aborted.get(),
        );
        if let Some(screen) = used_secret.into_inner() {
            events.retain(|event| match event {
                NormalizedEvent::ToolCall {
                    id,
                    name,
                    arguments_json,
                } => screen.as_ref().is_some_and(|screen| {
                    let call = serde_json::json!([id, name, arguments_json]);
                    matches!(screen.redact_json(&call), Ok(clean) if clean == call)
                }),
                _ => true,
            });
        }
        Ok(events)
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
