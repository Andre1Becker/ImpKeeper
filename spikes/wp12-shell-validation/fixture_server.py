#!/usr/bin/env python3
"""Loopback fixture server for the WP12 shell-validation spike."""
import argparse
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

ROOT = Path(__file__).resolve().parent
DIST = ROOT / "web" / "dist"
REPORTS = ROOT / "reports"

CONTENT_TYPES = {
    ".js": "text/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".json": "application/json",
    ".html": "text/html; charset=utf-8",
    ".woff2": "font/woff2",
    ".png": "image/png",
}


class Handler(BaseHTTPRequestHandler):
    server_version = "SpikeFixture/1.0"

    def log_message(self, format, *args):  # noqa: A002
        REPORTS.mkdir(exist_ok=True)
        with open(REPORTS / "requests.log", "a") as log:
            log.write("%s %s\n" % (self.address_string(), format % args))

    def _send(self, status, body=b"", content_type="application/json"):
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def do_OPTIONS(self):
        self._send(204)

    def do_GET(self):
        parsed = urlparse(self.path)
        if parsed.path == "/favicon.ico":
            self._send(204)
            return
        if parsed.path == "/health":
            self._send(200, b'{"ok":true}')
            return
        if parsed.path == "/fixture.json":
            self._send(200, json.dumps({"project": "Tidepool", "source": "loopback-fixture"}).encode())
            return
        if parsed.path in ("/", "/index.html"):
            self._send(200, (DIST / "index.html").read_bytes(), CONTENT_TYPES[".html"])
            return
        target = (DIST / parsed.path.lstrip("/")).resolve()
        if not str(target).startswith(str(DIST.resolve())) or not target.is_file():
            self._send(404, b'{"error":"not found"}')
            return
        self._send(200, target.read_bytes(), CONTENT_TYPES.get(target.suffix, "application/octet-stream"))

    def do_POST(self):
        parsed = urlparse(self.path)
        if parsed.path != "/report":
            self._send(404, b'{"error":"not found"}')
            return
        length = int(self.headers.get("Content-Length", "0"))
        if length > 2_000_000:
            self._send(413, b'{"error":"too large"}')
            return
        data = json.loads(self.rfile.read(length) or b"{}")
        name = parse_qs(parsed.query).get("name", [data.get("name", "report")])[0]
        safe = "".join(c for c in str(name) if c.isalnum() or c in "-_")
        REPORTS.mkdir(exist_ok=True)
        (REPORTS / f"{safe}.json").write_text(json.dumps(data, indent=2))
        self._send(200, b'{"ok":true}')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=18766)
    args = parser.parse_args()
    ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
