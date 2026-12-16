use std::str::FromStr;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::adapters::{
    AdapterError, AuthStyle, classify_error_code, classify_http_error, parse_authoritative_reset,
};
use crate::capability::ProviderRuntimeGate;
use crate::client::{
    CallContext, CredentialAccess, CredentialError, CredentialSource, CredentialState,
    enforce_project_and_consent,
};
use crate::contract::{ErrorKind, NormalizedEvent, ProviderKind, UsageSource};
use crate::transport::{HttpRequest, HttpResponse, Transport, split_base_url};
use synapbench_security::broker::BrokerTarget;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DecisionQuestion {
    Choice {
        id: String,
        prompt: String,
        choices: Vec<String>,
    },
    Score {
        id: String,
        prompt: String,
    },
    Noul {
        id: String,
        prompt: String,
    },
    Box {
        id: String,
        prompt: String,
    },
}

impl DecisionQuestion {
    fn id(&self) -> &str {
        match self {
            Self::Choice { id, .. }
            | Self::Score { id, .. }
            | Self::Noul { id, .. }
            | Self::Box { id, .. } => id,
        }
    }

    fn choices(&self) -> Option<&[String]> {
        match self {
            Self::Choice { choices, .. } => Some(choices),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DecisionAnswer {
    Choice {
        id: String,
        value: String,
    },
    Score {
        id: String,
        score: f64,
    },
    Noul {
        id: String,
        value: bool,
    },
    #[serde(rename = "box")]
    Box {
        id: String,
        coordinates: [f64; 4],
    },
}

impl DecisionAnswer {
    pub fn effect(&self) -> DecisionEffect {
        DecisionEffect::None
    }

    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Choice { .. } => "choice",
            Self::Score { .. } => "score",
            Self::Noul { .. } => "noul",
            Self::Box { .. } => "box",
        }
    }
}

/// Decision outputs are advice only; they can never create approval,
/// permission, grants or policy changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionEffect {
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionRequest {
    pub state: String,
    pub questions: Vec<DecisionQuestion>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionResult {
    pub provider: ProviderKind,
    pub model_version: String,
    pub answers: Vec<DecisionAnswer>,
    pub usage_input_tokens: Option<u64>,
    pub usage_source: UsageSource,
}

impl DecisionResult {
    pub fn effect(&self) -> DecisionEffect {
        DecisionEffect::None
    }

    pub fn answer(&self, id: &str) -> Option<&DecisionAnswer> {
        self.answers.iter().find(|answer| match answer {
            DecisionAnswer::Choice { id: answer_id, .. }
            | DecisionAnswer::Score { id: answer_id, .. }
            | DecisionAnswer::Noul { id: answer_id, .. }
            | DecisionAnswer::Box { id: answer_id, .. } => answer_id == id,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum DecisionOutcome {
    Answers(DecisionResult),
    FallbackToRules {
        kind: ErrorKind,
        visible_reason: String,
    },
}

impl DecisionOutcome {
    pub fn effect(&self) -> DecisionEffect {
        DecisionEffect::None
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DecisionError {
    #[error("decision request has no questions")]
    NoQuestions,
    #[error("decision request has too many questions")]
    TooManyQuestions,
    #[error("decision question id is duplicated or empty")]
    InvalidQuestion,
    #[error("decision adapter error: {0}")]
    Adapter(AdapterError),
    #[error("credential error: {0}")]
    Credential(String),
    #[error("transport refused: {0}")]
    TransportDenied(String),
    #[error("decision provider error: {0}")]
    Provider(String),
}

#[derive(Debug, Clone)]
pub struct DecisionAdapter {
    provider: ProviderKind,
    base_url: String,
    auth_style: AuthStyle,
    permission_status: String,
}

impl DecisionAdapter {
    pub fn laya() -> Self {
        Self {
            provider: ProviderKind::Laya,
            base_url: "https://api.laya.studio".into(),
            auth_style: AuthStyle::XApiKey,
            permission_status: "official_api_key_route".into(),
        }
    }

    pub fn jev() -> Self {
        Self {
            provider: ProviderKind::Jev,
            base_url: "https://api.typesafe.ai".into(),
            auth_style: AuthStyle::Bearer,
            permission_status: "official_api_key_route".into(),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    pub fn provider(&self) -> ProviderKind {
        self.provider
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth_style(&self) -> AuthStyle {
        self.auth_style
    }

    pub fn permission_status(&self) -> &str {
        &self.permission_status
    }

    pub fn endpoint(&self) -> Result<(String, String, u16, String), DecisionError> {
        split_base_url(&self.base_url)
            .map_err(|_| DecisionError::Adapter(AdapterError::InvalidBaseUrl))
    }

    pub fn build_http_request(
        &self,
        request: &DecisionRequest,
        secret: &str,
    ) -> Result<HttpRequest, DecisionError> {
        validate_questions(request).map_err(|_| DecisionError::InvalidQuestion)?;
        let (scheme, host, port, prefix) = self.endpoint()?;
        let path = format!("{prefix}/v1/systemone");
        let body = serde_json::to_vec(request).map_err(|_| DecisionError::InvalidQuestion)?;
        let mut http = HttpRequest::post(host, port, path, body);
        http.scheme = scheme;
        match self.auth_style {
            AuthStyle::Bearer => {
                http.headers
                    .push(("Authorization".into(), format!("Bearer {secret}")));
            }
            AuthStyle::XApiKey => {
                http.headers.push(("x-api-key".into(), secret.to_string()));
            }
            AuthStyle::None | AuthStyle::XGoogApiKey => {}
        }
        Ok(http)
    }

    pub fn parse_response(
        &self,
        request: &DecisionRequest,
        response: &HttpResponse,
    ) -> DecisionOutcome {
        if !(200..300).contains(&response.status) {
            let event = classify_http_error(response.status, &response.headers, &response.body);
            return fallback_from_event(&event);
        }
        match parse_decision_payload(self.provider, request, response) {
            Ok(result) => DecisionOutcome::Answers(result),
            Err(kind) => fallback(kind),
        }
    }
}

fn fallback(kind: ErrorKind) -> DecisionOutcome {
    DecisionOutcome::FallbackToRules {
        kind,
        visible_reason: kind.default_message().to_string(),
    }
}

fn fallback_from_event(event: &NormalizedEvent) -> DecisionOutcome {
    match event {
        NormalizedEvent::Error { kind, .. } => fallback(*kind),
        _ => fallback(ErrorKind::ServerError),
    }
}

pub fn validate_questions(request: &DecisionRequest) -> Result<(), DecisionError> {
    if request.questions.is_empty() {
        return Err(DecisionError::NoQuestions);
    }
    if request.questions.len() > 32 {
        return Err(DecisionError::TooManyQuestions);
    }
    let mut seen = std::collections::BTreeSet::new();
    for question in &request.questions {
        let id = question.id();
        if id.is_empty() || !seen.insert(id) {
            return Err(DecisionError::InvalidQuestion);
        }
        if let Some(choices) = question.choices()
            && choices.is_empty()
        {
            return Err(DecisionError::InvalidQuestion);
        }
    }
    Ok(())
}

fn parse_decision_payload(
    provider: ProviderKind,
    request: &DecisionRequest,
    response: &HttpResponse,
) -> Result<DecisionResult, ErrorKind> {
    let value: Value = serde_json::from_slice(&response.body).map_err(|_| ErrorKind::Malformed)?;
    if value.get("error").is_some() {
        let event = classify_http_error(200, &response.headers, &response.body);
        return match event {
            NormalizedEvent::Error { kind, .. } => Err(kind),
            _ => Err(ErrorKind::ServerError),
        };
    }
    let model_version = value
        .get("model_version")
        .or_else(|| value.get("model"))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or(ErrorKind::Malformed)?
        .to_string();
    let answers_array = value
        .get("answers")
        .and_then(Value::as_array)
        .ok_or(ErrorKind::Malformed)?;

    let mut answers = Vec::with_capacity(answers_array.len());
    let mut answered_ids = std::collections::BTreeSet::new();
    for raw in answers_array {
        let kind = raw
            .get("type")
            .and_then(Value::as_str)
            .ok_or(ErrorKind::Malformed)?;
        let id = raw
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or(ErrorKind::Malformed)?;
        let question = request
            .questions
            .iter()
            .find(|question| question.id() == id)
            .ok_or(ErrorKind::Malformed)?;
        if !answered_ids.insert(id.to_string()) {
            return Err(ErrorKind::Malformed);
        }
        let answer = match kind {
            "choice" => {
                let value = raw
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or(ErrorKind::Malformed)?;
                let choices = question.choices().ok_or(ErrorKind::Malformed)?;
                if !choices.iter().any(|choice| choice == value) {
                    return Err(ErrorKind::Malformed);
                }
                DecisionAnswer::Choice {
                    id: id.to_string(),
                    value: value.to_string(),
                }
            }
            "score" => {
                let score = raw
                    .get("score")
                    .and_then(Value::as_f64)
                    .ok_or(ErrorKind::Malformed)?;
                if !score.is_finite() || !(0.0..=1.0).contains(&score) {
                    return Err(ErrorKind::Malformed);
                }
                DecisionAnswer::Score {
                    id: id.to_string(),
                    score,
                }
            }
            "noul" => {
                let value = raw
                    .get("value")
                    .and_then(Value::as_bool)
                    .ok_or(ErrorKind::Malformed)?;
                DecisionAnswer::Noul {
                    id: id.to_string(),
                    value,
                }
            }
            "box" => {
                let coordinates = raw
                    .get("box")
                    .and_then(Value::as_array)
                    .ok_or(ErrorKind::Malformed)?;
                if coordinates.len() != 4 {
                    return Err(ErrorKind::Malformed);
                }
                let mut values = [0.0f64; 4];
                for (slot, item) in values.iter_mut().zip(coordinates) {
                    let number = item.as_f64().ok_or(ErrorKind::Malformed)?;
                    if !number.is_finite() {
                        return Err(ErrorKind::Malformed);
                    }
                    *slot = number;
                }
                DecisionAnswer::Box {
                    id: id.to_string(),
                    coordinates: values,
                }
            }
            _ => return Err(ErrorKind::Malformed),
        };
        answers.push(answer);
    }
    if answered_ids.len() != request.questions.len() {
        return Err(ErrorKind::Malformed);
    }
    let usage_input_tokens = value.pointer("/usage/input_tokens").and_then(Value::as_u64);
    let usage_source = if usage_input_tokens.is_some() {
        UsageSource::Reported
    } else {
        UsageSource::Unknown
    };
    Ok(DecisionResult {
        provider,
        model_version,
        answers,
        usage_input_tokens,
        usage_source,
    })
}

pub struct DecisionClient {
    adapter: DecisionAdapter,
    transport: Arc<dyn Transport>,
    credentials: Arc<dyn CredentialSource>,
    gate: Arc<dyn ProviderRuntimeGate>,
}

impl DecisionClient {
    pub fn new(
        adapter: DecisionAdapter,
        transport: Arc<dyn Transport>,
        credentials: Arc<dyn CredentialSource>,
        gate: Arc<dyn ProviderRuntimeGate>,
    ) -> Self {
        Self {
            adapter,
            transport,
            credentials,
            gate,
        }
    }

    pub fn call(
        &self,
        context: &CallContext,
        request: &DecisionRequest,
        model_id: &str,
        model_version: &str,
    ) -> Result<DecisionOutcome, DecisionError> {
        validate_questions(request)?;
        enforce_project_and_consent(
            self.adapter.provider(),
            &self.gate,
            context,
            model_id,
            model_version,
        )
        .map_err(|err| DecisionError::Provider(err.to_string()))?;
        if matches!(
            context.credential_state,
            CredentialState::Expired | CredentialState::Revoked
        ) {
            let kind = if context.credential_state == CredentialState::Expired {
                ErrorKind::AuthExpired
            } else {
                ErrorKind::AuthRevoked
            };
            return Ok(fallback(kind));
        }
        let (scheme, host, port, prefix) = self.adapter.endpoint()?;
        let path = format!("{prefix}/v1/systemone");
        let credential_ref = context
            .credential_ref
            .clone()
            .ok_or_else(|| DecisionError::Provider("credential unavailable".into()))?;
        let access = CredentialAccess {
            project_id: context.project_id.clone(),
            task_id: context.task_id.clone(),
            agent: context.agent.clone(),
            tool: context.tool.clone(),
            operation: context.operation.clone(),
            credential_ref,
            workflow: context.workflow.clone(),
            target: BrokerTarget {
                host: host.clone(),
                port,
                path: path.clone(),
                host_header: host.clone(),
                resolved_ip: host.clone(),
            },
        };
        let adapter = &self.adapter;
        let transport = Arc::clone(&self.transport);
        let response = self
            .credentials
            .execute(&access, &mut |secret| {
                let built = adapter
                    .build_http_request(request, secret)
                    .map_err(|_| crate::transport::TransportError::InvalidBaseUrl)?;
                // The broker access target must match the built request; both
                // use the adapter endpoint above.
                let _ = &built.scheme;
                transport.send(&built)
            })
            .map_err(|err| match err {
                CredentialError::Transport(
                    crate::transport::TransportError::LiveCallsDisabled(reason),
                ) => DecisionError::TransportDenied(reason),
                CredentialError::Transport(other) => DecisionError::Credential(other.to_string()),
                CredentialError::WaitingForCredential => {
                    DecisionError::Credential("waiting for credential".into())
                }
                CredentialError::Unavailable => {
                    DecisionError::Credential("credential unavailable".into())
                }
                CredentialError::RedactionFailed => {
                    DecisionError::Credential("redaction failed".into())
                }
                CredentialError::Denied => DecisionError::Credential("denied".into()),
            })?;
        let _ = (scheme, path);
        Ok(self.adapter.parse_response(request, &response))
    }
}

pub fn sample_decision_request() -> DecisionRequest {
    DecisionRequest {
        state: "A failing test was reported; decide the next step.".into(),
        questions: vec![
            DecisionQuestion::Choice {
                id: "route".into(),
                prompt: "Which route should handle the request?".into(),
                choices: vec!["rules".into(), "escalate".into()],
            },
            DecisionQuestion::Score {
                id: "confidence".into(),
                prompt: "How confident is the classification?".into(),
            },
            DecisionQuestion::Noul {
                id: "needs_review".into(),
                prompt: "Does this need owner review?".into(),
            },
            DecisionQuestion::Box {
                id: "region".into(),
                prompt: "Bounding box for the failing area.".into(),
            },
        ],
    }
}

/// Parse a provider kind from a decision adapter for diagnostics.
pub fn provider_from_name(name: &str) -> Option<ProviderKind> {
    ProviderKind::from_str(name).ok()
}

/// Expose authoritative reset parsing for decision fixtures that report
/// provider rate-limit headers.
pub fn decision_reset_hint(response: &HttpResponse) -> Option<i64> {
    parse_authoritative_reset(&response.headers)
}

pub fn decision_error_from_code(code: &str) -> DecisionOutcome {
    let event = classify_error_code(code, None, None);
    fallback_from_event(&event)
}
