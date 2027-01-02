use std::collections::BTreeMap;

use serde_json::{Value, json};
use thiserror::Error;

use crate::capability::ModelCapabilities;
use crate::contract::{
    Effort, ErrorKind, MAX_TEXT_BYTES, MAX_TOOL_ARGUMENTS_BYTES, MAX_TOOLS, Message, Modality,
    NormalizedEvent, ProviderKind, ProviderRequest, ResponseFormat, Role, RouteClass, UsageSource,
};
use crate::gemini_cloudcode::{
    GEMINI_CLOUDCODE_BASE_URL, GEMINI_CLOUDCODE_GENERATE_PATH,
    GEMINI_CLOUDCODE_MAX_REQUEST_ID_BYTES, GEMINI_CLOUDCODE_REQUEST_TYPE,
    GEMINI_CLOUDCODE_STREAM_PATH, GEMINI_CLOUDCODE_USER_AGENT, GEMINI_CLOUDCODE_USER_AGENT_FIELD,
};
use crate::transport::{HttpRequest, HttpResponse, TransportError, split_base_url};
use impkeeper_core::live::strict_json_without_duplicate_keys;

/// Longest tool name or call id a provider may stream.
const MAX_TOOL_IDENT_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireFamily {
    OpenAiResponses,
    OpenAiChat,
    AnthropicMessages,
    GeminiGenerateContent,
    GeminiCloudCode,
    OllamaChat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStyle {
    None,
    Bearer,
    XApiKey,
    XGoogApiKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum AdapterError {
    #[error("invalid base URL")]
    InvalidBaseUrl,
    #[error("missing provider credential")]
    MissingCredential,
    #[error("invalid cloud code project id")]
    InvalidProject,
    #[error("tool history is not supported by this wire family")]
    UnsupportedToolHistory,
}

#[derive(Debug, Clone)]
pub struct ProviderAdapter {
    kind: ProviderKind,
    family: WireFamily,
    base_url: String,
    auth_style: AuthStyle,
    extra_headers: Vec<(String, String)>,
    route_class: RouteClass,
    experimental_notice: Option<String>,
    permission_status: String,
    experimental_opt_in: bool,
    /// Cloud Code project id of the experimental Gemini / Antigravity route;
    /// only set by `gemini_antigravity_subscription`.
    project_id: Option<String>,
}

impl ProviderAdapter {
    fn new(kind: ProviderKind, family: WireFamily, base_url: &str, auth_style: AuthStyle) -> Self {
        Self {
            kind,
            family,
            base_url: base_url.to_string(),
            auth_style,
            extra_headers: Vec::new(),
            route_class: RouteClass::Official,
            experimental_notice: None,
            permission_status: "official_api_route".into(),
            experimental_opt_in: false,
            project_id: None,
        }
    }

    pub fn openai() -> Self {
        Self::new(
            ProviderKind::OpenAi,
            WireFamily::OpenAiResponses,
            "https://api.openai.com",
            AuthStyle::Bearer,
        )
    }

    pub fn anthropic() -> Self {
        let mut adapter = Self::new(
            ProviderKind::Anthropic,
            WireFamily::AnthropicMessages,
            "https://api.anthropic.com",
            AuthStyle::XApiKey,
        );
        adapter
            .extra_headers
            .push(("anthropic-version".into(), "2023-06-01".into()));
        adapter
    }

    pub fn gemini() -> Self {
        Self::new(
            ProviderKind::Gemini,
            WireFamily::GeminiGenerateContent,
            "https://generativelanguage.googleapis.com",
            AuthStyle::XGoogApiKey,
        )
    }

    pub fn mistral() -> Self {
        Self::new(
            ProviderKind::Mistral,
            WireFamily::OpenAiChat,
            "https://api.mistral.ai",
            AuthStyle::Bearer,
        )
    }

    pub fn kimi() -> Self {
        Self::new(
            ProviderKind::Kimi,
            WireFamily::OpenAiChat,
            "https://api.moonshot.ai",
            AuthStyle::Bearer,
        )
    }

    pub fn deepseek() -> Self {
        Self::new(
            ProviderKind::DeepSeek,
            WireFamily::OpenAiChat,
            "https://api.deepseek.com",
            AuthStyle::Bearer,
        )
    }

    pub fn ollama_local() -> Self {
        Self::new(
            ProviderKind::OllamaLocal,
            WireFamily::OllamaChat,
            "http://localhost:11434",
            AuthStyle::None,
        )
    }

    pub fn openai_compatible(base_url: impl Into<String>) -> Self {
        let mut adapter = Self::new(
            ProviderKind::OpenAiCompatible,
            WireFamily::OpenAiChat,
            &base_url.into(),
            AuthStyle::Bearer,
        );
        adapter.permission_status = "endpoint_defined_permissions".into();
        adapter
    }

    pub fn gemini_experimental() -> Self {
        Self {
            kind: ProviderKind::GeminiExperimental,
            family: WireFamily::GeminiGenerateContent,
            base_url: "https://cloudcode-pa.googleapis.com".into(),
            auth_style: AuthStyle::Bearer,
            extra_headers: Vec::new(),
            route_class: RouteClass::Experimental,
            experimental_notice: Some(
                "experimental Gemini account route: per-account opt-in; provider terms may prohibit third-party use and may block the route (ADR 0009)"
                    .into(),
            ),
            permission_status:
                "reported_by_owner; provider terms prohibit third-party account emulation without written authorization"
                    .into(),
            experimental_opt_in: false,
            project_id: None,
        }
    }

    /// Experimental OpenAI Codex subscription OAuth route (ADR 0009, Round 20
    /// Q265): Responses wire family against the Codex backend with a bearer
    /// OAuth token and harness-emulation identity headers.
    pub fn openai_subscription() -> Self {
        Self {
            kind: ProviderKind::OpenAi,
            family: WireFamily::OpenAiResponses,
            base_url: "https://chatgpt.com/backend-api/codex".into(),
            auth_style: AuthStyle::Bearer,
            extra_headers: vec![
                (
                    "User-Agent".into(),
                    crate::subscription::IMPKEEPER_USER_AGENT.into(),
                ),
                (
                    "originator".into(),
                    crate::subscription::IMPKEEPER_ORIGINATOR.into(),
                ),
            ],
            route_class: RouteClass::Experimental,
            experimental_notice: Some(
                crate::subscription::SubscriptionRoute::OpenAiCodex
                    .experimental_notice()
                    .into(),
            ),
            permission_status: crate::subscription::SubscriptionRoute::OpenAiCodex
                .permission_status()
                .into(),
            experimental_opt_in: false,
            project_id: None,
        }
    }

    /// Experimental Anthropic Claude Code subscription OAuth route (ADR 0009,
    /// Round 20 Q265): Messages wire family with a bearer OAuth token and the
    /// Claude Code identity headers.
    pub fn anthropic_subscription() -> Self {
        Self {
            kind: ProviderKind::Anthropic,
            family: WireFamily::AnthropicMessages,
            base_url: "https://api.anthropic.com".into(),
            auth_style: AuthStyle::Bearer,
            extra_headers: vec![
                (
                    "anthropic-version".into(),
                    crate::subscription::ANTHROPIC_VERSION.into(),
                ),
                (
                    "anthropic-beta".into(),
                    crate::subscription::ANTHROPIC_OAUTH_BETA.into(),
                ),
                (
                    "user-agent".into(),
                    crate::subscription::CLAUDE_CODE_USER_AGENT.into(),
                ),
                ("x-app".into(), "cli".into()),
            ],
            route_class: RouteClass::Experimental,
            experimental_notice: Some(
                crate::subscription::SubscriptionRoute::AnthropicClaudeCode
                    .experimental_notice()
                    .into(),
            ),
            permission_status: crate::subscription::SubscriptionRoute::AnthropicClaudeCode
                .permission_status()
                .into(),
            experimental_opt_in: false,
            project_id: None,
        }
    }

    /// Experimental Gemini / Antigravity Cloud Code inference route (ADR 0009,
    /// Round 20 Q265): bearer Google OAuth token and the documented Cloud Code
    /// envelope against `v1internal:streamGenerateContent?alt=sse`. The
    /// `project_id` comes from the `v1internal:loadCodeAssist` discovery step
    /// and must be validated with `gemini_cloudcode::valid_cloudcode_project`
    /// before construction.
    pub fn gemini_antigravity_subscription(project_id: impl Into<String>) -> Self {
        Self {
            kind: ProviderKind::Gemini,
            family: WireFamily::GeminiCloudCode,
            base_url: GEMINI_CLOUDCODE_BASE_URL.into(),
            auth_style: AuthStyle::Bearer,
            extra_headers: vec![("User-Agent".into(), GEMINI_CLOUDCODE_USER_AGENT.into())],
            route_class: RouteClass::Experimental,
            experimental_notice: Some(
                crate::subscription::SubscriptionRoute::GeminiAntigravity
                    .experimental_notice()
                    .into(),
            ),
            permission_status: crate::subscription::SubscriptionRoute::GeminiAntigravity
                .permission_status()
                .into(),
            experimental_opt_in: false,
            project_id: Some(project_id.into()),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_headers.push((name.into(), value.into()));
        self
    }

    pub fn with_experimental_opt_in(mut self, opt_in: bool) -> Self {
        self.experimental_opt_in = opt_in;
        self
    }

    pub fn kind(&self) -> ProviderKind {
        self.kind
    }

    pub fn family(&self) -> WireFamily {
        self.family
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth_style(&self) -> AuthStyle {
        self.auth_style
    }

    pub fn requires_credential(&self) -> bool {
        self.auth_style != AuthStyle::None
    }

    pub fn route_class(&self) -> RouteClass {
        self.route_class
    }

    pub fn experimental_notice(&self) -> Option<&str> {
        self.experimental_notice.as_deref()
    }

    pub fn permission_status(&self) -> &str {
        &self.permission_status
    }

    pub fn experimental_opt_in(&self) -> bool {
        self.experimental_opt_in
    }

    pub fn supports_route(&self) -> bool {
        self.route_class != RouteClass::Experimental || self.experimental_opt_in
    }

    pub fn endpoint(&self, model_id: &str) -> Result<Endpoint, AdapterError> {
        self.endpoint_for(model_id, true)
    }

    /// Stream-aware endpoint: the Gemini routes switch between their
    /// streaming SSE path and the non-streaming generate path; every other
    /// family uses one endpoint for both modes.
    pub fn endpoint_for(&self, model_id: &str, stream: bool) -> Result<Endpoint, AdapterError> {
        if self.family == WireFamily::GeminiCloudCode
            && !crate::gemini_cloudcode::valid_cloudcode_project(
                self.project_id.as_deref().unwrap_or(""),
            )
        {
            return Err(AdapterError::InvalidProject);
        }
        let (scheme, host, port, prefix) =
            split_base_url(&self.base_url).map_err(|_| AdapterError::InvalidBaseUrl)?;
        let raw_path = match self.family {
            WireFamily::OpenAiResponses => {
                if self.route_class == RouteClass::Experimental {
                    // Codex subscription backend: /backend-api/codex/responses
                    "/responses".to_string()
                } else {
                    "/v1/responses".to_string()
                }
            }
            WireFamily::OpenAiChat => {
                if self.kind == ProviderKind::DeepSeek {
                    "/chat/completions".to_string()
                } else {
                    "/v1/chat/completions".to_string()
                }
            }
            WireFamily::AnthropicMessages => "/v1/messages".to_string(),
            WireFamily::GeminiGenerateContent => {
                if stream {
                    format!("/v1beta/models/{model_id}:streamGenerateContent?alt=sse")
                } else {
                    format!("/v1beta/models/{model_id}:generateContent")
                }
            }
            WireFamily::GeminiCloudCode => {
                if stream {
                    GEMINI_CLOUDCODE_STREAM_PATH.to_string()
                } else {
                    GEMINI_CLOUDCODE_GENERATE_PATH.to_string()
                }
            }
            WireFamily::OllamaChat => "/api/chat".to_string(),
        };
        let path = if prefix.is_empty() {
            raw_path
        } else {
            format!("{prefix}{raw_path}")
        };
        Ok(Endpoint {
            scheme,
            host,
            port,
            path,
        })
    }

    /// Replayed tool exchanges are only serialized on the OpenAI-compatible
    /// chat wire family; every other family fails closed instead of dropping
    /// the tool-call pairing.
    pub fn supports_history(&self, request: &ProviderRequest) -> bool {
        self.family == WireFamily::OpenAiChat
            || !request.messages.iter().any(Message::has_tool_history)
    }

    pub fn build_http_request(
        &self,
        request: &ProviderRequest,
        secret: Option<&str>,
    ) -> Result<HttpRequest, AdapterError> {
        if !self.supports_history(request) {
            return Err(AdapterError::UnsupportedToolHistory);
        }
        let endpoint = self.endpoint_for(&request.model_id, request.stream)?;
        let body = serde_json::to_vec(&self.build_body(request))
            .map_err(|_| AdapterError::InvalidBaseUrl)?;
        let mut http = HttpRequest::post(endpoint.host, endpoint.port, endpoint.path, body);
        http.scheme = endpoint.scheme;
        for (name, value) in &self.extra_headers {
            http.headers.push((name.clone(), value.clone()));
        }
        if self.family == WireFamily::GeminiCloudCode {
            let accept = if request.stream {
                "text/event-stream"
            } else {
                "application/json"
            };
            http.headers.push(("Accept".into(), accept.into()));
        }
        match self.auth_style {
            AuthStyle::None => {}
            AuthStyle::Bearer => {
                let secret = secret.ok_or(AdapterError::MissingCredential)?;
                http.headers
                    .push(("Authorization".into(), format!("Bearer {secret}")));
            }
            AuthStyle::XApiKey => {
                let secret = secret.ok_or(AdapterError::MissingCredential)?;
                http.headers.push(("x-api-key".into(), secret.to_string()));
            }
            AuthStyle::XGoogApiKey => {
                let secret = secret.ok_or(AdapterError::MissingCredential)?;
                http.headers
                    .push(("x-goog-api-key".into(), secret.to_string()));
            }
        }
        if self.kind == ProviderKind::OpenAi && self.route_class == RouteClass::Experimental {
            let secret = secret.ok_or(AdapterError::MissingCredential)?;
            for (name, value) in crate::subscription::openai_codex_account_headers(secret) {
                http.headers.push((name, value));
            }
        }
        Ok(http)
    }

    fn build_body(&self, request: &ProviderRequest) -> Value {
        let effort = request.effort.and_then(Effort::wire_override);
        match self.family {
            WireFamily::OpenAiResponses => {
                // The experimental OpenAI Codex subscription backend rejects a
                // role message whose content is a plain string (400) and
                // requires `instructions` plus `store: false`; the official
                // OpenAI Responses route keeps the string content shorthand.
                let codex_backend = self.route_class == RouteClass::Experimental
                    && self.kind == ProviderKind::OpenAi;
                let mut body = json!({
                    "model": request.model_id,
                    "stream": request.stream,
                    "input": request.messages.iter().map(|m| {
                        if codex_backend {
                            json!({
                                "role": role_name(m.role),
                                "content": [{
                                    "type": if m.role == Role::Assistant { "output_text" } else { "input_text" },
                                    "text": m.content,
                                }],
                            })
                        } else {
                            json!({
                                "role": role_name(m.role),
                                "content": m.content,
                            })
                        }
                    }).collect::<Vec<_>>(),
                });
                if codex_backend {
                    body["instructions"] = json!(crate::subscription::CODEX_BACKEND_INSTRUCTIONS);
                    body["store"] = json!(false);
                }
                if let Some(max) = request.max_output_tokens {
                    body["max_output_tokens"] = json!(max);
                }
                if let Some(effort) = effort {
                    body["reasoning"] = json!({"effort": effort});
                }
                if !request.tools.is_empty() {
                    body["tools"] = Value::Array(
                        request
                            .tools
                            .iter()
                            .map(|tool| {
                                json!({
                                    "type": "function",
                                    "name": tool.name,
                                    "description": tool.description,
                                    "parameters": tool.schema,
                                })
                            })
                            .collect(),
                    );
                }
                match &request.response_format {
                    ResponseFormat::Text => {}
                    ResponseFormat::JsonObject => {
                        body["text"] = json!({"format": {"type": "json_object"}});
                    }
                    ResponseFormat::JsonSchema { name, schema } => {
                        body["text"] = json!({
                            "format": {
                                "type": "json_schema",
                                "name": name,
                                "schema": schema,
                                "strict": true,
                            }
                        });
                    }
                }
                body
            }
            WireFamily::OpenAiChat => {
                let mut body = json!({
                    "model": request.model_id,
                    "stream": request.stream,
                    "messages": request.messages.iter().map(chat_message).collect::<Vec<_>>(),
                });
                // DeepSeek enables thinking by default. In a tool conversation
                // that spends the output budget on reasoning and obliges the
                // client to replay it, which ImpKeeper never stores, so it is
                // switched off explicitly (ADR 0143).
                let tool_conversation = !request.tools.is_empty()
                    || request.messages.iter().any(Message::has_tool_history);
                if tool_conversation
                    && effort.is_none()
                    && (self.kind == ProviderKind::DeepSeek
                        || request.model_id.starts_with("deepseek-"))
                {
                    body["thinking"] = json!({"type": "disabled"});
                }
                if request.stream {
                    body["stream_options"] = json!({"include_usage": true});
                }
                if let Some(max) = request.max_output_tokens {
                    body["max_tokens"] = json!(max);
                }
                if let Some(effort) = effort {
                    body["reasoning_effort"] = json!(effort);
                }
                if !request.tools.is_empty() {
                    body["tools"] = Value::Array(
                        request
                            .tools
                            .iter()
                            .map(|tool| {
                                json!({
                                    "type": "function",
                                    "function": {
                                        "name": tool.name,
                                        "description": tool.description,
                                        "parameters": tool.schema,
                                    }
                                })
                            })
                            .collect(),
                    );
                }
                match &request.response_format {
                    ResponseFormat::Text => {}
                    ResponseFormat::JsonObject => {
                        body["response_format"] = json!({"type": "json_object"});
                    }
                    ResponseFormat::JsonSchema { name, schema } => {
                        body["response_format"] = json!({
                            "type": "json_schema",
                            "json_schema": {
                                "name": name,
                                "schema": schema,
                                "strict": true,
                            }
                        });
                    }
                }
                body
            }
            WireFamily::AnthropicMessages => {
                let system_parts = request
                    .messages
                    .iter()
                    .filter(|m| m.role == Role::System)
                    .map(|m| m.content.clone())
                    .collect::<Vec<_>>();
                let messages = request
                    .messages
                    .iter()
                    .filter(|m| m.role != Role::System)
                    .map(|m| {
                        json!({
                            "role": match m.role {
                                Role::Assistant => "assistant",
                                _ => "user",
                            },
                            "content": m.content,
                        })
                    })
                    .collect::<Vec<_>>();
                let mut body = json!({
                    "model": request.model_id,
                    "max_tokens": request.max_output_tokens.unwrap_or(1024),
                    "stream": request.stream,
                    "messages": messages,
                });
                if self.route_class == RouteClass::Experimental
                    && self.kind == ProviderKind::Anthropic
                {
                    // Claude Code OAuth identity: the system field opens with
                    // the Claude Code system block, followed by any system
                    // messages as text blocks.
                    let mut blocks = vec![json!({
                        "type": "text",
                        "text": crate::subscription::CLAUDE_CODE_SYSTEM_PREFIX,
                    })];
                    for part in &system_parts {
                        blocks.push(json!({"type": "text", "text": part}));
                    }
                    body["system"] = json!(blocks);
                } else if !system_parts.is_empty() {
                    body["system"] = json!(system_parts.join("\n"));
                }
                if !request.tools.is_empty() {
                    body["tools"] = Value::Array(
                        request
                            .tools
                            .iter()
                            .map(|tool| {
                                json!({
                                    "name": tool.name,
                                    "description": tool.description,
                                    "input_schema": tool.schema,
                                })
                            })
                            .collect(),
                    );
                }
                let mut output_config = serde_json::Map::new();
                if let Some(effort) = effort {
                    output_config.insert("effort".into(), json!(effort));
                }
                match &request.response_format {
                    ResponseFormat::Text => {}
                    ResponseFormat::JsonObject => {
                        output_config.insert("format".into(), json!({"type": "json_object"}));
                    }
                    ResponseFormat::JsonSchema { name, schema } => {
                        output_config.insert(
                            "format".into(),
                            json!({"type": "json_schema", "name": name, "schema": schema}),
                        );
                    }
                }
                if !output_config.is_empty() {
                    body["output_config"] = Value::Object(output_config);
                }
                body
            }
            WireFamily::GeminiGenerateContent => gemini_request_body(request, effort),
            WireFamily::GeminiCloudCode => {
                let project = self.project_id.clone().unwrap_or_default();
                json!({
                    "project": project,
                    "model": request.model_id,
                    "request": gemini_request_body(request, effort),
                    "requestType": GEMINI_CLOUDCODE_REQUEST_TYPE,
                    "userAgent": GEMINI_CLOUDCODE_USER_AGENT_FIELD,
                    "requestId": cloudcode_request_id(request),
                })
            }
            WireFamily::OllamaChat => {
                let mut body = json!({
                    "model": request.model_id,
                    "stream": request.stream,
                    "messages": request.messages.iter().map(|m| json!({
                        "role": role_name(m.role),
                        "content": m.content,
                    })).collect::<Vec<_>>(),
                });
                if let Some(max) = request.max_output_tokens {
                    body["options"] = json!({"num_predict": max});
                }
                if let Some(effort) = effort {
                    body["think"] = json!(effort);
                }
                if !request.tools.is_empty() {
                    body["tools"] = Value::Array(
                        request
                            .tools
                            .iter()
                            .map(|tool| {
                                json!({
                                    "type": "function",
                                    "function": {
                                        "name": tool.name,
                                        "description": tool.description,
                                        "parameters": tool.schema,
                                    }
                                })
                            })
                            .collect(),
                    );
                }
                match &request.response_format {
                    ResponseFormat::Text => {}
                    ResponseFormat::JsonObject => body["format"] = json!("json"),
                    ResponseFormat::JsonSchema { schema, .. } => body["format"] = schema.clone(),
                }
                body
            }
        }
    }

    /// Parse a streaming provider response (convenience wrapper for fixtures
    /// that exercise SSE bodies directly).
    pub fn parse_response(&self, response: &HttpResponse) -> Vec<NormalizedEvent> {
        self.parse_response_cancellable(response, &|| false)
    }

    /// Parse a streaming provider response while checking the caller's
    /// cancellation signal between stream lines. Cancellation terminates with
    /// one `cancelled` error event and never emits `done`.
    pub fn parse_response_cancellable(
        &self,
        response: &HttpResponse,
        cancel: &dyn Fn() -> bool,
    ) -> Vec<NormalizedEvent> {
        self.parse_response_for_stream_mode(response, true, cancel, false)
    }

    /// Parse a provider response according to the request's stream mode:
    /// streaming requests use the family SSE parser, non-streaming requests
    /// parse the complete JSON response body into the same normalized event
    /// sequence.
    pub fn parse_response_for_request(
        &self,
        request: &ProviderRequest,
        response: &HttpResponse,
    ) -> Vec<NormalizedEvent> {
        self.parse_response_for_request_cancellable(request, response, &|| false)
    }

    pub fn parse_response_for_request_cancellable(
        &self,
        request: &ProviderRequest,
        response: &HttpResponse,
        cancel: &dyn Fn() -> bool,
    ) -> Vec<NormalizedEvent> {
        self.parse_response_for_stream_mode(response, request.stream, cancel, false)
    }

    /// Parse the partial body of a streaming response whose transport read was
    /// aborted mid-stream: only complete SSE lines are parsed, parsed partial
    /// deltas stay, any `usage`/`done` success sequence is discarded and the
    /// sequence ends with one terminal `cancelled` error (a terminal provider
    /// or malformed error from the accepted complete lines is kept).
    pub(crate) fn parse_response_for_request_streamed(
        &self,
        request: &ProviderRequest,
        response: &HttpResponse,
        cancel: &dyn Fn() -> bool,
        aborted: bool,
    ) -> Vec<NormalizedEvent> {
        self.parse_response_for_stream_mode(response, request.stream, cancel, aborted)
    }

    fn parse_response_for_stream_mode(
        &self,
        response: &HttpResponse,
        stream: bool,
        cancel: &dyn Fn() -> bool,
        aborted: bool,
    ) -> Vec<NormalizedEvent> {
        if !(200..300).contains(&response.status) {
            let event = if self.family == WireFamily::GeminiCloudCode {
                classify_cloudcode_http_error(response.status, &response.headers, &response.body)
            } else {
                classify_http_error(response.status, &response.headers, &response.body)
            };
            return vec![event];
        }
        let raw_body = response.body_text_lossy();
        let mut collector = Collector::default();
        if stream {
            let no_cancel = || false;
            let (body, parse_cancel): (&str, &dyn Fn() -> bool) = if aborted {
                (complete_stream_lines(&raw_body), &no_cancel)
            } else {
                (&raw_body, cancel)
            };
            match self.family {
                WireFamily::OpenAiResponses => {
                    parse_openai_responses(body, &mut collector, parse_cancel)
                }
                WireFamily::OpenAiChat => parse_openai_chat(body, &mut collector, parse_cancel),
                WireFamily::AnthropicMessages => {
                    parse_anthropic(body, &mut collector, parse_cancel)
                }
                WireFamily::GeminiGenerateContent => {
                    parse_gemini(body, &mut collector, parse_cancel)
                }
                WireFamily::GeminiCloudCode => {
                    parse_gemini_cloudcode(body, &mut collector, parse_cancel)
                }
                WireFamily::OllamaChat => parse_ollama(body, &mut collector, parse_cancel),
            }
            if aborted {
                collector.finish_aborted();
            } else if !collector.terminal {
                if cancel() {
                    collector.fail(ErrorKind::Cancelled);
                } else {
                    collector.fail(ErrorKind::Disconnected);
                }
            }
        } else {
            match self.family {
                WireFamily::OpenAiResponses => {
                    parse_openai_responses_full(&raw_body, &mut collector)
                }
                WireFamily::OpenAiChat => parse_openai_chat_full(&raw_body, &mut collector),
                WireFamily::AnthropicMessages => parse_anthropic_full(&raw_body, &mut collector),
                WireFamily::GeminiGenerateContent => {
                    parse_gemini_full(&raw_body, &mut collector, false)
                }
                WireFamily::GeminiCloudCode => parse_gemini_full(&raw_body, &mut collector, true),
                WireFamily::OllamaChat => parse_ollama_full(&raw_body, &mut collector),
            }
            if !collector.terminal && !collector.failed {
                collector.fail(ErrorKind::Malformed);
            }
        }
        collector.events
    }
}

/// Prefix of a partial streaming body ending at the last complete newline; an
/// unterminated trailing line is discarded instead of parsed malformed.
fn complete_stream_lines(body: &str) -> &str {
    match body.rfind('\n') {
        Some(index) => &body[..=index],
        None => "",
    }
}

/// Gemini-shaped request body shared by the official Gemini route and the
/// experimental Gemini / Antigravity Cloud Code envelope.
fn gemini_request_body(request: &ProviderRequest, effort: Option<&str>) -> Value {
    let contents = request
        .messages
        .iter()
        .map(|m| {
            json!({
                "role": if m.role == Role::Assistant { "model" } else { "user" },
                "parts": [{"text": m.content}],
            })
        })
        .collect::<Vec<_>>();
    let mut generation_config = serde_json::Map::new();
    if let Some(max) = request.max_output_tokens {
        generation_config.insert("maxOutputTokens".into(), json!(max));
    }
    if let Some(effort) = effort {
        generation_config.insert("thinkingConfig".into(), json!({"thinkingLevel": effort}));
    }
    match &request.response_format {
        ResponseFormat::Text => {}
        ResponseFormat::JsonObject => {
            generation_config.insert("responseMimeType".into(), json!("application/json"));
        }
        ResponseFormat::JsonSchema { schema, .. } => {
            generation_config.insert("responseMimeType".into(), json!("application/json"));
            generation_config.insert("responseSchema".into(), schema.clone());
        }
    }
    let mut body = json!({"contents": contents});
    if !generation_config.is_empty() {
        body["generationConfig"] = Value::Object(generation_config);
    }
    if !request.tools.is_empty() {
        body["tools"] = json!([{
            "functionDeclarations": request.tools.iter().map(|tool| json!({
                "name": tool.name,
                "description": tool.description,
                "parameters": tool.schema,
            })).collect::<Vec<_>>()
        }]);
    }
    body
}

/// Bounded opaque request id of the Cloud Code envelope, derived
/// deterministically from the trusted-host project and task ids.
fn cloudcode_request_id(request: &ProviderRequest) -> String {
    let raw = format!("agent-{}-{}", request.project_id, request.task_id);
    let mut out = String::new();
    for ch in raw.chars() {
        if out.len() >= GEMINI_CLOUDCODE_MAX_REQUEST_ID_BYTES {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    if out.is_empty() {
        out.push_str("agent-impkeeper");
    }
    out
}

/// One OpenAI-compatible chat message, including a replayed tool exchange.
fn chat_message(message: &Message) -> Value {
    let mut value = json!({
        "role": role_name(message.role),
        "content": message.content,
    });
    if !message.tool_calls.is_empty() {
        value["tool_calls"] = message
            .tool_calls
            .iter()
            .map(|call| {
                json!({
                    "id": call.id,
                    "type": "function",
                    "function": {
                        "name": call.name,
                        "arguments": call.arguments.to_string(),
                    },
                })
            })
            .collect();
    }
    if let Some(id) = &message.tool_call_id {
        value["tool_call_id"] = json!(id);
    }
    value
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

#[derive(Debug, Clone, Default)]
struct UsageFields {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
    reasoning_tokens: Option<u64>,
}

impl UsageFields {
    fn is_empty(&self) -> bool {
        self.input_tokens.is_none()
            && self.output_tokens.is_none()
            && self.total_tokens.is_none()
            && self.cache_read_tokens.is_none()
            && self.cache_write_tokens.is_none()
            && self.reasoning_tokens.is_none()
    }

    fn merge(&mut self, other: &UsageFields) -> bool {
        let mut any = false;
        for (target, source) in [
            (&mut self.input_tokens, other.input_tokens),
            (&mut self.output_tokens, other.output_tokens),
            (&mut self.total_tokens, other.total_tokens),
            (&mut self.cache_read_tokens, other.cache_read_tokens),
            (&mut self.cache_write_tokens, other.cache_write_tokens),
            (&mut self.reasoning_tokens, other.reasoning_tokens),
        ] {
            if let Some(value) = source {
                *target = Some(value);
                any = true;
            }
        }
        any
    }
}

#[derive(Debug, Default)]
struct PartialTool {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Debug, Default)]
struct Collector {
    events: Vec<NormalizedEvent>,
    tools: BTreeMap<usize, PartialTool>,
    usage: UsageFields,
    usage_reported: bool,
    text_bytes: usize,
    tool_calls_emitted: bool,
    provider_request_id: Option<String>,
    stop_reason: Option<String>,
    terminal: bool,
    failed: bool,
}

impl Collector {
    fn fail(&mut self, kind: ErrorKind) {
        if self.failed || self.terminal {
            return;
        }
        self.fail_with(NormalizedEvent::error(kind, None, None));
    }

    fn fail_with(&mut self, event: NormalizedEvent) {
        if self.failed || self.terminal {
            return;
        }
        // Tokens the provider reported before failing were still spent.
        // A cancelled response never carries usage (ADR 0085).
        let cancelled = matches!(
            event,
            NormalizedEvent::Error {
                kind: ErrorKind::Cancelled,
                ..
            }
        );
        if self.usage_reported && !cancelled {
            let usage = self.usage_event();
            self.events.push(usage);
        }
        self.events.push(event);
        self.failed = true;
        self.terminal = true;
    }

    fn push_text(&mut self, text: &str) {
        if self.failed || self.terminal || text.is_empty() {
            return;
        }
        self.text_bytes = self.text_bytes.saturating_add(text.len());
        if self.text_bytes > MAX_TEXT_BYTES {
            self.fail(ErrorKind::Malformed);
            return;
        }
        self.events.push(NormalizedEvent::TextDelta {
            text: text.to_string(),
        });
    }

    fn push_reasoning(&mut self, text: &str) {
        if self.failed || self.terminal || text.is_empty() {
            return;
        }
        self.text_bytes = self.text_bytes.saturating_add(text.len());
        if self.text_bytes > MAX_TEXT_BYTES {
            self.fail(ErrorKind::Malformed);
            return;
        }
        self.events.push(NormalizedEvent::ReasoningDelta {
            text: text.to_string(),
        });
    }

    fn merge_usage(&mut self, usage: UsageFields) {
        if self.usage.merge(&usage) {
            self.usage_reported = true;
        }
    }

    fn tool_entry(&mut self, index: usize) -> &mut PartialTool {
        self.tools.entry(index).or_default()
    }

    fn push_tool_direct(&mut self, id: String, name: String, arguments: Value) {
        if self.failed || self.terminal {
            return;
        }
        match serde_json::to_vec(&arguments) {
            Ok(bytes) if bytes.len() > MAX_TOOL_ARGUMENTS_BYTES => {
                self.fail(ErrorKind::Malformed);
            }
            Ok(_) if name.is_empty() => {
                self.fail(ErrorKind::Malformed);
            }
            _ => {
                self.tool_calls_emitted = true;
                self.events.push(NormalizedEvent::ToolCall {
                    id,
                    name,
                    arguments_json: arguments,
                });
            }
        }
    }

    fn finish_tools(&mut self) {
        if self.failed || self.terminal || self.tools.is_empty() {
            return;
        }
        let tools = std::mem::take(&mut self.tools);
        if tools.len() > MAX_TOOLS {
            self.fail(ErrorKind::Malformed);
            return;
        }
        for (index, tool) in tools {
            if tool.name.is_empty()
                || tool.name.len() > MAX_TOOL_IDENT_BYTES
                || tool.id.len() > MAX_TOOL_IDENT_BYTES
            {
                self.fail(ErrorKind::Malformed);
                return;
            }
            let raw = if tool.arguments.trim().is_empty() {
                "{}"
            } else {
                tool.arguments.as_str()
            };
            if raw.len() > MAX_TOOL_ARGUMENTS_BYTES {
                self.fail(ErrorKind::Malformed);
                return;
            }
            let parsed: Value = match serde_json::from_str(raw) {
                Ok(value) => value,
                Err(_) => {
                    self.fail(ErrorKind::Malformed);
                    return;
                }
            };
            let id = if tool.id.is_empty() {
                format!("tool-{}", index.saturating_add(1))
            } else {
                tool.id
            };
            self.events.push(NormalizedEvent::ToolCall {
                id,
                name: tool.name,
                arguments_json: parsed,
            });
        }
    }

    fn usage_event(&self) -> NormalizedEvent {
        let mut fields = self.usage.clone();
        let mut derived = false;
        if fields.total_tokens.is_none()
            && let (Some(input), Some(output)) = (fields.input_tokens, fields.output_tokens)
        {
            fields.total_tokens = Some(input.saturating_add(output));
            derived = true;
        }
        let source = if !self.usage_reported && fields.is_empty() {
            UsageSource::Unknown
        } else if derived {
            UsageSource::Calculated
        } else {
            UsageSource::Reported
        };
        NormalizedEvent::Usage {
            input_tokens: fields.input_tokens,
            output_tokens: fields.output_tokens,
            total_tokens: fields.total_tokens,
            cache_read_tokens: fields.cache_read_tokens,
            cache_write_tokens: fields.cache_write_tokens,
            reasoning_tokens: fields.reasoning_tokens,
            source,
            cost: None,
        }
    }

    fn finish_success(&mut self, stop_reason: String) {
        if self.terminal || self.failed {
            return;
        }
        let had_tool_calls = !self.tools.is_empty() || self.tool_calls_emitted;
        self.finish_tools();
        if self.terminal || self.failed {
            return;
        }
        let usage = self.usage_event();
        self.events.push(usage);
        let stop_reason = if had_tool_calls && stop_reason == "stop" {
            "tool_use".to_string()
        } else {
            stop_reason
        };
        self.events.push(NormalizedEvent::Done {
            stop_reason,
            provider_request_id: self.provider_request_id.clone(),
        });
        self.terminal = true;
    }

    /// Close an aborted partial stream: an aborted response never confirms
    /// completion, so a trailing `usage`/`done` success sequence is dropped and
    /// a stream-end disconnect becomes `cancelled`. A terminal provider or
    /// malformed error parsed from accepted complete lines is kept.
    fn finish_aborted(&mut self) {
        match self.events.last() {
            Some(NormalizedEvent::Done { .. }) => {
                self.events.pop();
                if matches!(self.events.last(), Some(NormalizedEvent::Usage { .. })) {
                    self.events.pop();
                }
                self.events
                    .push(NormalizedEvent::error(ErrorKind::Cancelled, None, None));
                self.terminal = true;
                self.failed = true;
            }
            Some(NormalizedEvent::Error {
                kind: ErrorKind::Disconnected,
                ..
            }) => {
                self.events.pop();
                if matches!(self.events.last(), Some(NormalizedEvent::Usage { .. })) {
                    self.events.pop();
                }
                self.events
                    .push(NormalizedEvent::error(ErrorKind::Cancelled, None, None));
                self.terminal = true;
                self.failed = true;
            }
            Some(NormalizedEvent::Error { .. }) => {
                self.terminal = true;
                self.failed = true;
            }
            _ => {
                if !self.terminal && !self.failed {
                    self.fail(ErrorKind::Cancelled);
                }
            }
        }
    }
}

fn parse_openai_chat(body: &str, collector: &mut Collector, cancel: &dyn Fn() -> bool) {
    let mut saw_done = false;
    for line in body.lines() {
        if collector.terminal {
            break;
        }
        if cancel() {
            collector.fail(ErrorKind::Cancelled);
            break;
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
            continue;
        }
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if payload == "[DONE]" {
            saw_done = true;
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            collector.fail(ErrorKind::Malformed);
            break;
        };
        if value.get("error").is_some() {
            collector.fail_with(error_event_from_payload(&value, None, None));
            break;
        }
        if let Some(id) = value.get("id").and_then(Value::as_str) {
            collector.provider_request_id = Some(id.to_string());
        }
        collector.merge_usage(openai_chat_usage(&value));
        if let Some(choices) = value.get("choices").and_then(Value::as_array) {
            for choice in choices {
                if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                    collector.stop_reason = Some(map_openai_stop(reason));
                }
                if let Some(delta) = choice.get("delta") {
                    if let Some(text) = delta.get("content").and_then(Value::as_str) {
                        collector.push_text(text);
                    }
                    if let Some(text) = delta
                        .get("reasoning_content")
                        .or_else(|| delta.get("reasoning"))
                        .and_then(Value::as_str)
                    {
                        collector.push_reasoning(text);
                    }
                    if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
                        for (position, call) in tool_calls.iter().enumerate() {
                            let index = call
                                .get("index")
                                .and_then(Value::as_u64)
                                .map(|v| v as usize)
                                .unwrap_or(position);
                            let entry = collector.tool_entry(index);
                            if let Some(id) = call.get("id").and_then(Value::as_str)
                                && !id.is_empty()
                            {
                                entry.id = id.to_string();
                            }
                            if let Some(function) = call.get("function") {
                                if let Some(name) = function.get("name").and_then(Value::as_str)
                                    && !name.is_empty()
                                {
                                    entry.name = name.to_string();
                                }
                                if let Some(arguments) =
                                    function.get("arguments").and_then(Value::as_str)
                                {
                                    if entry.arguments.len() + arguments.len()
                                        > MAX_TOOL_ARGUMENTS_BYTES
                                    {
                                        collector.fail(ErrorKind::Malformed);
                                        break;
                                    }
                                    entry.arguments.push_str(arguments);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if collector.terminal || collector.failed {
        return;
    }
    if !saw_done {
        collector.fail(ErrorKind::Disconnected);
        return;
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn parse_openai_responses(body: &str, collector: &mut Collector, cancel: &dyn Fn() -> bool) {
    let mut completed = false;
    let mut event_name = String::new();
    for line in body.lines() {
        if collector.terminal {
            break;
        }
        if cancel() {
            collector.fail(ErrorKind::Cancelled);
            break;
        }
        let line = line.trim();
        if line.is_empty() {
            event_name.clear();
            continue;
        }
        if let Some(name) = line.strip_prefix("event:") {
            event_name = name.trim().to_string();
            continue;
        }
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if payload == "[DONE]" {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            collector.fail(ErrorKind::Malformed);
            break;
        };
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| event_name.clone());
        match kind.as_str() {
            "response.output_text.delta" => {
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    collector.push_text(delta);
                }
            }
            "response.reasoning_summary_text.delta" => {
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    collector.push_reasoning(delta);
                }
            }
            "response.output_item.added" => {
                if let Some(item) = value.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                {
                    let index = value
                        .get("output_index")
                        .and_then(Value::as_u64)
                        .map(|v| v as usize)
                        .unwrap_or(0);
                    let entry = collector.tool_entry(index);
                    entry.id = item
                        .get("call_id")
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    entry.name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                }
            }
            "response.function_call_arguments.delta" => {
                let index = value
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(0);
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    let entry = collector.tool_entry(index);
                    if entry.arguments.len() + delta.len() > MAX_TOOL_ARGUMENTS_BYTES {
                        collector.fail(ErrorKind::Malformed);
                    } else {
                        entry.arguments.push_str(delta);
                    }
                }
            }
            "response.function_call_arguments.done" => {
                let index = value
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(0);
                if let Some(arguments) = value.get("arguments").and_then(Value::as_str) {
                    collector.tool_entry(index).arguments = arguments.to_string();
                }
            }
            "response.completed" | "response.incomplete" => {
                if let Some(response) = value.get("response") {
                    if let Some(id) = response.get("id").and_then(Value::as_str) {
                        collector.provider_request_id = Some(id.to_string());
                    }
                    collector.merge_usage(openai_responses_usage(response.get("usage")));
                    let stop = match kind.as_str() {
                        "response.incomplete" => "length".to_string(),
                        _ => response
                            .get("status")
                            .and_then(Value::as_str)
                            .map(|status| match status {
                                "completed" => "stop".to_string(),
                                "incomplete" => "length".to_string(),
                                other => other.to_string(),
                            })
                            .unwrap_or_else(|| "stop".into()),
                    };
                    collector.stop_reason = Some(stop);
                    completed = true;
                }
            }
            "response.failed" => {
                let event = value
                    .get("response")
                    .and_then(|response| response.get("error"))
                    .map(|error| {
                        let code = error
                            .get("code")
                            .and_then(Value::as_str)
                            .unwrap_or("server_error");
                        classify_error_code(code, None, None)
                    })
                    .unwrap_or_else(|| NormalizedEvent::error(ErrorKind::ServerError, None, None));
                collector.fail_with(event);
            }
            "error" => {
                let event = error_event_from_payload(&value, None, None);
                collector.fail_with(event);
            }
            _ => {}
        }
    }
    if collector.terminal || collector.failed {
        return;
    }
    if !completed {
        collector.fail(ErrorKind::Disconnected);
        return;
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn parse_anthropic(body: &str, collector: &mut Collector, cancel: &dyn Fn() -> bool) {
    let mut saw_stop = false;
    for line in body.lines() {
        if collector.terminal {
            break;
        }
        if cancel() {
            collector.fail(ErrorKind::Cancelled);
            break;
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
            continue;
        }
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if payload.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            collector.fail(ErrorKind::Malformed);
            break;
        };
        match value.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                if let Some(message) = value.get("message") {
                    if let Some(id) = message.get("id").and_then(Value::as_str) {
                        collector.provider_request_id = Some(id.to_string());
                    }
                    collector.merge_usage(anthropic_usage(message.get("usage")));
                }
            }
            "content_block_start" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(0);
                if let Some(block) = value.get("content_block") {
                    match block.get("type").and_then(Value::as_str).unwrap_or("") {
                        "tool_use" => {
                            let entry = collector.tool_entry(index);
                            entry.id = block
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            entry.name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                        }
                        "text" => {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                collector.push_text(text);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "content_block_delta" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(0);
                if let Some(delta) = value.get("delta") {
                    match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                        "text_delta" => {
                            if let Some(text) = delta.get("text").and_then(Value::as_str) {
                                collector.push_text(text);
                            }
                        }
                        "thinking_delta" => {
                            if let Some(text) = delta.get("thinking").and_then(Value::as_str) {
                                collector.push_reasoning(text);
                            }
                        }
                        "input_json_delta" => {
                            if let Some(chunk) = delta.get("partial_json").and_then(Value::as_str) {
                                let entry = collector.tool_entry(index);
                                if entry.arguments.len() + chunk.len() > MAX_TOOL_ARGUMENTS_BYTES {
                                    collector.fail(ErrorKind::Malformed);
                                } else {
                                    entry.arguments.push_str(chunk);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "message_delta" => {
                if let Some(stop) = value.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    collector.stop_reason = Some(map_anthropic_stop(stop));
                }
                collector.merge_usage(anthropic_usage(value.get("usage")));
            }
            "message_stop" => {
                saw_stop = true;
            }
            "error" => {
                let event = error_event_from_payload(&value, None, None);
                collector.fail_with(event);
            }
            _ => {}
        }
    }
    if collector.terminal || collector.failed {
        return;
    }
    if !saw_stop {
        collector.fail(ErrorKind::Disconnected);
        return;
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn inspect_gemini_chunk(
    value: &Value,
    collector: &mut Collector,
    finish_seen: &mut bool,
    tool_counter: &mut usize,
) {
    if collector.failed || collector.terminal {
        return;
    }
    if let Some(id) = value.get("responseId").and_then(Value::as_str) {
        collector.provider_request_id = Some(id.to_string());
    }
    if let Some(usage) = value.get("usageMetadata") {
        collector.merge_usage(gemini_usage(usage));
    }
    if let Some(candidates) = value.get("candidates").and_then(Value::as_array) {
        for candidate in candidates {
            if let Some(parts) = candidate
                .pointer("/content/parts")
                .and_then(Value::as_array)
            {
                for part in parts {
                    if collector.failed || collector.terminal {
                        return;
                    }
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        if part.get("thought").and_then(Value::as_bool) == Some(true) {
                            collector.push_reasoning(text);
                        } else {
                            collector.push_text(text);
                        }
                    }
                    if let Some(call) = part.get("functionCall") {
                        *tool_counter += 1;
                        let name = call
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let id = call
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("gemini-tool-{tool_counter}"));
                        let args = call.get("args").cloned().unwrap_or_else(|| json!({}));
                        collector.push_tool_direct(id, name, args);
                    }
                    if collector.failed || collector.terminal {
                        return;
                    }
                }
            }
            if collector.failed || collector.terminal {
                return;
            }
            if let Some(reason) = candidate.get("finishReason").and_then(Value::as_str) {
                collector.stop_reason = Some(map_gemini_stop(reason));
                *finish_seen = true;
            }
        }
    }
}

fn parse_gemini(body: &str, collector: &mut Collector, cancel: &dyn Fn() -> bool) {
    let mut finish_seen = false;
    let mut tool_counter = 0usize;
    for line in body.lines() {
        if collector.terminal {
            break;
        }
        if cancel() {
            collector.fail(ErrorKind::Cancelled);
            break;
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
            continue;
        }
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            collector.fail(ErrorKind::Malformed);
            break;
        };
        if value.get("error").is_some() {
            collector.fail_with(error_event_from_payload(&value, None, None));
            break;
        }
        inspect_gemini_chunk(&value, collector, &mut finish_seen, &mut tool_counter);
    }
    if collector.terminal || collector.failed {
        return;
    }
    if !finish_seen {
        collector.fail(ErrorKind::Disconnected);
        return;
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

/// Wrapped Cloud Code SSE parser of the experimental Gemini / Antigravity
/// route: each `data:` frame is a strict JSON object carrying the Gemini chunk
/// under `response` (`{"response": {"candidates": [...], "usageMetadata": ...}}`)
/// or directly. Malformed JSON, duplicate keys, unexpected envelopes, error
/// frames and streams without a terminal finish reason fail closed.
fn parse_gemini_cloudcode(body: &str, collector: &mut Collector, cancel: &dyn Fn() -> bool) {
    let mut finish_seen = false;
    let mut tool_counter = 0usize;
    for line in body.lines() {
        if collector.terminal {
            break;
        }
        if cancel() {
            collector.fail(ErrorKind::Cancelled);
            break;
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
            continue;
        }
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        if !strict_json_without_duplicate_keys(payload) {
            collector.fail(ErrorKind::Malformed);
            break;
        }
        let Ok(value) = serde_json::from_str::<Value>(payload) else {
            collector.fail(ErrorKind::Malformed);
            break;
        };
        if value.get("error").is_some() {
            collector.fail_with(cloudcode_error_event_from_payload(&value));
            break;
        }
        let chunk = if let Some(response) = value.get("response") {
            if response.is_object() {
                response
            } else {
                collector.fail(ErrorKind::Malformed);
                break;
            }
        } else if value.get("candidates").is_some()
            || value.get("usageMetadata").is_some()
            || value.get("responseId").is_some()
            || value.get("promptFeedback").is_some()
        {
            &value
        } else {
            collector.fail(ErrorKind::Malformed);
            break;
        };
        if chunk.get("error").is_some() {
            collector.fail_with(cloudcode_error_event_from_payload(chunk));
            break;
        }
        inspect_gemini_chunk(chunk, collector, &mut finish_seen, &mut tool_counter);
    }
    if collector.terminal || collector.failed {
        return;
    }
    if !finish_seen {
        collector.fail(ErrorKind::Disconnected);
        return;
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn parse_ollama(body: &str, collector: &mut Collector, cancel: &dyn Fn() -> bool) {
    let mut saw_done = false;
    let mut tool_counter = 0usize;
    for line in body.lines() {
        if collector.terminal {
            break;
        }
        if cancel() {
            collector.fail(ErrorKind::Cancelled);
            break;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            collector.fail(ErrorKind::Malformed);
            break;
        };
        if let Some(error) = value.get("error").and_then(Value::as_str) {
            let lower = error.to_ascii_lowercase();
            let kind = if lower.contains("not found") || lower.contains("does not exist") {
                ErrorKind::InvalidRequest
            } else {
                ErrorKind::ServerError
            };
            collector.fail(kind);
            break;
        }
        inspect_ollama_message(&value, collector, &mut tool_counter);
        if value.get("done").and_then(Value::as_bool) == Some(true) {
            collector.stop_reason = Some(
                value
                    .get("done_reason")
                    .and_then(Value::as_str)
                    .map(map_ollama_stop)
                    .unwrap_or_else(|| "stop".into()),
            );
            let usage = UsageFields {
                input_tokens: value.get("prompt_eval_count").and_then(Value::as_u64),
                output_tokens: value.get("eval_count").and_then(Value::as_u64),
                total_tokens: None,
                cache_read_tokens: None,
                cache_write_tokens: None,
                reasoning_tokens: None,
            };
            collector.merge_usage(usage);
            saw_done = true;
        }
    }
    if collector.terminal || collector.failed {
        return;
    }
    if !saw_done {
        collector.fail(ErrorKind::Disconnected);
        return;
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn inspect_ollama_message(value: &Value, collector: &mut Collector, tool_counter: &mut usize) {
    let Some(message) = value.get("message") else {
        return;
    };
    if let Some(text) = message.get("content").and_then(Value::as_str) {
        collector.push_text(text);
    }
    if let Some(thinking) = message.get("thinking").and_then(Value::as_str) {
        collector.push_reasoning(thinking);
    }
    if let Some(tool_calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in tool_calls {
            if collector.failed || collector.terminal {
                break;
            }
            *tool_counter += 1;
            let Some(function) = call.get("function") else {
                collector.fail(ErrorKind::Malformed);
                break;
            };
            let name = function
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args = match function.get("arguments") {
                Some(Value::String(raw)) => match serde_json::from_str::<Value>(raw) {
                    Ok(value) => value,
                    Err(_) => {
                        collector.fail(ErrorKind::Malformed);
                        break;
                    }
                },
                Some(value) => value.clone(),
                None => json!({}),
            };
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("ollama-tool-{tool_counter}"));
            collector.push_tool_direct(id, name, args);
        }
    }
}

/// Strict whole-body JSON parse for non-streaming responses: empty bodies,
/// malformed JSON, duplicate object keys and non-object roots fail closed.
fn parse_json_object_strict(body: &str) -> Option<Value> {
    if body.trim().is_empty() || !strict_json_without_duplicate_keys(body) {
        return None;
    }
    match serde_json::from_str::<Value>(body) {
        Ok(value) if value.is_object() => Some(value),
        _ => None,
    }
}

fn parse_openai_chat_full(body: &str, collector: &mut Collector) {
    let Some(value) = parse_json_object_strict(body) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    if value.get("error").is_some_and(|error| !error.is_null()) {
        collector.fail_with(error_event_from_payload(&value, None, None));
        return;
    }
    if let Some(id) = value.get("id").and_then(Value::as_str) {
        collector.provider_request_id = Some(id.to_string());
    }
    collector.merge_usage(openai_chat_usage(&value));
    let Some(choices) = value.get("choices").and_then(Value::as_array) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    if choices.is_empty() {
        collector.fail(ErrorKind::Malformed);
        return;
    }
    let mut tool_index = 0usize;
    for choice in choices {
        let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) else {
            collector.fail(ErrorKind::Malformed);
            return;
        };
        collector.stop_reason = Some(map_openai_stop(reason));
        let Some(message) = choice.get("message") else {
            collector.fail(ErrorKind::Malformed);
            return;
        };
        if let Some(text) = message.get("content").and_then(Value::as_str) {
            collector.push_text(text);
        }
        if let Some(text) = message
            .get("reasoning_content")
            .or_else(|| message.get("reasoning"))
            .and_then(Value::as_str)
        {
            collector.push_reasoning(text);
        }
        if let Some(tool_calls) = message.get("tool_calls").filter(|value| !value.is_null()) {
            let Some(tool_calls) = tool_calls.as_array() else {
                collector.fail(ErrorKind::Malformed);
                return;
            };
            for call in tool_calls {
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .unwrap_or("")
                    .to_string();
                let Some(function) = call.get("function") else {
                    collector.fail(ErrorKind::Malformed);
                    return;
                };
                let Some(name) = function.get("name").and_then(Value::as_str) else {
                    collector.fail(ErrorKind::Malformed);
                    return;
                };
                let Some(arguments) = function.get("arguments").and_then(Value::as_str) else {
                    collector.fail(ErrorKind::Malformed);
                    return;
                };
                if arguments.len() > MAX_TOOL_ARGUMENTS_BYTES {
                    collector.fail(ErrorKind::Malformed);
                    return;
                }
                let entry = collector.tool_entry(tool_index);
                tool_index += 1;
                entry.id = id;
                entry.name = name.to_string();
                entry.arguments = arguments.to_string();
            }
        }
        if collector.failed || collector.terminal {
            return;
        }
    }
    if collector.failed || collector.terminal {
        return;
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn parse_openai_responses_full(body: &str, collector: &mut Collector) {
    let Some(value) = parse_json_object_strict(body) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    if let Some(id) = value.get("id").and_then(Value::as_str) {
        collector.provider_request_id = Some(id.to_string());
    }
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("server_error");
        collector.fail_with(classify_error_code(code, None, None));
        return;
    }
    let Some(status) = value.get("status").and_then(Value::as_str) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    let stop = match status {
        "completed" => "stop".to_string(),
        "incomplete" => "length".to_string(),
        "failed" => {
            collector.fail(ErrorKind::ServerError);
            return;
        }
        _ => {
            collector.fail(ErrorKind::Malformed);
            return;
        }
    };
    collector.stop_reason = Some(stop);
    collector.merge_usage(openai_responses_usage(value.get("usage")));
    let Some(output) = value.get("output").and_then(Value::as_array) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    for (position, item) in output.iter().enumerate() {
        match item.get("type").and_then(Value::as_str).unwrap_or("") {
            "message" => {
                if let Some(contents) = item.get("content").and_then(Value::as_array) {
                    for content in contents {
                        match content.get("type").and_then(Value::as_str).unwrap_or("") {
                            "output_text" => {
                                if let Some(text) = content.get("text").and_then(Value::as_str) {
                                    collector.push_text(text);
                                }
                            }
                            "refusal" => {
                                if let Some(text) = content.get("refusal").and_then(Value::as_str) {
                                    collector.push_text(text);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "reasoning" => {
                if let Some(summary) = item.get("summary").and_then(Value::as_array) {
                    for part in summary {
                        if part.get("type").and_then(Value::as_str) == Some("summary_text")
                            && let Some(text) = part.get("text").and_then(Value::as_str)
                        {
                            collector.push_reasoning(text);
                        }
                    }
                }
            }
            "function_call" => {
                let id = item
                    .get("call_id")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let Some(name) = item.get("name").and_then(Value::as_str) else {
                    collector.fail(ErrorKind::Malformed);
                    return;
                };
                let arguments = match item.get("arguments") {
                    Some(Value::String(raw)) => raw.clone(),
                    Some(Value::Null) | None => String::new(),
                    Some(_) => {
                        collector.fail(ErrorKind::Malformed);
                        return;
                    }
                };
                if arguments.len() > MAX_TOOL_ARGUMENTS_BYTES {
                    collector.fail(ErrorKind::Malformed);
                    return;
                }
                let entry = collector.tool_entry(position);
                entry.id = id;
                entry.name = name.to_string();
                entry.arguments = arguments;
            }
            _ => {}
        }
        if collector.failed || collector.terminal {
            return;
        }
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn parse_anthropic_full(body: &str, collector: &mut Collector) {
    let Some(value) = parse_json_object_strict(body) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    match value.get("type").and_then(Value::as_str).unwrap_or("") {
        "error" => {
            collector.fail_with(error_event_from_payload(&value, None, None));
            return;
        }
        "message" => {}
        _ => {
            collector.fail(ErrorKind::Malformed);
            return;
        }
    }
    if let Some(id) = value.get("id").and_then(Value::as_str) {
        collector.provider_request_id = Some(id.to_string());
    }
    collector.merge_usage(anthropic_usage(value.get("usage")));
    let Some(stop) = value.get("stop_reason").and_then(Value::as_str) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    collector.stop_reason = Some(map_anthropic_stop(stop));
    let Some(content) = value.get("content").and_then(Value::as_array) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    for (index, block) in content.iter().enumerate() {
        match block.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    collector.push_text(text);
                }
            }
            "thinking" => {
                if let Some(text) = block.get("thinking").and_then(Value::as_str) {
                    collector.push_reasoning(text);
                }
            }
            "tool_use" => {
                let Some(name) = block.get("name").and_then(Value::as_str) else {
                    collector.fail(ErrorKind::Malformed);
                    return;
                };
                let Some(input) = block.get("input") else {
                    collector.fail(ErrorKind::Malformed);
                    return;
                };
                let Ok(serialized) = serde_json::to_string(input) else {
                    collector.fail(ErrorKind::Malformed);
                    return;
                };
                if serialized.len() > MAX_TOOL_ARGUMENTS_BYTES {
                    collector.fail(ErrorKind::Malformed);
                    return;
                }
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let entry = collector.tool_entry(index);
                entry.id = id;
                entry.name = name.to_string();
                entry.arguments = serialized;
            }
            _ => {}
        }
        if collector.failed || collector.terminal {
            return;
        }
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn parse_gemini_full(body: &str, collector: &mut Collector, wrapped: bool) {
    let Some(value) = parse_json_object_strict(body) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    if value.get("error").is_some_and(|error| !error.is_null()) {
        if wrapped {
            collector.fail_with(cloudcode_error_event_from_payload(&value));
        } else {
            collector.fail_with(error_event_from_payload(&value, None, None));
        }
        return;
    }
    let chunk = if wrapped {
        if let Some(response) = value.get("response") {
            if response.is_object() {
                response
            } else {
                collector.fail(ErrorKind::Malformed);
                return;
            }
        } else if value.get("candidates").is_some()
            || value.get("usageMetadata").is_some()
            || value.get("responseId").is_some()
            || value.get("promptFeedback").is_some()
        {
            &value
        } else {
            collector.fail(ErrorKind::Malformed);
            return;
        }
    } else {
        &value
    };
    if wrapped && chunk.get("error").is_some_and(|error| !error.is_null()) {
        collector.fail_with(cloudcode_error_event_from_payload(chunk));
        return;
    }
    let mut finish_seen = false;
    let mut tool_counter = 0usize;
    inspect_gemini_chunk(chunk, collector, &mut finish_seen, &mut tool_counter);
    if collector.failed || collector.terminal {
        return;
    }
    if !finish_seen {
        collector.fail(ErrorKind::Malformed);
        return;
    }
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn parse_ollama_full(body: &str, collector: &mut Collector) {
    let Some(value) = parse_json_object_strict(body) else {
        collector.fail(ErrorKind::Malformed);
        return;
    };
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        let lower = error.to_ascii_lowercase();
        let kind = if lower.contains("not found") || lower.contains("does not exist") {
            ErrorKind::InvalidRequest
        } else {
            ErrorKind::ServerError
        };
        collector.fail(kind);
        return;
    }
    if value.get("done").and_then(Value::as_bool) != Some(true) {
        collector.fail(ErrorKind::Malformed);
        return;
    }
    let mut tool_counter = 0usize;
    inspect_ollama_message(&value, collector, &mut tool_counter);
    if collector.failed || collector.terminal {
        return;
    }
    collector.stop_reason = Some(
        value
            .get("done_reason")
            .and_then(Value::as_str)
            .map(map_ollama_stop)
            .unwrap_or_else(|| "stop".into()),
    );
    collector.merge_usage(UsageFields {
        input_tokens: value.get("prompt_eval_count").and_then(Value::as_u64),
        output_tokens: value.get("eval_count").and_then(Value::as_u64),
        ..UsageFields::default()
    });
    let stop = collector
        .stop_reason
        .clone()
        .unwrap_or_else(|| "stop".into());
    collector.finish_success(stop);
}

fn openai_chat_usage(value: &Value) -> UsageFields {
    let Some(usage) = value.get("usage").filter(|usage| !usage.is_null()) else {
        return UsageFields::default();
    };
    let _ = value;
    UsageFields {
        input_tokens: usage.get("prompt_tokens").and_then(Value::as_u64),
        output_tokens: usage.get("completion_tokens").and_then(Value::as_u64),
        total_tokens: usage.get("total_tokens").and_then(Value::as_u64),
        cache_read_tokens: usage
            .pointer("/prompt_tokens_details/cached_tokens")
            .or_else(|| usage.get("prompt_cache_hit_tokens"))
            .and_then(Value::as_u64),
        cache_write_tokens: None,
        reasoning_tokens: usage
            .pointer("/completion_tokens_details/reasoning_tokens")
            .and_then(Value::as_u64),
    }
}

fn openai_responses_usage(usage: Option<&Value>) -> UsageFields {
    let Some(usage) = usage else {
        return UsageFields::default();
    };
    UsageFields {
        input_tokens: usage.get("input_tokens").and_then(Value::as_u64),
        output_tokens: usage.get("output_tokens").and_then(Value::as_u64),
        total_tokens: usage.get("total_tokens").and_then(Value::as_u64),
        cache_read_tokens: usage
            .pointer("/input_tokens_details/cached_tokens")
            .and_then(Value::as_u64),
        cache_write_tokens: None,
        reasoning_tokens: usage
            .pointer("/output_tokens_details/reasoning_tokens")
            .and_then(Value::as_u64),
    }
}

fn anthropic_usage(usage: Option<&Value>) -> UsageFields {
    let Some(usage) = usage else {
        return UsageFields::default();
    };
    UsageFields {
        input_tokens: usage.get("input_tokens").and_then(Value::as_u64),
        output_tokens: usage.get("output_tokens").and_then(Value::as_u64),
        total_tokens: None,
        cache_read_tokens: usage.get("cache_read_input_tokens").and_then(Value::as_u64),
        cache_write_tokens: usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64),
        reasoning_tokens: None,
    }
}

fn gemini_usage(usage: &Value) -> UsageFields {
    UsageFields {
        input_tokens: usage.get("promptTokenCount").and_then(Value::as_u64),
        output_tokens: usage.get("candidatesTokenCount").and_then(Value::as_u64),
        total_tokens: usage.get("totalTokenCount").and_then(Value::as_u64),
        cache_read_tokens: usage.get("cachedContentTokenCount").and_then(Value::as_u64),
        cache_write_tokens: None,
        reasoning_tokens: usage.get("thoughtsTokenCount").and_then(Value::as_u64),
    }
}

fn map_openai_stop(reason: &str) -> String {
    match reason {
        "stop" => "stop".into(),
        "length" => "length".into(),
        "tool_calls" | "function_call" => "tool_use".into(),
        "content_filter" => "content_filter".into(),
        other => other.to_string(),
    }
}

fn map_anthropic_stop(reason: &str) -> String {
    match reason {
        "end_turn" | "stop_sequence" => "stop".into(),
        "tool_use" => "tool_use".into(),
        "max_tokens" => "length".into(),
        "refusal" => "content_filter".into(),
        other => other.to_string(),
    }
}

fn map_gemini_stop(reason: &str) -> String {
    match reason {
        "STOP" => "stop".into(),
        "MAX_TOKENS" => "length".into(),
        "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" => {
            "content_filter".into()
        }
        other => other.to_ascii_lowercase(),
    }
}

fn map_ollama_stop(reason: &str) -> String {
    match reason {
        "stop" => "stop".into(),
        "length" => "length".into(),
        other => other.to_string(),
    }
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn extract_error_code(value: &Value) -> Option<String> {
    if let Some(error) = value.get("error")
        && let Some(object) = error.as_object()
    {
        for key in ["code", "type", "status"] {
            if let Some(item) = object.get(key) {
                if let Some(text) = item.as_str() {
                    return Some(text.to_string());
                }
                if let Some(number) = item.as_u64() {
                    return Some(number.to_string());
                }
            }
        }
    }
    for key in ["code", "type"] {
        if let Some(text) = value.get(key).and_then(Value::as_str) {
            return Some(text.to_string());
        }
    }
    None
}

/// Parse an error code and optional HTTP status/headers into a normalized
/// sanitized error event.
pub fn classify_error_code(
    code: &str,
    status: Option<u16>,
    headers: Option<&[(String, String)]>,
) -> NormalizedEvent {
    let lower = code.to_ascii_lowercase();
    let retry_after_s = headers.and_then(parse_retry_after);
    let reset_at = headers.and_then(parse_authoritative_reset);
    let kind = if matches!(
        lower.as_str(),
        "insufficient_quota"
            | "billing_error"
            | "quota_exhausted"
            | "credit_balance_too_low"
            | "enforced_spend_limit_reached"
            | "credit_balance_exhausted"
    ) {
        ErrorKind::QuotaExhausted
    } else if matches!(
        lower.as_str(),
        "context_length_exceeded"
            | "context_overflow"
            | "maximum_context_length_exceeded"
            | "input_too_long"
            | "prompt_too_long"
    ) {
        ErrorKind::ContextOverflow
    } else if matches!(
        lower.as_str(),
        "permission_error"
            | "account_deactivated"
            | "api_key_revoked"
            | "auth_revoked"
            | "revoked"
            | "forbidden"
    ) {
        ErrorKind::AuthRevoked
    } else if matches!(
        lower.as_str(),
        "invalid_api_key"
            | "authentication_error"
            | "unauthenticated"
            | "expired_token"
            | "auth_expired"
            | "token_expired"
    ) {
        ErrorKind::AuthExpired
    } else if matches!(
        lower.as_str(),
        "rate_limit_exceeded" | "rate_limit_error" | "rate_limited" | "too_many_requests"
    ) {
        ErrorKind::RateLimited
    } else if matches!(
        lower.as_str(),
        "invalid_request_error" | "invalid_request" | "not_found_error" | "model_not_found"
    ) {
        ErrorKind::InvalidRequest
    } else if matches!(lower.as_str(), "timeout" | "request_timeout") {
        ErrorKind::Timeout
    } else if matches!(
        lower.as_str(),
        "server_error" | "internal_error" | "overloaded_error" | "service_unavailable"
    ) {
        ErrorKind::ServerError
    } else {
        match status {
            Some(402) => ErrorKind::QuotaExhausted,
            Some(401) => ErrorKind::AuthExpired,
            Some(403) => ErrorKind::AuthRevoked,
            Some(400 | 404 | 405 | 409 | 422) => ErrorKind::InvalidRequest,
            Some(408) => ErrorKind::Timeout,
            Some(429) => ErrorKind::RateLimited,
            Some(code) if code >= 500 => ErrorKind::ServerError,
            _ => ErrorKind::ServerError,
        }
    };
    let retry_after_s = if matches!(
        kind,
        ErrorKind::RateLimited | ErrorKind::Timeout | ErrorKind::ServerError
    ) {
        retry_after_s
    } else {
        None
    };
    let reset_at = if matches!(
        kind,
        ErrorKind::RateLimited | ErrorKind::QuotaExhausted | ErrorKind::ServerError
    ) {
        reset_at
    } else {
        None
    };
    // Context overflow carries neither a retry delay nor an authoritative
    // reset: it is a fixed invalid-input refusal, not a quota wait.
    NormalizedEvent::error(kind, retry_after_s, reset_at)
}

fn error_event_from_payload(
    value: &Value,
    status: Option<u16>,
    headers: Option<&[(String, String)]>,
) -> NormalizedEvent {
    let code = extract_error_code(value).unwrap_or_else(|| "server_error".into());
    classify_error_code(&code, status, headers)
}

/// Cloud Code HTTP error classification (experimental Gemini / Antigravity
/// route only; the shared `classify_error_code` behaviour of the official
/// routes stays unchanged): an HTTP 429 carrying a Google
/// `RESOURCE_EXHAUSTED` payload or `code: 429` is a quota exhaustion, while a
/// bare/other HTTP 429 stays `rate_limited`; every other status uses the
/// shared HTTP classification.
fn classify_cloudcode_http_error(
    status: u16,
    headers: &[(String, String)],
    body: &[u8],
) -> NormalizedEvent {
    if status == 429
        && let Ok(value) = serde_json::from_slice::<Value>(body)
        && let Some(error) = value.get("error").and_then(Value::as_object)
    {
        let exhausted = error
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|value| value.eq_ignore_ascii_case("RESOURCE_EXHAUSTED"))
            || error.get("code").and_then(Value::as_u64) == Some(429);
        if exhausted {
            return classify_error_code("quota_exhausted", Some(status), Some(headers));
        }
    }
    classify_http_error(status, headers, body)
}

/// Cloud Code error-frame classification scoped to the Gemini / Antigravity
/// route: Google API status/code names (`RESOURCE_EXHAUSTED`/429,
/// `UNAUTHENTICATED`/401, `PERMISSION_DENIED`/403, `NOT_FOUND`/404) map to the
/// documented error kinds; everything else uses the shared payload mapping.
fn cloudcode_error_event_from_payload(value: &Value) -> NormalizedEvent {
    if let Some(error) = value.get("error").and_then(Value::as_object) {
        let status = error
            .get("status")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase);
        let code = error
            .get("code")
            .map(|code| match code {
                Value::String(text) => text.to_ascii_lowercase(),
                Value::Number(number) => number.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();
        let mapped = match (status.as_deref(), code.as_str()) {
            (Some("resource_exhausted"), _) | (_, "429") => Some("quota_exhausted"),
            (Some("unauthenticated"), _) | (_, "401") => Some("auth_expired"),
            (Some("permission_denied"), _) | (_, "403") => Some("auth_revoked"),
            (Some("not_found"), _) | (_, "404") => Some("invalid_request"),
            _ => None,
        };
        if let Some(code) = mapped {
            return classify_error_code(code, None, None);
        }
    }
    error_event_from_payload(value, None, None)
}

pub fn classify_http_error(
    status: u16,
    headers: &[(String, String)],
    body: &[u8],
) -> NormalizedEvent {
    let code = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| extract_error_code(&value));
    match code {
        Some(code) => classify_error_code(&code, Some(status), Some(headers)),
        None => classify_error_code("", Some(status), Some(headers)),
    }
}

pub fn parse_retry_after(headers: &[(String, String)]) -> Option<u64> {
    let raw = header_value(headers, "retry-after")?;
    let value = raw.trim().parse::<f64>().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value.ceil() as u64)
}

/// Only authoritative reset headers are used: RFC 3339 timestamps from
/// Anthropic rate-limit headers or explicit epoch values from
/// `x-ratelimit-reset-at`. Unknown-unit headers are ignored, never guessed.
pub fn parse_authoritative_reset(headers: &[(String, String)]) -> Option<i64> {
    for name in [
        "anthropic-ratelimit-tokens-reset",
        "anthropic-ratelimit-requests-reset",
        "anthropic-ratelimit-input-tokens-reset",
        "anthropic-ratelimit-output-tokens-reset",
    ] {
        if let Some(raw) = header_value(headers, name)
            && let Ok(timestamp) = raw.trim().parse::<jiff::Timestamp>()
        {
            return Some(timestamp.as_second());
        }
    }
    if let Some(raw) = header_value(headers, "x-ratelimit-reset-at")
        && let Ok(epoch) = raw.trim().parse::<i64>()
        && epoch >= 1_000_000_000
    {
        return Some(epoch);
    }
    None
}

/// Declared capability defaults used by adapters in tests and fixtures.
pub fn declared_capabilities(adapter: &ProviderAdapter) -> ModelCapabilities {
    ModelCapabilities::fixture_for(adapter.kind())
}

/// Helper for tests: build the exact wire body for a request without any
/// secret material.
pub fn request_body_preview(adapter: &ProviderAdapter, request: &ProviderRequest) -> Value {
    adapter.build_body(request)
}

/// Bounded declaration for modality names in diagnostics.
pub fn modality_name(modality: Modality) -> &'static str {
    match modality {
        Modality::Text => "text",
        Modality::Image => "image",
        Modality::Audio => "audio",
        Modality::Video => "video",
    }
}

/// Bounded declaration for message role in diagnostics.
pub fn message_role_name(message: &Message) -> &'static str {
    role_name(message.role)
}

/// Helper used by fixtures and clients to construct a minimal request.
pub fn sample_request(model_id: &str, model_version: &str) -> ProviderRequest {
    ProviderRequest {
        project_id: "project-a".into(),
        task_id: "task-fixture".into(),
        model_id: model_id.into(),
        model_version: model_version.into(),
        messages: vec![Message::new(Role::User, "Fixture prompt")],
        tools: Vec::new(),
        response_format: ResponseFormat::Text,
        modalities: vec![Modality::Text],
        max_output_tokens: Some(256),
        stream: true,
        effort: Some(Effort::Medium),
        metadata: BTreeMap::new(),
    }
}

/// Model id used by fixture catalogs for an adapter kind.
pub fn fixture_model_id(kind: ProviderKind) -> (&'static str, &'static str) {
    match kind {
        ProviderKind::OpenAi => ("gpt-fixture", "2026-01"),
        ProviderKind::Anthropic => ("claude-fixture", "2026-01"),
        ProviderKind::Gemini => ("gemini-fixture", "2026-01"),
        ProviderKind::Mistral => ("mistral-fixture", "2026-01"),
        ProviderKind::Kimi => ("kimi-fixture", "2026-01"),
        ProviderKind::DeepSeek => ("deepseek-fixture", "2026-01"),
        ProviderKind::OllamaLocal => ("ollama-fixture", "local"),
        ProviderKind::OpenAiCompatible => ("compatible-fixture", "1"),
        ProviderKind::GeminiExperimental => ("gemini-account-fixture", "experimental"),
        ProviderKind::Laya => ("laya-fixture", "1"),
        ProviderKind::Jev => ("jev-1.14.0", "1.14.0"),
    }
}

pub fn normalized_error_event(kind: ErrorKind) -> NormalizedEvent {
    NormalizedEvent::error(kind, None, None)
}

pub fn classify_transport_error(error: &TransportError) -> Option<NormalizedEvent> {
    match error {
        TransportError::Cancelled => Some(NormalizedEvent::error(ErrorKind::Cancelled, None, None)),
        TransportError::Timeout => Some(NormalizedEvent::error(ErrorKind::Timeout, None, None)),
        TransportError::Io(_) => Some(NormalizedEvent::error(ErrorKind::Disconnected, None, None)),
        TransportError::Tls(_) => Some(NormalizedEvent::error(ErrorKind::Disconnected, None, None)),
        TransportError::ResponseTooLarge => {
            Some(NormalizedEvent::error(ErrorKind::Malformed, None, None))
        }
        TransportError::LiveCallsDisabled(_) | TransportError::InvalidBaseUrl => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(body: &[u8]) -> HttpResponse {
        HttpResponse {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: body.to_vec(),
            truncated: false,
        }
    }

    fn no_cancel() -> impl Fn() -> bool {
        || false
    }

    /// Every generation wire family ends an aborted partial stream with one
    /// `cancelled` terminal and never confirms a trailing `usage`/`done`.
    #[test]
    fn aborted_stream_never_confirms_completion_in_every_wire_family() {
        let openai_responses = sse_named(&[
            (
                "response.output_text.delta",
                r#"{"type":"response.output_text.delta","output_index":0,"delta":"Hello "}"#,
            ),
            (
                "response.completed",
                r#"{"type":"response.completed","response":{"id":"resp_1","status":"completed","usage":{"input_tokens":12,"output_tokens":3,"total_tokens":15}}}"#,
            ),
        ]);
        let openai_chat = sse_data(&[
            r#"{"id":"chatcmpl_1","choices":[{"delta":{"content":"Hello "},"finish_reason":null}]}"#,
            r#"{"id":"chatcmpl_1","choices":[{"delta":{},"finish_reason":"stop"}]}"#,
            r#"{"id":"chatcmpl_1","choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3,"total_tokens":15}}"#,
            "[DONE]",
        ]);
        let anthropic = sse_named(&[
            (
                "message_start",
                r#"{"type":"message_start","message":{"id":"msg_1","usage":{"input_tokens":12}}}"#,
            ),
            (
                "content_block_delta",
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello "}}"#,
            ),
            (
                "message_delta",
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}"#,
            ),
            ("message_stop", r#"{"type":"message_stop"}"#),
        ]);
        let gemini = sse_data(&[
            r#"{"responseId":"gem_1","candidates":[{"content":{"parts":[{"text":"Hello "}]}}]}"#,
            r#"{"responseId":"gem_1","candidates":[{"content":{"parts":[{"text":""}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":3,"totalTokenCount":15}}"#,
        ]);
        let cloudcode = sse_data(&[
            r#"{"response":{"responseId":"resp-cloud-1","candidates":[{"content":{"parts":[{"text":"Hello "}]}}]}}"#,
            r#"{"response":{"responseId":"resp-cloud-1","candidates":[{"content":{"parts":[{"text":""}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":1,"totalTokenCount":4}}}"#,
        ]);
        let ollama = [
            r#"{"model":"m","message":{"role":"assistant","content":"Hello "},"done":false}"#,
            r#"{"model":"m","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":3}"#,
        ]
        .join("\n")
            + "\n";

        let cases: Vec<(&str, ProviderAdapter, Vec<u8>)> = vec![
            (
                "openai-responses",
                ProviderAdapter::openai(),
                openai_responses,
            ),
            ("openai-chat", ProviderAdapter::mistral(), openai_chat),
            ("anthropic", ProviderAdapter::anthropic(), anthropic),
            ("gemini", ProviderAdapter::gemini(), gemini),
            (
                "gemini-cloudcode",
                ProviderAdapter::gemini_antigravity_subscription("fixture-cloud-project"),
                cloudcode,
            ),
            (
                "ollama",
                ProviderAdapter::ollama_local(),
                ollama.into_bytes(),
            ),
        ];
        for (label, adapter, body) in cases {
            let (model_id, model_version) = fixture_model_id(adapter.kind());
            let request = sample_request(model_id, model_version);
            let cancel = no_cancel();
            let events = adapter.parse_response_for_request_streamed(
                &request,
                &response(&body),
                &cancel,
                true,
            );
            assert!(
                events.iter().any(
                    |event| matches!(event, NormalizedEvent::TextDelta { text } if text == "Hello ")
                ),
                "{label}: partial text should stay"
            );
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, NormalizedEvent::Usage { .. })),
                "{label}: aborted stream must not emit usage"
            );
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, NormalizedEvent::Done { .. })),
                "{label}: aborted stream must not emit done"
            );
            assert!(
                matches!(
                    events.last(),
                    Some(NormalizedEvent::Error {
                        kind: ErrorKind::Cancelled,
                        ..
                    })
                ),
                "{label}: aborted stream must end cancelled, got {:?}",
                events.last()
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(event, NormalizedEvent::Error { .. }))
                    .count(),
                1,
                "{label}: exactly one terminal error"
            );
            // A partial body without a complete terminal frame behaves the same.
            let mut partial = body.clone();
            partial.truncate(body.len() / 2);
            let partial = String::from_utf8_lossy(&partial)
                .rsplit_once('\n')
                .map(|(prefix, _)| format!("{prefix}\n").into_bytes())
                .unwrap_or_default();
            let events = adapter.parse_response_for_request_streamed(
                &request,
                &response(&partial),
                &cancel,
                true,
            );
            assert!(
                matches!(
                    events.last(),
                    Some(NormalizedEvent::Error {
                        kind: ErrorKind::Cancelled,
                        ..
                    })
                ),
                "{label}: partial aborted body must end cancelled"
            );
            assert!(done_of_events(&events).is_none());
        }
    }

    fn done_of_events(events: &[NormalizedEvent]) -> Option<&NormalizedEvent> {
        events
            .iter()
            .find(|event| matches!(event, NormalizedEvent::Done { .. }))
    }

    fn sse_data(payloads: &[&str]) -> Vec<u8> {
        let mut out = String::new();
        for payload in payloads {
            out.push_str("data: ");
            out.push_str(payload);
            out.push_str("\n\n");
        }
        out.into_bytes()
    }

    fn sse_named(events: &[(&str, &str)]) -> Vec<u8> {
        let mut out = String::new();
        for (event, payload) in events {
            out.push_str("event: ");
            out.push_str(event);
            out.push('\n');
            out.push_str("data: ");
            out.push_str(payload);
            out.push_str("\n\n");
        }
        out.into_bytes()
    }
}
