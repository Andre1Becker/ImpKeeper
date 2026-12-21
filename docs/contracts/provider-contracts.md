# SynapBench provider contracts (WP03)

**Status:** version 3 contracts for the provider adapter layer, created 2026-12-16, extended 2026-12-20 with non-streaming request/response parsing ([ADR 0084](../adr/0084-wp03-non-streaming-parsing.md)) and 2026-12-21 with incremental streaming delivery and mid-stream abort ([ADR 0085](../adr/0085-wp03-midstream-abort.md)). They extend the [foundation contracts](foundation-contracts.md) and [security contracts](security-contracts.md) for WP04+ integration. Changes require a recorded version bump or an ADR.

## Contract and format versions

| Contract | Constant | Current | Notes |
|---|---|---|---|
| SQLite schema | `DB_SCHEMA_VERSION` | 3 | `0003_provider_catalog.sql` adds catalog snapshots, model consent, notifications, experimental account routes and project provider constraints. Forward-only; upgrade from schema version 2 preserves all WP01/WP02 tables. |
| Provider adapter/event contract | `PROVIDER_CONTRACT_VERSION` | 3 | Normalized request, stream events, error kinds, usage labels and fixture framing; version 2 adds non-streaming (`stream = false`) request shapes and whole-body response parsing per wire family (ADR 0084); version 3 adds incremental streaming delivery and mid-stream abort (ADR 0085). |
| Catalog capability snapshot format | versioned in `capabilities_json` (`ModelCapabilities`) | 1 | Provenance-labelled capability record; additive fields within version 1. |
| Event/API/cursor versions | unchanged | 1 | See foundation contracts. |

## Normalized request, stream and error contract

`ProviderRequest` fields:

```
project_id, task_id, model_id, model_version, messages[role, content],
tools[name, description, schema]?, response_format?, modalities?, max_output_tokens?,
stream, effort?, metadata?
```

Rules:

- Credential references are opaque handles; adapters never accept or store secret values. The client resolves credentials through a `CredentialSource` (WP02 broker or a fixture canary source) only after policy/consent gates.
- Bounds fail closed before any credential or network access: non-empty messages, each message ≤ 1 MiB, ≤ 128 tools, tool schemas/calls ≤ 64 KiB, response bodies ≤ 4 MiB.
- Both request modes are supported in version 2: `stream = true` uses the family SSE parser, and `stream = false` builds the per-family non-streaming request shape and parses the complete JSON response body into the same normalized event sequence (ADR 0084). `ModelCapabilities::validate_request` requires the declared `streaming` capability only for `stream = true` requests; `stream = false` still validates bounds, tools, structured output, modalities, effort and max output.
- Non-streaming request shapes: OpenAI Responses/Chat and Anthropic send `"stream": false` on their unchanged endpoints (OpenAI Chat omits `stream_options`); Ollama sends `"stream": false` on `/api/chat`; official Gemini targets `/v1beta/models/{model}:generateContent`; experimental Cloud Code targets `/v1internal:generateContent` with `Accept: application/json` (streaming keeps `Accept: text/event-stream` and its SSE paths).
- Non-streaming response parsing (fixture-verified): OpenAI Chat `choices[].message` (`content`, `reasoning_content`/`reasoning`, `tool_calls`) with `finish_reason` and `usage`; OpenAI Responses `output` items (`message` with `output_text`/`refusal`, `function_call`, `reasoning.summary`) with `status` (`completed`/`incomplete`), `error` and `usage`; Anthropic `content` blocks (`text`, `thinking`, `tool_use`) with `stop_reason` and `usage`; Gemini `candidates[].content.parts` (text, thought parts, `functionCall`) with `finishReason` and `usageMetadata`, including the Cloud Code `{response: …}` wrapper or a direct chunk; Ollama `message`, `done`, `done_reason`, `prompt_eval_count`/`eval_count`. The complete outer response body is parsed with duplicate-key rejection (stringified tool-call argument JSON uses the same bounded parse as the streaming path); escaped surrogate pairs are accepted while lone surrogates are rejected; malformed JSON, an empty body, a non-object root, missing terminal state (`choices`/`finish_reason`, `output`/`status`, `content`/`stop_reason`, `finishReason`, `done != true`), invalid tool-call JSON, oversized text/tool arguments and unexpected envelopes end in exactly one terminal `malformed` error event and never `done`. HTTP status error classification is identical to the streaming path.
- Streams emit ordered normalized events and exactly one terminal event (`done` or `error`):
  - `text_delta { text }`
  - `reasoning_delta { text }` — content is never persisted; `persistable_payload()` emits only `{type: "reasoning_delta", present: true}` and usage counters.
  - `tool_call { id, name, arguments_json }` — arguments accumulated, size-bounded and parsed as JSON before emission; incomplete/invalid arguments produce `malformed`, never a tool call.
  - `usage { input_tokens, output_tokens, total_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, source, cost }` — counters may be `null`; `source` ∈ `reported`, `calculated`, `estimated`, `unknown`; `total_tokens` derived from input+output is labelled `calculated`; missing usage is `unknown` (never zero-filled); `cost` is `null` in WP03 (pricing/cost accounting belongs to WP06/WP10).
  - `done { stop_reason, provider_request_id }` — `stop_reason` ∈ `stop`, `tool_use`, `length`, `content_filter` or a provider value passed through.
  - `error { kind, retry_after_s, reset_at, sanitized_message }` — kinds `rate_limited`, `quota_exhausted`, `auth_expired`, `auth_revoked`, `malformed`, `disconnected`, `timeout`, `cancelled`, `invalid_request`, `server_error`. `sanitized_message` is a fixed string per kind; raw provider bodies, auth headers and credential values are never forwarded.
- Streaming delivery and mid-stream abort (fixture-verified for chunked encoding and whole-body chunk decline, ADR 0085): `Transport::send_streaming` delivers a chunked response body one HTTP chunk at a time as it arrives; content-length and close-delimited bodies are read within the size bound and handed over as one whole-body chunk (a short content-length body keeps the existing `truncated` marker) (the default implementation also hands over the whole body as one chunk). Declining a chunk stops reading, closes the connection without draining and reports the response aborted with only the body bytes accepted so far; the response size bound still fails closed with `ResponseTooLarge`. `ProviderClient::call_with_cancel` uses the streaming path for `stream = true`: cancellation is checked before credentials/transport and between body chunks (before each chunk after the first); a blocked read stays bounded by the request timeout. An aborted response parses only the complete newline-terminated lines of the accepted partial body (an unterminated trailing line is discarded), keeps non-terminal events parsed from complete frames received before the abort, never emits `usage` or `done`, and ends with exactly one terminal `cancelled` error; a terminal provider error or `malformed` frame already parsed from complete accepted lines is kept. Non-streaming requests are unchanged.
- Cancellation (`ProviderClient::call_with_cancel`) is checked before credentials/transport (zero outbound requests), between body chunks of an incrementally delivered streaming response and between stream lines. Cancellation returns a terminal `cancelled` error without `done`; partial text is not confirmed. The `cancelled` kind extends the WP00 2b prototype set additively for Round 3 Q23 cancellation normalization.
- HTTP 429 without reset information maps to `rate_limited` with `retry_after_s = null` and `reset_at = null`. Only authoritative reset headers are used (`anthropic-ratelimit-*-reset` RFC 3339 or explicit epoch `x-ratelimit-reset-at`); ambiguous numeric headers are ignored. Malformed chunks, partial streams without terminal markers, disconnects and timeouts end in a terminal error, never `done`.

## Adapters and routes

| Provider (`ProviderKind`) | Wire family | Default endpoint | Auth | Route |
|---|---|---|---|---|
| OpenAI | Responses API SSE | `https://api.openai.com/v1/responses` | `Authorization: Bearer` | official (MVP pair) |
| Anthropic | Messages SSE | `https://api.anthropic.com/v1/messages` (`anthropic-version: 2023-06-01`) | `x-api-key` | official (MVP pair) |
| Gemini | `generateContent` stream SSE | `https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent?alt=sse` | `x-goog-api-key` | official API key |
| Mistral | OpenAI Chat Completions SSE | `https://api.mistral.ai/v1/chat/completions` | `Authorization: Bearer` | official API key |
| Kimi | OpenAI Chat Completions SSE | `https://api.moonshot.ai/v1/chat/completions` | `Authorization: Bearer` | official API key |
| DeepSeek | OpenAI Chat Completions SSE | `https://api.deepseek.com/chat/completions` | `Authorization: Bearer` | official API key; JSON object mode only (`JsonSchema` refused) |
| Ollama local | `/api/chat` NDJSON | `http://localhost:11434/api/chat` | none | local, no credential |
| OpenAI-compatible | OpenAI Chat Completions SSE | configured base URL + `/v1/chat/completions` | `Authorization: Bearer` | endpoint-defined; all capabilities start `unknown` and must be declared/probed |
| Gemini experimental | Gemini stream SSE profile | configured base URL + `/v1beta/models/{model}:streamGenerateContent?alt=sse` | `Authorization: Bearer` | experimental, per-account opt-in + visible label; permission status recorded as prohibited for third-party use without written authorization (ADR 0009) |
| OpenAI subscription (`openai_subscription()`) | Responses API SSE | `https://chatgpt.com/backend-api/codex/responses` | `Authorization: Bearer` OAuth + `originator: synapbench`, `User-Agent: SynapBench/0.1` and JWT-derived `ChatGPT-Account-ID`/residency headers when present; body adds fixed `instructions`, `store: false` and typed `input_text`/`output_text` content parts | experimental Codex OAuth/backend route (Round 20 Q265, ADR 0009), per-account opt-in + visible label; restricted/experimental permission status; embedded public OAuth client id default (`app_EMoamEEZ73f0CkXaXp7hrann`), no client secret or credential; live-smoke contract v7 (ADR 0082) |
| Anthropic subscription (`anthropic_subscription()`) | Messages SSE | `https://api.anthropic.com/v1/messages` (`anthropic-version: 2023-06-01`, `anthropic-beta: claude-code-20250219,oauth-2025-04-20`, `user-agent: claude-code/2.1.332 (external, cli)`, `x-app: cli`; `system` opens with the Claude Code system text block) | `Authorization: Bearer` OAuth token (never `x-api-key`) | experimental Claude Code OAuth/setup-token route (Round 20 Q265, ADR 0009), per-account opt-in + visible label; restricted/experimental permission status; console API keys refused on the OAuth route; embedded public OAuth client id default (`9d1c250a-e61b-44d9-88ed-5944d1962f5e`), no client secret or credential; live-smoke contract v7 (ADR 0082) |
| Gemini / Antigravity subscription (`SubscriptionRoute::GeminiAntigravity`, adapter `gemini_antigravity_subscription(project_id)`) | `GeminiCloudCode`: `POST https://cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse` (project discovery `POST /v1internal:loadCodeAssist`; envelope `{project, model, request, requestType: "agent", userAgent: "antigravity", requestId}` over the Gemini-shaped request; wrapped SSE `{response: {candidates, usageMetadata}}`) | authorize `https://accounts.google.com/o/oauth2/v2/auth`, token `https://oauth2.googleapis.com/token`, loopback redirect `http://localhost:51121/oauth-callback` | `Authorization: Bearer` Google OAuth access token; `User-Agent: antigravity/cli/1.5.18`, `Accept: text/event-stream`; exchange/refresh forms carry the public installed-app client secret from the owner's local client config outside the repository | experimental Gemini/Antigravity subscription route (Round 20 Q265, ADR 0009), per-account opt-in + visible label; restricted/experimental permission status; no Google client id or secret embedded in the repository — resolved at runtime from the owner's local client config file (mode 0600, outside the tracked tree), a local TokenApp checkout or the named env override; missing configuration → `subscription_client_id_unavailable`; live-smoke plan-only and Cloud Code inference runs supported (contract v4, ADR 0083); missing discovery project → `subscription_project_unavailable` |

Request-shape details (all fixture-verified in `provider-contracts` tests):

- OpenAI Responses: `input`, `reasoning.effort`, `text.format` (`json_object`/`json_schema`), flat function tools.
- OpenAI Chat family (Mistral/Kimi/DeepSeek/compatible): `messages`, `stream_options.include_usage`, `reasoning_effort`, `response_format`, nested function tools.
- Anthropic: system messages lifted to `system`, `max_tokens`, `tools.input_schema`, `output_config.effort` and `output_config.format`.
- Gemini: `contents`, `generationConfig` (`maxOutputTokens`, `responseMimeType`/`responseSchema`, `thinkingConfig.thinkingLevel`), `tools.functionDeclarations`. Gemini Cloud Code envelope (experimental Gemini / Antigravity route): `project`, `model`, `request` (the Gemini shape), `requestType: "agent"`, `userAgent: "antigravity"`, `requestId`; wrapped SSE chunks carry the Gemini chunk under `response`.
- Ollama: `messages`, `options.num_predict`, `think`, `tools`, `format` (JSON schema or `json`).
- Effort mapping: Minimal/Low/Medium/High/ExtraHigh map to lowercase wire values when the model capability snapshot declares the level and the provider maps it; `Adaptive` sends no override. The fixture table is labelled `advertised` provenance until live verification (WP03/MVP carry-forward).

## Capability registry, provenance and model consent

SQLite tables added by `migrations/0003_provider_catalog.sql`:

- `provider_catalog_snapshots(provider, account_id, model_id, model_version, source, fetched_at, capabilities_json)` — immutable refresh records; latest per `(provider, account, model, version)` is the current catalog.
- `model_consent(provider, account_id, model_id, model_version, decision ∈ {enabled, not_now, declined}, decided_at)` — persisted per-model decisions.
- `model_notifications(provider, account_id, model_id, model_version, first_notified_at)` — dedupe state for discovery notifications.
- `provider_account_routes(provider, account_id, route_class ∈ {official, experimental}, experimental_opt_in, permission_status, recorded_at)` — experimental opt-in and provider-permission provenance.
- `project_provider_constraints(project_id, local_only, allowed_providers_json, pinned_model_id, pinned_model_version, spending_limit_eur, updated_at)` — hard project constraints; spending enforcement/reservations remain WP06.

Capability semantics:

- `ModelCapabilities` carries `streaming`, `tools`, `structured_outputs ∈ {none, json_object, json_schema}`, `modalities`, `effort_levels`, context/output limits, caching, usage/quota reporting, price snapshot fields, `experimental`, lifecycle and a per-field provenance map with `documented`, `advertised`, `tested`, `observed`, `overridden`, `unknown`.
- `merge_probed` applies only fields explicitly labelled by a probe; they become `observed` (or `tested` if the probe says so). Unprobed fields keep their declared value and provenance.
- A failed catalog refresh returns `failed_reason` and `catalog_count` of the previous catalog; it never clears or replaces stored snapshots. Snapshot identity includes `model_version`, so a new version is a new model requiring a new decision.
- Discovery/refresh never grants consent. Repeated refreshes deduplicate notifications; `Not now` and `Declined` persist across refresh/restart and suppress re-notification; later `Enabled` is allowed explicitly. Unapproved models are refused with `ConsentRequired` before credential access or network I/O. Enabling a model writes only the consent row; project constraints, pins, allowed providers, local-only flag and spending limit remain unchanged.

Runtime gates in the provider client (before credentials/transport):

1. Request bounds and capability validation (streaming/tools/structured output/modalities/effort/max output).
2. Experimental route requires both adapter opt-in and persisted per-account opt-in (`ExperimentalOptInRequired`).
3. Project constraints: `local_only` denies external providers; `allowed_providers` narrows; a pinned model/version mismatch returns `PinnedModelMismatch`.
4. Model consent (`ConsentRequired`).
5. Credential-state precheck (`expired` → `auth_expired`, `revoked` → `auth_revoked` terminal events with zero outbound requests).
6. Cancellation check.
7. Endpoint build, credential injection, transport, parse.

## Auth, credential injection and fixture transport

- `CredentialSource` exposes secret bytes only inside the request-builder closure. `BrokerCredentialSource` delegates to the WP02 `Broker::request_credential` with the exact target (host, port, path, resolved IP) and maps broker waits/denials/redaction failures fail-closed (`waiting_for_credential` is not a retry loop).
- Broker bridge framing: the HTTP response body crosses the broker closure as UTF-8 text (`body_text`) so the broker redactor scans and redacts secret echoes before normalized parsing. Binary or non-UTF-8 bodies are not supported by this fixture bridge; provider API/SSE payloads are text JSON. This closes the byte-array bypass found during WP03 testing (see ADR 0015).
- `FixtureHttpTransport` permits only `http://` loopback hosts (`127.0.0.1`, `localhost`, `[::1]`); any other host or `https://` is refused before opening a socket (`LiveCallsDisabled`). Real TLS/OAuth transport and live refresh remain gated on the recorded cost ceiling and separate owner authorization.
- Credential expiry/revocation prechecks and HTTP 401/403 classification return sanitized normalized errors; no account switch, pooling or paid-route substitution is implemented in WP03.
- The loopback fixture server (`FixtureServer`) is scripted and captures request method/path/headers/body for assertions. Tests use synthetic canaries only.

## Decision-model contracts (Laya and Jev)

- `DecisionAdapter::laya()` uses `https://api.laya.studio`, `x-api-key`; `DecisionAdapter::jev()` uses `https://api.typesafe.ai`, `Authorization: Bearer`. Both post a typed `{state, questions[]}` request to `/v1/systemone`; providers remain distinct adapters/configuration, not a shared generative route.
- Question types: `choice {id, prompt, choices}`, `score {id, prompt}`, `noul {id, prompt}`, `box {id, prompt}`; 1–32 questions, unique non-empty ids, non-empty choices.
- Response parsing requires model identity (`model_version` or `model`), answers matching every question exactly once, choice values within options, finite scores in `[0,1]`, boolean `noul`, four finite `box` coordinates; usage input tokens are labelled `reported` or `unknown`. Malformed/out-of-range responses and provider errors/outages return `FallbackToRules { kind, visible_reason }` (no silent generative substitution).
- `DecisionAnswer`, `DecisionResult` and `DecisionOutcome` expose `effect() == DecisionEffect::None`: scores/decisions are advice and can never create approvals, grants, permissions or policy changes.
- `DecisionClient` applies the same project constraints and model consent gates before credential access; expired/revoked credentials return an explicit rule fallback.

## Retry and health primitives

- `BackoffPolicy::delay_ms(attempt, random)` performs bounded exponential backoff with deterministic jitter from injected randomness; attempts at/above `max_attempts` return `None`; no wall-clock sleep occurs in the primitive.
- `CircuitBreaker` counts only transient failures (`rate_limited`, `disconnected`, `timeout`, `server_error`), opens for a configured duration using the injected clock, transitions to half-open after expiry and closes on success. The WP06 quota/failover evaluation over these primitives and the durable breaker state live in the [quota/failover contract](quota-failover-contracts.md).

## CLI and CI checks

- `synapbench provider-fixture --dir <dir> --audit-db <db>` — runs the reproducible WP03 fixture: 11 routes via loopback fixture server and WP02 broker/vault/audit, catalog refresh (11 notifications, repeated refresh 0, failed refresh preserves catalog), consent gating before calls, experimental Gemini opt-in, credential expiry/revocation precheck, canary redaction and secret-free audit chain. Prints `{"ok":true,"checks":21,"adapters":11,"notifications":11,"dedup_notifications":0,"catalog_count":11,"requests":11,"audit_entries":24,"canary_findings":0}` (values shown from the local run; audit entries grow with fixture steps).
- CI runs `provider-fixture` and `audit-verify` after the WP02 security fixture; the existing `scan-canaries`, live-call guard, cargo-deny and Gitleaks gates remain in place. A canary in a scanned file fails `scan-canaries` with exit 1.

## Layout additions

- `crates/synapbench-providers`: `contract` (normalized types), `adapters` (request builders/parsers/error classification), `capability` (registry/provenance/consent/constraints), `client` (gates, credential sources, broker bridge), `decision` (Laya/Jev typed adapters), `backoff` (backoff/circuit breaker), `transport` (loopback fixture HTTP client), `fixture_server` (scripted loopback server), `live_smoke` (policy harness/ledger), `live_transport` (HTTPS live transport), `subscription` (experimental subscription OAuth routes, token model, device-code/refresh/PKCE authorize and exchange requests and the local mode-0600 token store), `oauth_client_discovery` (public OAuth client configuration discovery from locally installed application sources with the env override → local source → embedded default chain).
- `migrations/0003_provider_catalog.sql`: catalog/consent/notification/route/constraint tables.
- `crates/synapbench-cli/src/provider_fixture.rs`: reproducible provider fixture used by CI and tests. `crates/synapbench-cli/src/subscription_auth.rs` (`subscription-auth`, `subscription-client-id`) and `crates/synapbench-cli/src/subscription_fixture.rs` (`subscription-fixture`) provide the local subscription login/import, the client-id resolution report and the loopback subscription fixture.
- The experimental subscription route descriptors are additive adapter constructors recorded under provider adapter/event contract version 1 at the time of that slice (extended to version 2 by [ADR 0084](../adr/0084-wp03-non-streaming-parsing.md)); their endpoint, header, token-lifecycle and token-store rules live in the [live-smoke contracts](live-smoke-contracts.md) version 3 and [ADR 0082](../adr/0082-wp03-subscription-oauth-routes.md).

## Evidence limits (carry-forward)

All WP03 evidence is local fixture/documented-shape evidence: no live provider, account, credential, paid call, TLS connection to a provider, real OAuth login, paid spend or remote deployment was used. The experimental subscription routes (OpenAI Codex device flow, Anthropic setup-token import, Gemini/Antigravity loopback PKCE), their refresh requests, the client-id discovery from local application sources and the local token store are fixture-tested over loopback servers only; real OAuth login, token refresh/revocation at the provider, provider-block behavior and live wire formats must still be verified by the owner-executed live smoke runs under the Round 20 ceilings. The Gemini/Antigravity Cloud Code inference adapter (project discovery plus wrapped SSE smoke call) is fixture-tested over loopback fixtures only; real wire acceptance of the Cloud Code envelope, the discovery response and the wrapped SSE frames still requires a separately owner-executed live run. Wire shapes follow the WP00 provider matrix and 2b prototype; real wire formats, quota/billing payloads, context/output limits, pricing snapshots and provider-block behavior still require live smoke tests under an explicit cost ceiling and separate owner authorization. Independent review of the provider/auth boundary remains a WP15 gate. Non-streaming responses and incremental streaming delivery with mid-stream abort are fixture-tested against documented wire shapes and loopback/TLS fixtures only (no live verification); actual spend reservations/failover routing (WP06), UI notifications (WP12/WP13) and model-driven tool approval (WP04) remain out of scope.
