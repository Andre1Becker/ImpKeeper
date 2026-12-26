#!/usr/bin/env python3
"""Loopback OpenAI-compatible fixture provider for the MVP demo runbook.

Serves the recorded WP04 SSE turns on an explicit loopback address only so the
fixture-backed demonstration in `docs/runbooks/mvp-demo.md` can run locally
with no network egress, no credentials and no live provider call. Each POST to
`/v1/chat/completions` consumes the next scripted response:

- `tool-then-citation`: the tool-call turn, then the citation turn (the
  provider-A flow of `fixtures/wp04/tool-turn.sse` and `citation-turn.sse`)
  for the default service, which needs no approval.
- `approval-then-citation`: the tool-call turn, then the tool-call turn again
  on the resumed invocation after an approved decision, then the citation turn
  (the approval-inbox flow of a service started with `--ask-read`, where the runner re-asks the tool call
  before the confirmed read is dispatched once).
- `tool-then-quota`: the tool-call turn, then the documented quota error
  response (`429` with an `insufficient_quota` error body) on the continuation
  request, to demonstrate the injected failure at the adapter boundary.

Once the script is exhausted every further request answers `500` with
`script_exhausted`, so a repeated provider call is visible instead of silently
answered. Every response and the ready line is printed as one compact JSON line.
"""

import argparse
import json
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

FIXTURE_DIR = Path(__file__).resolve().parent.parent / "wp04"
TOOL_TURN = FIXTURE_DIR / "tool-turn.sse"
CITATION_TURN = FIXTURE_DIR / "citation-turn.sse"
QUOTA_BODY = (
    b'{"error":{"code":"insufficient_quota","message":"quota exhausted"}}'
)
QUOTA_STATUS = 429
LOOPBACK_HOST = "127.0.0.1"

SCRIPTS = {
    "tool-then-citation": [
        ("sse", TOOL_TURN, "tool-turn"),
        ("sse", CITATION_TURN, "citation-turn"),
    ],
    "approval-then-citation": [
        ("sse", TOOL_TURN, "tool-turn"),
        ("sse", TOOL_TURN, "tool-turn"),
        ("sse", CITATION_TURN, "citation-turn"),
    ],
    "tool-then-quota": [
        ("sse", TOOL_TURN, "tool-turn"),
        ("quota", None, "quota-error"),
    ],
}


class FixtureProvider(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, addr, script_name):
        self.script_name = script_name
        self.script = SCRIPTS[script_name]
        self.served = 0
        self.lock = threading.Lock()
        super().__init__(addr, FixtureHandler)

    def next_response(self):
        with self.lock:
            index = self.served
            self.served += 1
        if index >= len(self.script):
            return None
        return self.script[index]


class FixtureHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format, *args):
        return

    def send_json(self, status, payload):
        body = json.dumps(payload, separators=(",", ":")).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.close_connection = True

    def do_POST(self):
        path = urlsplit(self.path).path
        length = int(self.headers.get("Content-Length", "0") or "0")
        if length:
            self.rfile.read(length)
        if not path.endswith("/chat/completions"):
            self.record(404, "not-found")
            self.send_json(
                404,
                {
                    "error": {
                        "code": "not_found",
                        "message": "the fixture provider only answers POST /v1/chat/completions",
                    }
                },
            )
            return
        entry = self.provider().next_response()
        if entry is None:
            self.record(500, "script-exhausted")
            self.send_json(
                500,
                {
                    "error": {
                        "code": "script_exhausted",
                        "message": "no scripted response left",
                    }
                },
            )
            return
        kind, fixture_path, turn = entry
        if kind == "quota":
            self.record(QUOTA_STATUS, turn)
            self.send_json(
                QUOTA_STATUS, json.loads(QUOTA_BODY.decode("utf-8"))
            )
            return
        body = fixture_path.read_bytes()
        self.record(200, turn)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.close_connection = True

    def do_GET(self):
        self.send_json(
            405,
            {
                "error": {
                    "code": "method_not_allowed",
                    "message": "the fixture provider only answers POST /v1/chat/completions",
                }
            },
        )

    def provider(self):
        assert isinstance(self.server, FixtureProvider)
        return self.server

    def record(self, status, turn):
        print(
            json.dumps(
                {
                    "request": self.provider().served,
                    "path": urlsplit(self.path).path,
                    "status": status,
                    "turn": turn,
                },
                separators=(",", ":"),
            ),
            flush=True,
        )


def parse_addr(raw):
    host, sep, port_text = raw.rpartition(":")
    if not sep or host != LOOPBACK_HOST:
        raise argparse.ArgumentTypeError(
            f"--addr must be {LOOPBACK_HOST}:<port> (loopback only)"
        )
    try:
        port = int(port_text)
    except ValueError as error:
        raise argparse.ArgumentTypeError("--addr port must be a number") from error
    if not 1 <= port <= 65535:
        raise argparse.ArgumentTypeError("--addr port must be 1..65535")
    return (host, port)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--addr",
        type=parse_addr,
        default=(LOOPBACK_HOST, 11500),
        help="loopback host:port to bind (default 127.0.0.1:11500)",
    )
    parser.add_argument(
        "--script",
        choices=sorted(SCRIPTS),
        default="tool-then-citation",
        help="scripted response sequence (default tool-then-citation)",
    )
    args = parser.parse_args()
    for fixture in (TOOL_TURN, CITATION_TURN):
        if not fixture.is_file():
            parser.error(f"missing recorded fixture: {fixture}")
    server = FixtureProvider(args.addr, args.script)
    host, port = server.server_address[0], server.server_address[1]
    print(
        json.dumps(
            {
                "kind": "fixture_provider_ready",
                "address": f"{host}:{port}",
                "script": args.script,
            },
            separators=(",", ":"),
        ),
        flush=True,
    )
    try:
        server.serve_forever(poll_interval=0.2)
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    sys.exit(main())
