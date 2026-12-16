#!/usr/bin/env python3
"""2e deployment and privacy fixture daemon. Synthetic, loopback/unix-socket only."""
import json
import os
import socket
import socketserver
import ssl
import threading
import time
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class StartupRefusal(Exception):
    def __init__(self, code):
        super().__init__(code)
        self.code = code


@dataclass
class Config:
    mode: str  # local | lan | private_network | https_reverse_proxy
    unix_path: str | None = None
    bind_host: str = "127.0.0.1"
    port: int = 0
    certfile: str | None = None
    keyfile: str | None = None
    explicit_network_selection: bool = False
    trusted_proxies: set = field(default_factory=set)
    allowed_hosts: set = field(default_factory=set)


def validate_config(cfg: Config, now_epoch=None):
    if cfg.mode not in ("local", "lan", "private_network", "https_reverse_proxy"):
        raise StartupRefusal("unknown_mode")
    if cfg.mode == "local":
        if not cfg.unix_path:
            raise StartupRefusal("local_socket_required")
        return
    if not cfg.explicit_network_selection:
        raise StartupRefusal("network_mode_not_selected")
    if cfg.bind_host in ("", "0.0.0.0", "::", "*"):
        raise StartupRefusal("wildcard_bind_refused")
    if cfg.mode == "https_reverse_proxy":
        if not cfg.trusted_proxies:
            raise StartupRefusal("trusted_proxy_required")
        if cfg.bind_host not in ("127.0.0.1", "::1", "localhost"):
            raise StartupRefusal("proxy_bind_must_be_loopback")
        return
    # lan / private_network require TLS
    if not cfg.certfile or not cfg.keyfile:
        raise StartupRefusal("tls_required")
    if not Path(cfg.certfile).is_file() or not Path(cfg.keyfile).is_file():
        raise StartupRefusal("tls_required")
    try:
        decoded = ssl._ssl._test_decode_cert(cfg.certfile)
        not_after = ssl.cert_time_to_seconds(decoded["notAfter"])
    except Exception:
        raise StartupRefusal("tls_invalid") from None
    now = time.time() if now_epoch is None else now_epoch
    if now > not_after:
        raise StartupRefusal("tls_cert_expired")


def resolve_transport(peer_ip, headers, mode, trusted_proxies, allowed_hosts):
    """Decide effective scheme/remote status. Untrusted forwarded headers are ignored."""
    h = {k.lower(): v for k, v in headers.items()}
    if mode != "https_reverse_proxy":
        scheme = "https" if mode in ("lan", "private_network") else "http"
        return {"trusted_proxy": False, "remote": mode in ("lan", "private_network"), "scheme": scheme}
    trusted = peer_ip in trusted_proxies
    host = h.get("host", "")
    if trusted and host in allowed_hosts and h.get("x-forwarded-proto") in ("http", "https"):
        scheme = h["x-forwarded-proto"]
        return {"trusted_proxy": True, "remote": scheme == "https", "scheme": scheme}
    return {"trusted_proxy": False, "remote": False, "scheme": "http"}


def _json(status, obj, extra=None):
    headers = {"Content-Type": "application/json"}
    headers.update(extra or {})
    return status, headers, json.dumps(obj).encode()


class App:
    def __init__(self, cfg, enrollment_tokens):
        self.cfg = cfg
        self.enrollment_tokens = set(enrollment_tokens)
        self.clock = 1000
        self.devices = {}  # session_token -> dict
        self.reauth = {}   # token -> dict
        self.event_counter = 0

    def now(self):
        return self.clock

    def _auth(self, headers):
        h = {k.lower(): v for k, v in headers.items()}
        auth = h.get("authorization", "")
        token = auth[7:].strip() if auth.lower().startswith("bearer ") else ""
        dev = self.devices.get(token)
        if dev is None or dev["revoked"] or dev["expires_at"] <= self.now():
            return None, None
        return token, dev

    def session_valid(self, token):
        dev = self.devices.get(token)
        return dev is not None and not dev["revoked"] and dev["expires_at"] > self.now()

    def handle(self, method, path, headers, body, peer_ip="127.0.0.1"):
        h = {k.lower(): v for k, v in headers.items()}
        if method == "GET" and path == "/healthz":
            return _json(200, {"ok": True})
        if method == "POST" and path == "/enroll":
            return self._enroll(body)
        token, dev = self._auth(h)
        if dev is None:
            return _json(401, {"error": "unauthorized"})
        if method == "GET" and path == "/tasks":
            return _json(200, {"project": "project-a", "tasks": [{"id": "task-1", "status": "running"}]})
        if method == "POST" and path == "/reauth":
            rt = f"reauth-{len(self.reauth)+1}-{os.urandom(4).hex()}"
            self.reauth[rt] = {"device_id": dev["device_id"], "expires_at": self.now() + 60}
            return _json(200, {"reauth_token": rt})
        if method == "POST" and path == "/policy":
            r = h.get("x-reauth-token", "")
            rec = self.reauth.get(r)
            if rec is None or rec["device_id"] != dev["device_id"] or rec["expires_at"] <= self.now():
                return _json(403, {"error": "reauth_required"})
            return _json(200, {"policy": "updated"})
        if method == "POST" and path == "/admin/revoke":
            if dev["role"] != "owner":
                return _json(403, {"error": "owner_required"})
            try:
                target = json.loads(body or b"{}").get("device_id")
            except Exception:
                return _json(400, {"error": "bad_request"})
            found = False
            for session, d in self.devices.items():
                if d["device_id"] == target:
                    d["revoked"] = True
                    found = True
            for rt, rec in self.reauth.items():
                if rec["device_id"] == target:
                    rec["expires_at"] = 0
            return _json(200, {"revoked": target}) if found else _json(404, {"error": "not_found"})
        if method == "GET" and path == "/transport-info":
            info = resolve_transport(peer_ip, h, self.cfg.mode, self.cfg.trusted_proxies, self.cfg.allowed_hosts)
            return _json(200, info)
        return _json(404, {"error": "not_found"})

    def _enroll(self, body):
        try:
            obj = json.loads(body or b"{}")
        except Exception:
            return _json(400, {"error": "bad_request"})
        tok = obj.get("token")
        if not tok or tok not in self.enrollment_tokens:
            return _json(403, {"error": "enrollment_denied"})
        self.enrollment_tokens.remove(tok)
        device_id = f"device-{len(self.devices)+1}"
        role = "owner" if not any(d["role"] == "owner" for d in self.devices.values()) else "member"
        session = f"sess-{os.urandom(8).hex()}"
        self.devices[session] = {
            "device_id": device_id, "role": role, "revoked": False,
            "expires_at": self.now() + 3600, "name": obj.get("device_name", ""),
        }
        return _json(200, {"device_id": device_id, "role": role, "session_token": session})


class TCPHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format, *args):
        return

    def _dispatch(self, method):
        length = int(self.headers.get("Content-Length", 0))
        body = self.rfile.read(length) if length else b""
        app = self.server.app
        peer = self.client_address[0]
        headers = {k: v for k, v in self.headers.items()}
        if method == "GET" and self.path == "/events":
            token, dev = app._auth(headers)
            if dev is None:
                status, hdrs, raw = _json(401, {"error": "unauthorized"})
                self.send_response(status)
                for k, v in hdrs.items():
                    self.send_header(k, v)
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)
                return
            self.close_connection = True
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "close")
            self.end_headers()
            for _ in range(100):
                if not app.session_valid(token):
                    break
                app.event_counter += 1
                try:
                    self.wfile.write(f"id: {app.event_counter}\ndata: {json.dumps({'seq': app.event_counter, 'task': 'task-1'})}\n\n".encode())
                    self.wfile.flush()
                except OSError:
                    break
                time.sleep(0.1)
            return
        status, hdrs, raw = app.handle(method, self.path, headers, body, peer)
        self.send_response(status)
        for k, v in hdrs.items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        self._dispatch("GET")

    def do_POST(self):
        self._dispatch("POST")


class UnixHandler(socketserver.BaseRequestHandler):
    def handle(self):
        f = self.request.makefile("rwb")
        request_line = f.readline().decode("latin1").strip()
        if not request_line:
            return
        method, path, _ = request_line.split(" ", 2)
        headers = {}
        while True:
            line = f.readline().decode("latin1").strip()
            if not line:
                break
            k, _, v = line.partition(":")
            headers[k.strip()] = v.strip()
        length = int(headers.get("Content-Length", "0") or 0)
        body = f.read(length) if length else b""
        status, hdrs, raw = self.server.app.handle(method, path, headers, body, peer_ip="unix")
        reason = {200: "OK", 400: "Bad Request", 401: "Unauthorized", 403: "Forbidden", 404: "Not Found"}.get(status, "OK")
        out = f"HTTP/1.1 {status} {reason}\r\n".encode()
        for k, v in hdrs.items():
            out += f"{k}: {v}\r\n".encode()
        out += f"Content-Length: {len(raw)}\r\nConnection: close\r\n\r\n".encode() + raw
        f.write(out)
        f.flush()


class ServerHandle:
    def __init__(self, cfg, app, server, thread, base_url, unix_path=None):
        self.cfg = cfg
        self.app = app
        self.server = server
        self.thread = thread
        self.base_url = base_url
        self.unix_path = unix_path

    def shutdown(self):
        self.server.shutdown()
        self.server.server_close()
        if self.unix_path:
            try:
                os.unlink(self.unix_path)
            except FileNotFoundError:
                pass


def start_server(cfg: Config, enrollment_tokens, now_epoch=None):
    validate_config(cfg, now_epoch)
    app = App(cfg, enrollment_tokens)
    if cfg.mode == "local":
        path = Path(cfg.unix_path)
        path.parent.mkdir(parents=True, exist_ok=True)
        if path.exists():
            path.unlink()
        server = socketserver.ThreadingUnixStreamServer(str(path), UnixHandler)
        server.app = app
        os.chmod(path, 0o600)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        return ServerHandle(cfg, app, server, thread, None, unix_path=str(path))

    server = ThreadingHTTPServer((cfg.bind_host, cfg.port), TCPHandler)
    server.daemon_threads = True
    server.app = app
    if cfg.mode in ("lan", "private_network"):
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(certfile=cfg.certfile, keyfile=cfg.keyfile)
        server.socket = ctx.wrap_socket(server.socket, server_side=True)
        scheme = "https"
    else:
        scheme = "http"
    host = cfg.bind_host
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return ServerHandle(cfg, app, server, thread, f"{scheme}://{host}:{port}")
