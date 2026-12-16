#!/usr/bin/env python3
"""2f shared fixture server: serves built page/dist and SSE stream, stores reports."""
import json
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
WEB_DIR = HERE / "web"
REPORTS_DIR = HERE / "reports"


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format, *args):
        return

    def _cors(self):
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")

    def do_OPTIONS(self):
        self.send_response(204)
        self._cors()
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        path = self.path.split("?")[0]
        if path == "/favicon.ico":
            self.send_response(204)
            self._cors()
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if path == "/stream":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "close")
            self._cors()
            self.end_headers()
            self.close_connection = True
            try:
                for i in range(400):
                    payload = {"text": f"token{i} "}
                    self.wfile.write(f"data: {json.dumps(payload)}\n\n".encode())
                    self.wfile.flush()
                    time.sleep(0.003)
                self.wfile.write(f"data: {json.dumps({'done': True, 'chunks': 400})}\n\n".encode())
                self.wfile.flush()
            except OSError:
                pass
            return
        if path == "/":
            path = "/index.html"
        if path.startswith("/assets/") or path == "/index.html":
            base = WEB_DIR / "dist" if (WEB_DIR / "dist" / "index.html").exists() else WEB_DIR
        else:
            base = WEB_DIR / "dist" if (WEB_DIR / "dist").exists() else WEB_DIR
        rel = path.lstrip("/")
        candidate = (base / rel).resolve()
        if not str(candidate).startswith(str(base.resolve())) or not candidate.is_file():
            body = b"not found"
            self.send_response(404)
            self._cors()
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        ctype = {
            ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css",
            ".wasm": "application/wasm", ".json": "application/json", ".ttf": "font/ttf",
        }.get(candidate.suffix, "application/octet-stream")
        raw = candidate.read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", ctype)
        self._cors()
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_POST(self):
        if self.path.split("?")[0] == "/report":
            length = int(self.headers.get("Content-Length", 0))
            raw = self.rfile.read(length)
            REPORTS_DIR.mkdir(exist_ok=True)
            obj = json.loads(raw)
            host = str(obj.get("host", "unknown")).replace("/", "_")
            (REPORTS_DIR / f"{host}.json").write_text(json.dumps(obj, indent=2))
            body = b'{"ok":true}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self._cors()
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        body = b"not found"
        self.send_response(404)
        self._cors()
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 18765
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    print(f"fixture server on http://127.0.0.1:{port}", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
