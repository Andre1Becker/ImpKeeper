use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

/// Maximum serialized size of a single message part or text delta accepted by
/// the adapter contract.
pub const MAX_TEXT_BYTES: usize = 1_048_576;
/// Maximum number of tools accepted in one request.
pub const MAX_TOOLS: usize = 128;
/// Maximum size of accumulated tool-call arguments JSON.
pub const MAX_TOOL_ARGUMENTS_BYTES: usize = 65_536;
/// Maximum provider response body accepted by the fixture transport.
pub const MAX_RESPONSE_BYTES: usize = 4_194_304;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenAi,
    Anthropic,
    Gemini,
    Mistral,
    Kimi,
    DeepSeek,
    OllamaLocal,
    OpenAiCompatible,
    GeminiExperimental,
    Laya,
    Jev,
}

impl ProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::Mistral => "mistral",
            Self::Kimi => "kimi",
            Self::DeepSeek => "deepseek",
            Self::OllamaLocal => "ollama_local",
            Self::OpenAiCompatible => "openai_compatible",
            Self::GeminiExperimental => "gemini_experimental",
            Self::Laya => "laya",
            Self::Jev => "jev",
        }
    }

    pub fn is_local(self) -> bool {
        matches!(self, Self::OllamaLocal)
    }
}

impl fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("unknown provider kind: {0}")]
pub struct UnknownProviderKind(pub String);

impl FromStr for ProviderKind {
    type Err = UnknownProviderKind;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "openai" => Ok(Self::OpenAi),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            "mistral" => Ok(Self::Mistral),
            "kimi" => Ok(Self::Kimi),
            "deepseek" => Ok(Self::DeepSeek),
            "ollama_local" => Ok(Self::OllamaLocal),
            "openai_compatible" => Ok(Self::OpenAiCompatible),
            "gemini_experimental" => Ok(Self::GeminiExperimental),
            "laya" => Ok(Self::Laya),
            "jev" => Ok(Self::Jev),
            other => Err(UnknownProviderKind(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteClass {
    Official,
    Experimental,
}

impl RouteClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Experimental => "experimental",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// Tool calls of an assistant turn that is replayed to the provider.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<MessageToolCall>,
    /// Id of the replayed tool call that a `tool` message answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl Message {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    /// Whether this message is part of a replayed tool exchange.
    pub fn has_tool_history(&self) -> bool {
        !self.tool_calls.is_empty() || self.tool_call_id.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseFormat {
    #[default]
    Text,
    JsonObject,
    JsonSchema {
        name: String,
        schema: Value,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modality {
    Text,
    Image,
    Audio,
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Minimal,
    Low,
    Medium,
    High,
    ExtraHigh,
    Adaptive,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::ExtraHigh => "extra_high",
            Self::Adaptive => "adaptive",
        }
    }

    /// Explicit wire override for fixture contracts. `Adaptive` means no
    /// override is sent so the provider chooses; every other level is only
    /// sent when the capability snapshot declares it.
    pub fn wire_override(self) -> Option<&'static str> {
        match self {
            Self::Adaptive => None,
            other => Some(other.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderRequest {
    pub project_id: String,
    pub task_id: String,
    pub model_id: String,
    pub model_version: String,
    pub messages: Vec<Message>,
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
    #[serde(default)]
    pub response_format: ResponseFormat,
    #[serde(default)]
    pub modalities: Vec<Modality>,
    pub max_output_tokens: Option<u32>,
    pub stream: bool,
    pub effort: Option<Effort>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageSource {
    Reported,
    Calculated,
    Estimated,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CostEstimate {
    pub amount: f64,
    pub currency: String,
    pub source: UsageSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NormalizedEvent {
    TextDelta {
        text: String,
    },
    ReasoningDelta {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        arguments_json: Value,
    },
    Usage {
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        total_tokens: Option<u64>,
        cache_read_tokens: Option<u64>,
        cache_write_tokens: Option<u64>,
        reasoning_tokens: Option<u64>,
        source: UsageSource,
        cost: Option<CostEstimate>,
    },
    Done {
        stop_reason: String,
        provider_request_id: Option<String>,
    },
    Error {
        kind: ErrorKind,
        retry_after_s: Option<u64>,
        reset_at: Option<i64>,
        sanitized_message: String,
    },
}

impl NormalizedEvent {
    /// Serialize the event for persistence. Reasoning content is never stored:
    /// `reasoning_delta` becomes a presence marker without any text.
    pub fn persistable_payload(&self) -> Value {
        match self {
            Self::ReasoningDelta { .. } => json!({"type": "reasoning_delta", "present": true}),
            other => serde_json::to_value(other)
                .unwrap_or_else(|_| json!({"type": "serialization_error"})),
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Error { .. })
    }

    pub fn error(kind: ErrorKind, retry_after_s: Option<u64>, reset_at: Option<i64>) -> Self {
        Self::Error {
            kind,
            retry_after_s,
            reset_at,
            sanitized_message: kind.default_message().to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    RateLimited,
    QuotaExhausted,
    ContextOverflow,
    AuthExpired,
    AuthRevoked,
    Malformed,
    Disconnected,
    Timeout,
    Cancelled,
    InvalidRequest,
    ServerError,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RateLimited => "rate_limited",
            Self::QuotaExhausted => "quota_exhausted",
            Self::ContextOverflow => "context_overflow",
            Self::AuthExpired => "auth_expired",
            Self::AuthRevoked => "auth_revoked",
            Self::Malformed => "malformed",
            Self::Disconnected => "disconnected",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::InvalidRequest => "invalid_request",
            Self::ServerError => "server_error",
        }
    }

    /// Fixed sanitized message. Raw provider bodies are never forwarded.
    pub fn default_message(self) -> &'static str {
        match self {
            Self::RateLimited => "provider rate limit reached",
            Self::QuotaExhausted => "provider quota or budget exhausted",
            Self::ContextOverflow => "provider context window exceeded",
            Self::AuthExpired => "provider credential expired or invalid",
            Self::AuthRevoked => "provider credential revoked or forbidden",
            Self::Malformed => "malformed provider response",
            Self::Disconnected => "provider stream ended before terminal event",
            Self::Timeout => "provider request timed out",
            Self::Cancelled => "provider request cancelled",
            Self::InvalidRequest => "provider rejected the request",
            Self::ServerError => "provider server error",
        }
    }

    pub fn is_transient(self) -> bool {
        matches!(
            self,
            Self::RateLimited | Self::Disconnected | Self::Timeout | Self::ServerError
        )
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RequestValidationError {
    #[error("request has no messages")]
    NoMessages,
    #[error("message content exceeds size bound")]
    MessageTooLarge,
    #[error("too many tools")]
    TooManyTools,
    #[error("tool schema or name exceeds size bound")]
    ToolInvalid,
    #[error("unsupported effort level")]
    UnsupportedEffort,
    #[error("unsupported feature: {0}")]
    UnsupportedFeature(String),
    #[error("response format is invalid")]
    InvalidResponseFormat,
}

impl ProviderRequest {
    /// Validate bounds and shape before any credential or network access.
    pub fn validate_bounds(&self) -> Result<(), RequestValidationError> {
        if self.messages.is_empty() {
            return Err(RequestValidationError::NoMessages);
        }
        for message in &self.messages {
            if message.content.len() > MAX_TEXT_BYTES
                || message.tool_calls.len() > MAX_TOOLS
                || message.tool_calls.iter().any(|call| {
                    call.id.len() > 128
                        || call.name.len() > 128
                        || serde_json::to_vec(&call.arguments)
                            .map(|bytes| bytes.len() > MAX_TOOL_ARGUMENTS_BYTES)
                            .unwrap_or(true)
                })
                || message
                    .tool_call_id
                    .as_ref()
                    .is_some_and(|id| id.len() > 128)
            {
                return Err(RequestValidationError::MessageTooLarge);
            }
        }
        if self.tools.len() > MAX_TOOLS {
            return Err(RequestValidationError::TooManyTools);
        }
        for tool in &self.tools {
            if tool.name.is_empty()
                || tool.name.len() > 128
                || tool.description.len() > MAX_TOOL_ARGUMENTS_BYTES
                || serde_json::to_vec(&tool.schema)
                    .map(|bytes| bytes.len() > MAX_TOOL_ARGUMENTS_BYTES)
                    .unwrap_or(true)
            {
                return Err(RequestValidationError::ToolInvalid);
            }
        }
        if let ResponseFormat::JsonSchema { name, schema } = &self.response_format
            && (name.is_empty()
                || name.len() > 128
                || serde_json::to_vec(schema)
                    .map(|bytes| bytes.len() > MAX_TOOL_ARGUMENTS_BYTES)
                    .unwrap_or(true))
        {
            return Err(RequestValidationError::InvalidResponseFormat);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_content_is_never_persisted() {
        let event = NormalizedEvent::ReasoningDelta {
            text: "CANARY_REASONING_9F31".into(),
        };
        let payload = event.persistable_payload();
        assert_eq!(payload, json!({"type": "reasoning_delta", "present": true}));
        assert!(!payload.to_string().contains("CANARY_REASONING_9F31"));
    }

    #[test]
    fn request_bounds_fail_closed() {
        let request = ProviderRequest {
            project_id: "p".into(),
            task_id: "t".into(),
            model_id: "m".into(),
            model_version: "1".into(),
            messages: vec![],
            tools: vec![],
            response_format: ResponseFormat::Text,
            modalities: vec![Modality::Text],
            max_output_tokens: None,
            stream: true,
            effort: None,
            metadata: BTreeMap::new(),
        };
        assert_eq!(
            request.validate_bounds(),
            Err(RequestValidationError::NoMessages)
        );

        let mut non_streaming = ProviderRequest {
            messages: vec![Message::new(Role::User, "hi")],
            ..request
        };
        non_streaming.stream = false;
        assert!(non_streaming.validate_bounds().is_ok());
        non_streaming.stream = true;
        assert!(non_streaming.validate_bounds().is_ok());
    }

    #[test]
    fn provider_kind_round_trips() {
        for kind in [
            ProviderKind::OpenAi,
            ProviderKind::Anthropic,
            ProviderKind::Gemini,
            ProviderKind::Mistral,
            ProviderKind::Kimi,
            ProviderKind::DeepSeek,
            ProviderKind::OllamaLocal,
            ProviderKind::OpenAiCompatible,
            ProviderKind::GeminiExperimental,
            ProviderKind::Laya,
            ProviderKind::Jev,
        ] {
            assert_eq!(kind.to_string().parse::<ProviderKind>().unwrap(), kind);
        }
    }
}
