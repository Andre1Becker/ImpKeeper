#!/usr/bin/env python3
"""Start a disposable B5 phone revocation lab (no external provider)."""

import argparse
import ipaddress
import json
from pathlib import Path
import runpy
import shutil
import signal
import ssl
import subprocess
import tempfile
import threading
import time
from urllib.request import build_opener, HTTPSHandler, ProxyHandler


REPO = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", required=True, type=ipaddress.IPv4Address)
    parser.add_argument("--port", type=int, default=8443)
    parser.add_argument("--bin", type=Path, default=REPO / "target/debug/impkeeper")
    parser.add_argument("--ui", type=Path, default=REPO / "ui/dist/web")
    parser.add_argument("--run-root", type=Path, default=Path.home() / ".cache/impkeeper/b5-phone")
    args = parser.parse_args()
    allowed = ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "127.0.0.0/8")
    if not any(args.host in ipaddress.ip_network(net) for net in allowed) or not 1 <= args.port <= 65535:
        parser.error("use a private LAN or loopback IPv4 address and a valid port")
    binary = args.bin.resolve()
    worker = binary.with_name("impkeeper-report-worker")
    if not binary.is_file() or not worker.is_file() or not (args.ui / "index.html").is_file():
        parser.error("build impkeeper, impkeeper-report-worker and the web bundle first")

    args.run_root.mkdir(parents=True, mode=0o700, exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix="b5-", dir=args.run_root)).resolve()
    cert, key, token, stop = (run / name for name in ("cert.pem", "key.pem", "enroll.token", "service.stop"))
    print(f"Run directory: {run}", flush=True)
    fixture_module = runpy.run_path(str(REPO / "fixtures/mvp/fixture-provider.py"))
    service = fixture = None
    fixture_thread = None
    bind_address = f"{args.host}:{args.port}"
    # Browsers omit the default HTTPS port when serializing an Origin.
    origin = f"https://{args.host}" if args.port == 443 else f"https://{bind_address}"
    interrupted = 0

    def request_shutdown(signum, _frame):
        nonlocal interrupted
        interrupted = signum

    for signum in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(signum, request_shutdown)
    try:
        shutil.copytree(REPO / "fixtures/mvp/project-a", run / "project-a")
        info = json.loads(subprocess.check_output([binary, "certificate", "generate", "--cert-file", cert,
                                                    "--key-file", key, "--san", str(args.host), "--days", "1"]))
        subprocess.run([binary, "enrollment", "issue", "--token-file", token], check=True, stdout=subprocess.DEVNULL)
        fixture = fixture_module["FixtureProvider"](("127.0.0.1", 0), "approval-then-citation")
        fixture_thread = threading.Thread(target=fixture.serve_forever, daemon=True)
        fixture_thread.start()
        fixture_port = fixture.server_address[1]
        with (run / "serve.log").open("w") as log:
            service = subprocess.Popen([
                binary, "serve", "--db", run / "service.sqlite", "--project", "project-a",
                "--project-root", run / "project-a", "--report", "reports/test-report.json",
                "--base-url", f"http://127.0.0.1:{fixture_port}", "--model", "fixture-model", "--model-version", "1",
                "--worker", worker, "--owner", "b5-phone", "--poll-millis", "500", "--max-ticks", "1800",
                "--ask-read", "--stop-file", stop, "--api-addr", bind_address,
                "--api-allowed-origin", origin, "--api-audit-db", run / "audit.db", "--api-tls-cert", cert,
                "--api-tls-key", key, "--api-enrollment-token-file", token,
                "--api-enrollment-token-store", run / "enroll-store.sqlite", "--api-ui-dir", args.ui.resolve(), "--api-write",
            ], stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        opener = build_opener(ProxyHandler({}), HTTPSHandler(context=ssl.create_default_context(cafile=str(cert))))
        url = f"{origin}/?live=1&project=project-a"
        deadline = time.monotonic() + 15
        while not interrupted and time.monotonic() < deadline and service.poll() is None:
            try:
                with opener.open(url, timeout=1) as response:
                    if response.status == 200 and service.poll() is None:
                        break
            except OSError:
                time.sleep(0.1)
        else:
            if interrupted:
                return 128 + interrupted
            raise SystemExit(f"Service not ready; inspect {run / 'serve.log'} locally.")
        print(f"Open on the owner computer: {url}\nCertificate: {cert}\n"
              f"Certificate SHA-256: {info['sha256_fingerprint']}\n"
              f"Bootstrap token (owner terminal only): {binary} enrollment show --token-file {token}\n"
              "Use Devices > Pair a phone for the phone. Leave the test task waiting for approval.\n"
              "Stop with Ctrl+C. The lab also stops after about 15 minutes.", flush=True)
        while not interrupted:
            try:
                return service.wait(timeout=0.25)
            except subprocess.TimeoutExpired:
                pass
        return 128 + interrupted
    except KeyboardInterrupt:
        return 0
    finally:
        if service is not None and service.poll() is None:
            stop.touch()
            try:
                service.wait(timeout=5)
            except subprocess.TimeoutExpired:
                service.kill()
                service.wait()
        if fixture is not None:
            if fixture_thread is not None and fixture_thread.is_alive():
                fixture.shutdown()
                fixture_thread.join()
            fixture.server_close()
        token.unlink(missing_ok=True)
        key.unlink(missing_ok=True)
        print(f"Lab stopped; bootstrap token and TLS private key removed. Local evidence: {run}", flush=True)


if __name__ == "__main__":
    raise SystemExit(main())
