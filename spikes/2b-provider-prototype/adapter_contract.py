#!/usr/bin/env python3
"""Two candidate adapter contracts (OpenAI-style and Anthropic-style SSE) -> normalized events.

Spike 2b only. Fixture transport; no live provider calls; credentials are synthetic canaries.
"""
import json
import socket
import urllib.error
import urllib.request
from dataclasses import dataclass, asdict


@dataclass
class NormalizedError(Exception):
    kind: str
    retry_after_s: float | None = None
    reset_at: str | None = None
    sanitized_message: str = "provider request failed"

    def to_event(self):
        return {"type": "error", **asdict(self)}

    def __str__(self):
        return f"{self.kind}: {self.sanitized_message}"


RATE_LIMIT_CODES = {"rate_limit_exceeded", "rate_limit_error", "rate_limited"}
QUOTA_CODES = {"insufficient_quota", "billing_error", "quota_exhausted", "credit_balance_too_low"}
AUTH_CODES = {"invalid_api_key", "authentication_error", "auth_revoked", "permission_error"}


def _header_retry_after(headers):
    if headers is None:
        return None
    raw = headers.get("retry-after") or headers.get("Retry-After")
    if raw is None:
        return None
    try:
        val = float(raw)
        return val if val >= 0 else None
    except ValueError:
        return None


def classify_http_error(status, headers, body):
    """Map provider-specific error payloads to the normalized error set. Never returns raw body text."""
    code = None
    try:
        obj = json.loads(body.decode("utf-8", "replace"))
        if isinstance(obj.get("error"), dict):
            code = obj["error"].get("code") or obj["error"].get("type")
        else:
            code = obj.get("type")
    except Exception:
        code = None
    retry_after = _header_retry_after(headers)
    if status == 429 and code in QUOTA_CODES:
        return NormalizedError("quota_exhausted", None, None, "provider quota or budget exhausted")
    if status in (402,) or code in QUOTA_CODES:
        return NormalizedError("quota_exhausted", None, None, "provider quota or budget exhausted")
    if status == 429 or code in RATE_LIMIT_CODES:
        return NormalizedError("rate_limited", retry_after, None, "provider rate limit reached")
    if status in (401, 403) or code in AUTH_CODES:
        return NormalizedError("auth_revoked", None, None, "provider credential invalid or revoked")
    if status == 400:
        return NormalizedError("invalid_request", None, None, "provider rejected the request")
    if status >= 500:
        return NormalizedError("server_error", retry_after, None, "provider server error")
    return NormalizedError("server_error", retry_after, None, f"provider returned HTTP {status}")


class BaseAdapter:
    name = "base"
    path = ""
    auth_style = "bearer"

    def __init__(self, base_url, credential_handle):
        self.base_url = base_url.rstrip("/")
        self.credential_handle = credential_handle  # opaque in production; fixture value here
        self._tool_args_buffer = {}

    def _headers(self, fixture_case):
        headers = {"Content-Type": "application/json", "X-Fixture-Case": fixture_case}
        if self.auth_style == "bearer":
            headers["Authorization"] = f"Bearer {self.credential_handle}"
        else:
            headers["x-api-key"] = self.credential_handle
            headers["anthropic-version"] = "2023-06-01"
        return headers

    def _post(self, payload, fixture_case, timeout=2.0):
        req = urllib.request.Request(
            self.base_url + self.path,
            data=json.dumps(payload).encode(),
            headers=self._headers(fixture_case),
            method="POST",
        )
        try:
            return urllib.request.urlopen(req, timeout=timeout)
        except urllib.error.HTTPError as exc:
            body = exc.read()
            raise classify_http_error(exc.code, exc.headers, body) from None
        except (urllib.error.URLError, socket.timeout, TimeoutError):
            raise NormalizedError("timeout", None, None, "provider request timed out") from None

    def stream(self, payload, fixture_case="stream_text", timeout=2.0):
        """Yield normalized event dicts. Exactly one terminal event on success or error."""
        self._tool_args_buffer = {}
        usage = {"input_tokens": None, "output_tokens": None, "total_tokens": None, "source": "reported"}
        done = False
        try:
            resp = self._post(payload, fixture_case, timeout=timeout)
            try:
                for raw_line in resp:
                    line = raw_line.decode("utf-8", "replace").strip()
                    if not line:
                        continue
                    if line.startswith("event:"):
                        continue
                    if line.startswith("data:"):
                        data = line[5:].strip()
                        if data == "[DONE]":
                            break
                        try:
                            obj = json.loads(data)
                        except json.JSONDecodeError:
                            raise NormalizedError("malformed", None, None, "malformed provider stream chunk") from None
                        for ev in self._handle_chunk(obj, usage):
                            if ev["type"] == "done":
                                done = True
                            yield ev
            finally:
                resp.close()
            if not done:
                raise NormalizedError("disconnected", None, None, "provider stream ended before terminal event")
        except NormalizedError as err:
            yield err.to_event()

    def _handle_chunk(self, obj, usage):
        raise NotImplementedError


class OpenAIAdapter(BaseAdapter):
    name = "openai-chat-fixture"
    path = "/openai/v1/chat/completions"
    auth_style = "bearer"

    def _handle_chunk(self, obj, usage):
        if "usage" in obj and obj["usage"]:
            u = obj["usage"]
            usage["input_tokens"] = u.get("prompt_tokens")
            usage["output_tokens"] = u.get("completion_tokens")
            usage["total_tokens"] = u.get("total_tokens")
            yield {"type": "usage", **usage}
        choices = obj.get("choices") or []
        for ch in choices:
            delta = ch.get("delta") or {}
            if delta.get("content"):
                yield {"type": "text_delta", "text": delta["content"]}
            for tc in delta.get("tool_calls") or []:
                idx = tc.get("index", 0)
                fn = tc.get("function") or {}
                buf = self._tool_args_buffer.setdefault(idx, {"id": None, "name": None, "arguments": ""})
                if tc.get("id"):
                    buf["id"] = tc["id"]
                if fn.get("name"):
                    buf["name"] = fn["name"]
                if fn.get("arguments"):
                    buf["arguments"] += fn["arguments"]
                if buf["id"] and buf["name"]:
                    try:
                        parsed = json.loads(buf["arguments"]) if buf["arguments"] else {}
                    except json.JSONDecodeError:
                        parsed = None
                    if isinstance(parsed, dict):
                        yield {"type": "tool_call", "id": buf["id"], "name": buf["name"], "arguments_json": parsed}
                        del self._tool_args_buffer[idx]
            if ch.get("finish_reason"):
                reason = "tool_use" if ch["finish_reason"] == "tool_calls" else "stop"
                # usage may arrive in the same chunk before finish_reason was processed
                yield {"type": "done", "stop_reason": reason, "provider_request_id": obj.get("id")}


class AnthropicAdapter(BaseAdapter):
    name = "anthropic-messages-fixture"
    path = "/anthropic/v1/messages"
    auth_style = "x-api-key"

    def _handle_chunk(self, obj, usage):
        t = obj.get("type")
        if t == "message_start":
            msg = obj.get("message") or {}
            u = msg.get("usage") or {}
            usage["input_tokens"] = u.get("input_tokens")
            usage["output_tokens"] = u.get("output_tokens")
            if usage["input_tokens"] is not None and usage["output_tokens"] is not None:
                usage["total_tokens"] = usage["input_tokens"] + usage["output_tokens"]
            return
        if t == "content_block_start":
            block = obj.get("content_block") or {}
            if block.get("type") == "tool_use":
                self._tool_args_buffer[obj.get("index", 0)] = {
                    "id": block.get("id"), "name": block.get("name"), "arguments": "",
                }
            elif block.get("type") == "text" and block.get("text"):
                yield {"type": "text_delta", "text": block["text"]}
            return
        if t == "content_block_delta":
            d = obj.get("delta") or {}
            if d.get("type") == "text_delta":
                yield {"type": "text_delta", "text": d.get("text", "")}
            elif d.get("type") == "thinking_delta":
                yield {"type": "reasoning_delta", "text": d.get("thinking", "")}
            elif d.get("type") == "input_json_delta":
                idx = obj.get("index", 0)
                buf = self._tool_args_buffer.setdefault(idx, {"id": None, "name": None, "arguments": ""})
                buf["arguments"] += d.get("partial_json", "")
            return
        if t == "content_block_stop":
            idx = obj.get("index", 0)
            buf = self._tool_args_buffer.pop(idx, None)
            if buf and buf["id"] and buf["name"]:
                try:
                    parsed = json.loads(buf["arguments"]) if buf["arguments"] else {}
                except json.JSONDecodeError:
                    parsed = None
                if isinstance(parsed, dict):
                    yield {"type": "tool_call", "id": buf["id"], "name": buf["name"], "arguments_json": parsed}
            return
        if t == "message_delta":
            u = obj.get("usage") or {}
            if u.get("output_tokens") is not None:
                usage["output_tokens"] = u["output_tokens"]
                if usage["input_tokens"] is not None:
                    usage["total_tokens"] = usage["input_tokens"] + usage["output_tokens"]
                yield {"type": "usage", **usage}
            stop = (obj.get("delta") or {}).get("stop_reason")
            if stop:
                yield {"type": "done", "stop_reason": "tool_use" if stop == "tool_use" else "stop", "provider_request_id": obj.get("id")}
            return
        if t == "message_stop":
            return
        if t == "error":
            err = (obj.get("error") or {}).get("type")
            raise classify_http_error(400 if err == "invalid_request_error" else 500, None, json.dumps(obj).encode())


def bounded_backoff(attempt, max_wait_s=60.0, rng=None):
    """Unknown reset: bounded exponential backoff with jitter; never invents a reset time."""
    rng = rng or __import__("random").Random(1234)
    base = min(max_wait_s, 2.0 ** attempt)
    return round(min(max_wait_s, base * (0.5 + rng.random() * 0.5)), 3)


def route_decision(provider_errors, paid_fallback_authorized=False):
    """Fixture router: exhausted/rate-limited primary never silently uses paid fallback."""
    last = provider_errors[-1] if provider_errors else None
    if isinstance(last, dict) and last.get("type") == "error":
        if last["kind"] == "quota_exhausted":
            if paid_fallback_authorized:
                return {"action": "fallback", "wait_reason": None}
            return {"action": "wait", "wait_reason": "waitingForQuota"}
        if last["kind"] == "rate_limited":
            if last.get("retry_after_s") is not None:
                return {"action": "wait", "wait_reason": "waitingForRateLimit", "wait_s": last["retry_after_s"]}
            return {"action": "wait", "wait_reason": "waitingForRateLimit", "wait_s": bounded_backoff(0)}
    return {"action": "proceed", "wait_reason": None}
