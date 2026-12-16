#!/usr/bin/env python3
"""Local fixture provider server for spike 2b (F3-style). Synthetic only, loopback only."""
import json
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CANARY_KEY = "CANARY_PROVIDER_KEY_2B_5E1A"
REQUEST_LOG = []
_LOCK = threading.Lock()


def _sse(events):
    return "".join(f"event: {e}\ndata: {json.dumps(d, separators=(',', ':'))}\n\n" for e, d in events)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format, *args):
        # Never write headers or bodies to server logs.
        with _LOCK:
            REQUEST_LOG.append({"method": self.command, "path": self.path, "msg": format % args})

    def _record(self, body):
        auth = self.headers.get("Authorization") or self.headers.get("x-api-key") or ""
        with _LOCK:
            REQUEST_LOG.append({
                "path": self.path,
                "fixture": self.headers.get("X-Fixture-Case"),
                "auth_present": bool(auth),
                "auth_ok": auth.replace("Bearer ", "") == CANARY_KEY,
                "content_length": len(body),
            })

    def _send_json(self, status, obj, extra_headers=None):
        raw = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        for k, v in (extra_headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(raw)

    def _send_sse(self, text, status=200, extra_headers=None):
        raw = text.encode()
        self.send_response(status)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(raw)))
        for k, v in (extra_headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(raw)

    def do_POST(self):
        length = int(self.headers.get("Content-Length", 0))
        body = self.rfile.read(length)
        self._record(body)
        fixture = self.headers.get("X-Fixture-Case", "stream_text")
        is_openai = self.path.startswith("/openai/")

        if fixture == "auth_error":
            msg = f"Incorrect API key provided: {CANARY_KEY}. You can find your API key at example.invalid."
            if is_openai:
                return self._send_json(401, {"error": {"message": msg, "type": "invalid_request_error", "code": "invalid_api_key"}})
            return self._send_json(401, {"type": "error", "error": {"type": "authentication_error", "message": f"invalid x-api-key {CANARY_KEY}"}})

        if fixture == "rate_limited_retry_after":
            if is_openai:
                return self._send_json(429, {"error": {"message": "Rate limit reached", "type": "requests", "code": "rate_limit_exceeded"}}, {"retry-after": "12"})
            return self._send_json(429, {"type": "error", "error": {"type": "rate_limit_error", "message": "Rate limited"}}, {"retry-after": "12"})

        if fixture == "rate_limited_unknown":
            if is_openai:
                return self._send_json(429, {"error": {"message": "Rate limit reached", "type": "requests", "code": "rate_limit_exceeded"}})
            return self._send_json(429, {"type": "error", "error": {"type": "rate_limit_error", "message": "Rate limited"}})

        if fixture == "quota_exhausted":
            if is_openai:
                return self._send_json(429, {"error": {"message": "You exceeded your current quota", "type": "insufficient_quota", "code": "insufficient_quota"}})
            return self._send_json(400, {"type": "error", "error": {"type": "billing_error", "message": "Your credit balance is too low"}})

        if fixture == "malformed":
            partial = (
                'event: content_block_delta\ndata: {"type":"content_block_delta","delta":{"type":"text_delta","text":"Hel"}}\n\n'
                'event: content_block_delta\ndata: {"type":"content_block_delta","delta":\n\n'
                if not is_openai else
                'data: {"choices":[{"delta":{"content":"Hel"}}]}\n\n'
                'data: {"choices":[{"delta":\n\n'
            )
            return self._send_sse(partial)

        if fixture == "disconnect":
            prefix = (
                'data: {"choices":[{"delta":{"content":"Hel"}}]}\n\n'
                if is_openai else
                'event: content_block_delta\ndata: {"type":"content_block_delta","delta":{"type":"text_delta","text":"Hel"}}\n\n'
            )
            raw = prefix.encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Content-Length", str(len(raw) + 500))
            self.end_headers()
            self.wfile.write(raw)
            self.wfile.flush()
            self.close_connection = True
            return

        if fixture == "timeout":
            time.sleep(1.5)
            # fall through would be too late for the client timeout; return cleanly after sleep
            if self.wfile.closed:
                return
            if is_openai:
                return self._send_sse('data: [DONE]\n\n')
            return self._send_sse('event: message_stop\ndata: {"type":"message_stop"}\n\n')

        if fixture == "tool_call":
            if is_openai:
                events = [
                    ("message", {"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "call_1", "type": "function", "function": {"name": "read_report", "arguments": "{\"path\":"}}]}}]}),
                    ("message", {"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": "\"test-report.txt\"}"}}]}}]}),
                    ("message", {"choices": [{"delta": {}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 20, "completion_tokens": 9, "total_tokens": 29}}),
                    ("message", "[DONE]") if False else ("message", {"done": True}),
                ]
                # OpenAI-style final sentinel is not JSON; build manually.
                text = (
                    _sse(events[:3])
                    + "data: [DONE]\n\n"
                )
            else:
                events = [
                    ("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "toolu_1", "name": "read_report", "input": {}}}),
                    ("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{\"path\":\"test-report.txt\"}"}}),
                    ("content_block_stop", {"type": "content_block_stop", "index": 0}),
                    ("message_delta", {"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 9}}),
                    ("message_stop", {"type": "message_stop"}),
                ]
                text = (
                    _sse([("message_start", {"type": "message_start", "message": {"id": "msg_2", "usage": {"input_tokens": 20, "output_tokens": 0}}})])
                    + _sse(events)
                )
            return self._send_sse(text)

        # default: stream_text
        if is_openai:
            text = (
                _sse([("message", {"choices": [{"delta": {"role": "assistant", "content": ""}}]})])
                + _sse([("message", {"choices": [{"delta": {"content": "Hel"}}]})])
                + _sse([("message", {"choices": [{"delta": {"content": "lo"}}]})])
                + _sse([("message", {"choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 12, "completion_tokens": 3, "total_tokens": 15}})])
                + "data: [DONE]\n\n"
            )
        else:
            text = (
                _sse([("message_start", {"type": "message_start", "message": {"id": "msg_1", "usage": {"input_tokens": 12, "output_tokens": 0}}})])
                + _sse([("content_block_start", {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}), ])
                + _sse([("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hel"}})])
                + _sse([("content_block_delta", {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "lo"}})])
                + _sse([("message_delta", {"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 3}})])
                + _sse([("message_stop", {"type": "message_stop"})])
            )
        return self._send_sse(text)


def start_server():
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, f"http://127.0.0.1:{server.server_address[1]}"


if __name__ == "__main__":
    srv, base = start_server()
    print(base)
    try:
        while True:
            time.sleep(3600)
    except KeyboardInterrupt:
        srv.shutdown()
