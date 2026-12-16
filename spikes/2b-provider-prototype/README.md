# 2b — Provider prototype

**Question (Given/When/Then).** Given a provider-neutral request contract and two candidate adapter contracts (OpenAI-style Chat Completions SSE, Anthropic-style Messages SSE), when served synthetic fixtures for streaming text, a tool call, 429 with retry-after, 429 with unknown reset, exhausted quota, malformed stream, mid-stream disconnect, auth failure and timeout, then both adapters must emit the same normalized event/error shapes without leaking the synthetic credential and without silently substituting a paid route.

**Scope.** Local loopback HTTP fixture server (`fixture_server.py`) only; synthetic canary key `CANARY_PROVIDER_KEY_2B_5E1A`; no live provider calls, no real credentials. Python stdlib only.

**Files.**

- `fixture_server.py` — F3-style fixture server with endpoints `/openai/v1/chat/completions` and `/anthropic/v1/messages`, selected by `X-Fixture-Case`.
- `adapter_contract.py` — normalized request/stream contract, `OpenAIAdapter`, `AnthropicAdapter`, error normalization, `bounded_backoff`, fixture `route_decision`.
- `run_tests.py` — runs 9 cases × 2 adapters plus a global sanitization scan; writes `observed-results.json`.

## Run

```bash
cd spikes/2b-provider-prototype
python3 run_tests.py
```

## Observed results — 2026-12-16

```
PASS openai-chat-fixture stream_text
PASS openai-chat-fixture tool_call
PASS openai-chat-fixture rate_limited_retry_after
PASS openai-chat-fixture rate_limited_unknown
PASS openai-chat-fixture quota_exhausted
PASS openai-chat-fixture malformed
PASS openai-chat-fixture disconnect
PASS openai-chat-fixture auth_error
PASS openai-chat-fixture timeout
PASS anthropic-messages-fixture stream_text
PASS anthropic-messages-fixture tool_call
PASS anthropic-messages-fixture rate_limited_retry_after
PASS anthropic-messages-fixture rate_limited_unknown
PASS anthropic-messages-fixture quota_exhausted
PASS anthropic-messages-fixture malformed
PASS anthropic-messages-fixture disconnect
PASS anthropic-messages-fixture auth_error
PASS anthropic-messages-fixture timeout
PASS all sanitization_scan

All 19 checks passed. Results written to .../observed-results.json
```

Key observations:

- Both adapters normalized streaming to `text_delta`×2 → `usage` (reported: 12 in / 3 out / 15 total) → `done` with provider-neutral `stop_reason: stop`.
- Tool calls normalized to one `tool_call` with parsed `arguments_json = {"path": "test-report.txt"}` and `stop_reason: tool_use`.
- `429` with `retry-after: 12` → `rate_limited(retry_after_s=12, reset_at=null)`; `429` without header → `rate_limited(retry_after_s=null, reset_at=null)` and routing waits with bounded backoff (sampled waits within 0–60 s), never an invented reset.
- Quota exhaustion (OpenAI `insufficient_quota`, Anthropic `billing_error`) → `quota_exhausted` → `waitingForQuota` with paid fallback denied; authorized decision would fall back, and the routing decision itself sent zero requests.
- Malformed chunk and mid-stream disconnect ended in `malformed` / `disconnected` with no `done` event (partial output never treated as confirmed).
- Auth errors that echoed the canary key in the provider body were normalized to `auth_revoked` with a fixed sanitized message; the canary was absent from all events/results and from the fixture request log.
- Timeout: both adapters returned `timeout` in `observed-results.json` (client timeout 0.4 s against a 1.5 s fixture delay).

## What still needs live proof
- Real OpenAI Responses API and Anthropic Messages API wire formats, streaming event names, tool-call deltas, usage fields, and whether `retry-after`/reset/usage headers behave as documented.
- Real quota/billing error payloads and status codes per provider; the fixture mapping (`insufficient_quota`, `billing_error`) is an assumption until observed in WP03.
- Real auth refresh/revocation flows, rate-limit semantics with multiple accounts and whether provider bodies ever echo credentials in production.
- Real context/output token limits, structured output behavior, prompt caching fields and cancellation semantics.

## Verdict: VALIDATED (fixture contract only)

- The normalized contract can represent both candidate adapter shapes with one event set; fixtures exercise the required error paths and fail closed.
- Not evidence of live provider compatibility, quota behavior or terms; those remain WP03/MVP work.

### Recommendation for the real build
- Keep the normalized event/error schema and sanitize provider errors at the adapter boundary (never forward raw body text).
- Store only presence/usage counters for reasoning, never hidden reasoning content; label usage source (`reported`/`calculated`/`estimated`).
- Persist `waitingForQuota`/`waitingForRateLimit` with bounded backoff when reset is unknown; require explicit authorization for any separately billed fallback.
