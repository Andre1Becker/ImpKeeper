#!/usr/bin/env python3
"""Exercise all four 2e setup modes, enrollment, TLS, revocation, reauth, proxy headers, outbound audit."""
import http.client
import json
import os
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from pathlib import Path

from daemon import Config, StartupRefusal, resolve_transport, start_server, validate_config

HERE = Path(__file__).resolve().parent
OUTBOUND_EVENTS = []


def _audit_hook(event, args):
    if event in ("socket.connect", "socket.getaddrinfo"):
        name = threading.current_thread().name
        if name not in ("MainThread", "sse-reader"):
            OUTBOUND_EVENTS.append({"event": event, "thread": name, "args": str(args)[:120]})


sys.addaudithook(_audit_hook)


def gen_cert(dirpath):
    key = Path(dirpath) / "key.pem"
    cert = Path(dirpath) / "cert.pem"
    subprocess.run([
        "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
        "-keyout", str(key), "-out", str(cert), "-days", "2",
        "-subj", "/CN=localhost",
        "-addext", "subjectAltName=DNS:localhost,IP:127.0.0.1",
    ], check=True, capture_output=True)
    return str(cert), str(key)


def http_call(base_url, method, path, token=None, body=None, cafile=None, headers=None):
    url = urllib.parse.urlparse(base_url)
    if url.scheme == "https":
        ctx = ssl.create_default_context(cafile=cafile)
        conn = http.client.HTTPSConnection(url.hostname, url.port, context=ctx, timeout=3)
    else:
        conn = http.client.HTTPConnection(url.hostname, url.port, timeout=3)
    hdrs = dict(headers or {})
    if token:
        hdrs["Authorization"] = f"Bearer {token}"
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        hdrs["Content-Type"] = "application/json"
    try:
        conn.request(method, path, body=data, headers=hdrs)
        resp = conn.getresponse()
        raw = resp.read()
        try:
            parsed = json.loads(raw)
        except Exception:
            parsed = raw.decode("utf-8", "replace")
        return resp.status, parsed, dict(resp.getheaders())
    finally:
        conn.close()


class UnixHTTPConnection(http.client.HTTPConnection):
    def __init__(self, sock_path, timeout=3):
        super().__init__("localhost", timeout=timeout)
        self.sock_path = sock_path

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.sock_path)


def unix_call(sock_path, method, path, token=None, body=None):
    conn = UnixHTTPConnection(sock_path)
    hdrs = {}
    if token:
        hdrs["Authorization"] = f"Bearer {token}"
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        hdrs["Content-Type"] = "application/json"
    try:
        conn.request(method, path, body=data, headers=hdrs)
        resp = conn.getresponse()
        raw = resp.read()
        try:
            parsed = json.loads(raw)
        except Exception:
            parsed = raw.decode()
        return resp.status, parsed
    finally:
        conn.close()


def enroll(base_url, token, name, cafile=None, unix_path=None):
    body = {"token": token, "device_name": name}
    if unix_path:
        return unix_call(unix_path, "POST", "/enroll", body=body)
    s, obj, _ = http_call(base_url, "POST", "/enroll", body=body, cafile=cafile)
    return s, obj


def open_sse(host, port, token, cafile):
    ctx = ssl.create_default_context(cafile=cafile)
    raw = socket.create_connection((host, port), timeout=2)
    sock = ctx.wrap_socket(raw, server_hostname="localhost")
    req = (
        f"GET /events HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n"
        "Accept: text/event-stream\r\nConnection: close\r\n\r\n"
    )
    sock.sendall(req.encode())
    f = sock.makefile("rb")
    status_line = f.readline().decode()
    assert " 200 " in status_line, status_line
    while True:
        line = f.readline().decode().strip()
        if not line:
            break
    return sock, f


def first_data_line(f):
    while True:
        line = f.readline().decode()
        if not line:
            return None
        if line.startswith("data:"):
            return line.strip()


def run():
    results = []
    with tempfile.TemporaryDirectory(prefix="synapbench-2e-") as td:
        td = Path(td)
        cert, key = gen_cert(td)

        # ---------- Mode validation / refusals ----------
        refusals = {}
        cases = {
            "lan_missing_selection": Config("lan", certfile=cert, keyfile=key),
            "lan_missing_tls": Config("lan", explicit_network_selection=True, certfile=None, keyfile=None),
            "lan_missing_cert_file": Config("lan", explicit_network_selection=True, certfile=str(td / "nope.pem"), keyfile=key),
            "lan_wildcard_bind": Config("lan", explicit_network_selection=True, bind_host="0.0.0.0", certfile=cert, keyfile=key),
            "proxy_without_trusted_proxy": Config("https_reverse_proxy", explicit_network_selection=True, trusted_proxies=set()),
            "proxy_non_loopback_bind": Config("https_reverse_proxy", explicit_network_selection=True, bind_host="192.168.1.10", trusted_proxies={"127.0.0.1"}),
            "local_without_socket": Config("local"),
        }
        for name, cfg in cases.items():
            try:
                validate_config(cfg)
                raise AssertionError(f"{name}: config was accepted")
            except StartupRefusal as exc:
                refusals[name] = exc.code
        # expired certificate refusal using simulated clock (valid cert expired in the future)
        try:
            validate_config(Config("lan", explicit_network_selection=True, certfile=cert, keyfile=key), now_epoch=time.time() + 10 * 365 * 86400)
            raise AssertionError("expired cert was accepted")
        except StartupRefusal as exc:
            refusals["lan_expired_cert"] = exc.code
        results.append({"case": "mode_refusals", "ok": True, "refusals": refusals})
        print("PASS mode_refusals")

        # ---------- Mode 1: local (unix socket only) ----------
        sock_path = str(td / "local" / "synapbench.sock")
        h = start_server(Config("local", unix_path=sock_path), ["ENROLL-OWNER", "ENROLL-MEMBER"])
        try:
            st = os.stat(sock_path)
            assert (st.st_mode & 0o777) == 0o600, oct(st.st_mode)
            s, obj = unix_call(sock_path, "GET", "/healthz")
            assert s == 200 and obj == {"ok": True}
            s, obj = unix_call(sock_path, "GET", "/tasks")
            assert s == 401
            s, _ = unix_call(sock_path, "POST", "/control/stop")
            assert s == 401
            s, obj = unix_call(sock_path, "POST", "/enroll", body={"device_name": "laptop"})
            assert s == 403 and obj["error"] == "enrollment_denied"
            s, obj = unix_call(sock_path, "POST", "/enroll", body={"token": "wrong", "device_name": "laptop"})
            assert s == 403
            s, owner = enroll(None, "ENROLL-OWNER", "laptop", unix_path=sock_path)
            assert s == 200 and owner["role"] == "owner"
            tok = owner["session_token"]
            s, obj = unix_call(sock_path, "GET", "/tasks", token=tok)
            assert s == 200 and obj["project"] == "project-a"
            s, obj = unix_call(sock_path, "POST", "/policy", token=tok, body={"x": 1})
            assert s == 403 and obj["error"] == "reauth_required"
            s, obj = unix_call(sock_path, "POST", "/reauth", token=tok)
            rt = obj["reauth_token"]
            s, obj = unix_call(sock_path, "POST", "/policy", token=tok, body={"x": 1})
            assert s == 403  # reauth header was not sent
            conn = UnixHTTPConnection(sock_path)
            conn.request("POST", "/policy", body=b'{"x":1}', headers={"Authorization": f"Bearer {tok}", "X-Reauth-Token": rt, "Content-Type": "application/json"})
            resp = conn.getresponse(); body = json.loads(resp.read()); conn.close()
            assert resp.status == 200 and body == {"policy": "updated"}, (resp.status, body)
            results.append({"case": "mode_local_unix_socket", "ok": True,
                            "socket_mode": oct(st.st_mode & 0o777), "anonymous_401": True,
                            "enrollment_one_time": True, "reauth_required": True})
            print("PASS mode_local_unix_socket")
        finally:
            h.shutdown()

        # ---------- Mode 2: LAN (explicit selection + TLS) ----------
        h = start_server(Config("lan", bind_host="127.0.0.1", port=0, certfile=cert, keyfile=key,
                                explicit_network_selection=True), ["ENROLL-OWNER", "ENROLL-MEMBER"])
        try:
            app = h.app
            host, port = h.server.server_address[0], h.server.server_address[1]
            # plaintext to TLS port: no HTTP response bytes
            raw = socket.create_connection((host, port), timeout=2)
            raw.sendall(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n")
            raw.settimeout(1.0)
            try:
                leaked = raw.recv(1024)
            except Exception:
                leaked = b""
            raw.close()
            assert b"HTTP/" not in leaked and b"ok" not in leaked, leaked

            s, obj, _ = http_call(h.base_url, "GET", "/healthz", cafile=cert)
            assert s == 200 and obj == {"ok": True}
            s, obj, _ = http_call(h.base_url, "GET", "/tasks", cafile=cert)
            assert s == 401
            s, obj, _ = http_call(h.base_url, "POST", "/enroll", body={"device_name": "no-token"}, cafile=cert)
            assert s == 403
            s, owner = enroll(h.base_url, "ENROLL-OWNER", "laptop", cafile=cert)
            assert s == 200 and owner["role"] == "owner"
            s, member = enroll(h.base_url, "ENROLL-MEMBER", "phone", cafile=cert)
            assert s == 200 and member["role"] == "member"
            # used enrollment token refused
            s, obj, _ = http_call(h.base_url, "POST", "/enroll", body={"token": "ENROLL-MEMBER", "device_name": "x"}, cafile=cert)
            assert s == 403
            owner_tok, member_tok = owner["session_token"], member["session_token"]
            s, obj, _ = http_call(h.base_url, "GET", "/tasks", token=owner_tok, cafile=cert)
            assert s == 200
            # member cannot administer revoke
            s, obj, _ = http_call(h.base_url, "POST", "/admin/revoke", token=member_tok, body={"device_id": owner["device_id"]}, cafile=cert)
            assert s == 403

            # SSE stream for member, then revoke -> closes promptly; new request 401
            sock, f = open_sse(host, port, member_tok, cert)
            first = first_data_line(f)
            assert first and first.startswith("data:"), first
            closed = threading.Event()

            def reader():
                try:
                    while True:
                        line = f.readline()
                        if not line:
                            break
                finally:
                    closed.set()

            t = threading.Thread(target=reader, name="sse-reader", daemon=True)
            t.start()
            s, obj, _ = http_call(h.base_url, "POST", "/admin/revoke", token=owner_tok,
                                  body={"device_id": member["device_id"]}, cafile=cert)
            assert s == 200 and obj["revoked"] == member["device_id"]
            assert closed.wait(2.5), "SSE stream stayed open after revocation"
            sock.close()
            s, obj, _ = http_call(h.base_url, "GET", "/tasks", token=member_tok, cafile=cert)
            assert s == 401
            s, obj, _ = http_call(h.base_url, "GET", "/tasks", token=owner_tok, cafile=cert)
            assert s == 200

            # Fake clock expiry: advance past session expiry, owner session rejected.
            app.clock += 5000
            s, obj, _ = http_call(h.base_url, "GET", "/tasks", token=owner_tok, cafile=cert)
            assert s == 401
            results.append({"case": "mode_lan_tls_auth_revocation_expiry", "ok": True,
                            "plaintext_no_http_bytes": True, "anonymous_401": True,
                            "revocation_closes_sse": True, "expiry_401": True,
                            "member_admin_denied": True})
            print("PASS mode_lan_tls_auth_revocation_expiry")
        finally:
            h.shutdown()

        # ---------- Mode 3: private network (explicit selection + TLS) ----------
        h = start_server(Config("private_network", bind_host="127.0.0.1", port=0, certfile=cert,
                                keyfile=key, explicit_network_selection=True), ["ENROLL-OWNER"])
        try:
            s, obj, _ = http_call(h.base_url, "GET", "/healthz", cafile=cert)
            assert s == 200
            s, obj, _ = http_call(h.base_url, "GET", "/tasks", cafile=cert)
            assert s == 401
            s, owner = enroll(h.base_url, "ENROLL-OWNER", "laptop", cafile=cert)
            assert s == 200 and owner["role"] == "owner"
            s, obj, _ = http_call(h.base_url, "GET", "/tasks", token=owner["session_token"], cafile=cert)
            assert s == 200
            results.append({"case": "mode_private_network_tls_auth", "ok": True})
            print("PASS mode_private_network_tls_auth")
        finally:
            h.shutdown()

        # ---------- Mode 4: HTTPS reverse proxy ----------
        h = start_server(Config("https_reverse_proxy", bind_host="127.0.0.1", port=0,
                                explicit_network_selection=True,
                                trusted_proxies={"127.0.0.1"}, allowed_hosts={"bench.local"}),
                         ["ENROLL-OWNER"])
        try:
            s, obj, _ = http_call(h.base_url, "GET", "/healthz")
            assert s == 200
            s, obj, _ = http_call(h.base_url, "GET", "/tasks")
            assert s == 401
            s, owner = enroll(h.base_url, "ENROLL-OWNER", "laptop")
            assert s == 200
            # trusted proxy + allowed host + forwarded proto https -> remote
            s, obj, _ = http_call(h.base_url, "GET", "/transport-info", token=owner["session_token"],
                                  headers={"Host": "bench.local", "X-Forwarded-Proto": "https"})
            assert s == 200 and obj == {"trusted_proxy": True, "remote": True, "scheme": "https"}, obj
            # untrusted source spoofs the same headers -> headers ignored, not remote
            spoof = resolve_transport("10.0.0.9", {"Host": "bench.local", "X-Forwarded-Proto": "https"},
                                      "https_reverse_proxy", {"127.0.0.1"}, {"bench.local"})
            assert spoof == {"trusted_proxy": False, "remote": False, "scheme": "http"}, spoof
            # trusted proxy but non-allowlisted host -> headers ignored
            bad_host = resolve_transport("127.0.0.1", {"Host": "evil.example", "X-Forwarded-Proto": "https"},
                                         "https_reverse_proxy", {"127.0.0.1"}, {"bench.local"})
            assert bad_host["remote"] is False and bad_host["trusted_proxy"] is False, bad_host
            results.append({"case": "mode_https_reverse_proxy_header_trust", "ok": True,
                            "trusted_https_remote": True, "spoof_remote_false": True,
                            "non_allowlisted_host_ignored": True})
            print("PASS mode_https_reverse_proxy_header_trust")
        finally:
            h.shutdown()

        # ---------- Outbound traffic audit ----------
        assert OUTBOUND_EVENTS == [], OUTBOUND_EVENTS
        results.append({"case": "outbound_traffic_zero", "ok": True, "outbound_events": 0})
        print("PASS outbound_traffic_zero")

        results.append({"case": "deferred_real_second_device", "ok": True,
                        "note": "loopback/TLS fixture only; real second-device verification deferred to MVP"})

    out = HERE / "observed-results.json"
    out.write_text(json.dumps(results, indent=2))
    print(f"\nAll {len(results)} checks passed. Results written to {out}")


if __name__ == "__main__":
    run()
