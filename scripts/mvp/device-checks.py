#!/usr/bin/env python3
"""Owner-run device checks: certificate change, phone revocation, worker re-pairing.

Needs a phone and a second Linux machine on the same network. No provider call,
no cost: the service gets no task and its provider address is unused. Every run
uses a new disposable directory; existing installations are not touched.
"""

import argparse
import ipaddress
import json
import os
from pathlib import Path
import shutil
import signal
import sqlite3
import ssl
import subprocess
import sys
import tempfile
import time
from contextlib import closing
from urllib.request import HTTPSHandler, ProxyHandler, build_opener

REPO = Path(__file__).resolve().parents[2]
WAIT_SECONDS = 600


class Stop(Exception):
    """A step failed and the later steps depend on it."""


class Lab:
    def __init__(self, args):
        self.binary = args.bin.resolve()
        self.ui = args.ui.resolve()
        self.address = f"{args.host}:{args.port}"
        self.origin = f"https://{args.host}" if args.port == 443 else f"https://{self.address}"
        self.host = str(args.host)
        args.run_root.mkdir(parents=True, mode=0o700, exist_ok=True)
        self.run = Path(tempfile.mkdtemp(prefix="devices-", dir=args.run_root)).resolve()
        self.cert, self.key = self.run / "cert.pem", self.run / "key.pem"
        self.db, self.audit = self.run / "service.sqlite", self.run / "audit.db"
        self.sessions = Path(f"{self.db}.sessions")
        self.token, self.stop_file = self.run / "enroll.token", self.run / "service.stop"
        self.service = None
        self.results = []

    def say(self, text=""):
        print(text, flush=True)

    def check(self, ok, name, source):
        self.results.append({"ok": bool(ok), "check": name, "source": source})
        self.say(f"  {'ok  ' if ok else 'FAIL'} {name} [{source}]")
        return ok

    def require(self, ok, name, source="data"):
        if not self.check(ok, name, source):
            raise Stop

    def ask(self, question):
        while True:
            answer = input(f"  {question} [y/n] ").strip().lower()
            if answer in ("y", "yes", "j", "ja"):
                return True
            if answer in ("n", "no", "nein"):
                return False

    def cli(self, *args):
        done = subprocess.run([self.binary, *map(str, args)], capture_output=True, text=True, timeout=60)
        if done.returncode:
            self.say(done.stderr.strip()[:500])
            self.require(False, f"impkeeper {args[0]} {args[1]}")
        return done.stdout

    def paired(self):
        return json.loads(self.cli("enrollment", "devices", "--session-store", self.sessions))

    def worker(self, worker_id):
        return next(w for w in self.paired()["workers"] if w["worker_id"] == worker_id)

    def wait_for(self, probe, name):
        self.say("  Waiting (up to 10 minutes) ...")
        deadline = time.monotonic() + WAIT_SECONDS
        while time.monotonic() < deadline:
            found = probe()
            if found:
                self.check(True, name, "data")
                return found
            if self.service.poll() is not None:
                self.require(False, "service is still running")
            time.sleep(1)
        self.require(False, name)

    def certificate(self, cert, key):
        out = self.cli("certificate", "generate", "--cert-file", cert, "--key-file", key,
                       "--san", self.host, "--days", "1")
        return json.loads(out)["sha256_fingerprint"]

    def prepare(self):
        shutil.copytree(REPO / "fixtures/mvp/project-a", self.run / "project-a")
        # Setup activation is required; its token file must differ from the service's.
        done = subprocess.run(
            ["bash", REPO / "scripts/mvp/setup-bootstrap.sh", "--bin", self.binary, "--db", self.db,
             "--audit-db", self.run / "setup-audit.db", "--token-file", self.run / "owner.token",
             "--vault-file", self.run / "vault.bin", "--passphrase-file", self.run / "vault.pass",
             "--create-passphrase", "--project", "project-a", "--project-root", self.run / "project-a"],
            capture_output=True, text=True, timeout=120)
        if done.returncode:
            self.say(done.stderr.strip()[:500])
        self.require(done.returncode == 0, "disposable installation is set up")
        self.cli("enrollment", "issue", "--token-file", self.token)

    def start(self):
        self.stop_file.unlink(missing_ok=True)
        with (self.run / "serve.log").open("a") as log:
            self.service = subprocess.Popen(
                [self.binary, "serve", "--db", self.db, "--project", "project-a",
                 "--project-root", self.run / "project-a", "--report", "reports/test-report.json",
                 "--base-url", "http://127.0.0.1:9", "--model", "fixture-model", "--model-version", "1",
                 "--poll-millis", "1000", "--stop-file", self.stop_file, "--api-addr", self.address,
                 "--api-allowed-origin", self.origin, "--api-audit-db", self.audit,
                 "--api-tls-cert", self.cert, "--api-tls-key", self.key,
                 "--api-enrollment-token-file", self.token,
                 "--api-enrollment-token-store", self.run / "enroll-store.sqlite",
                 "--api-ui-dir", self.ui, "--api-write"],
                stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        # Trusting only the current certificate also proves which one is served.
        context = ssl.create_default_context(cafile=str(self.cert))
        opener = build_opener(ProxyHandler({}), HTTPSHandler(context=context))
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline and self.service.poll() is None:
            try:
                with opener.open(f"{self.origin}/", timeout=2) as response:
                    if response.status == 200:
                        return
            except OSError:
                time.sleep(0.2)
        self.require(False, f"service is ready (see {self.run / 'serve.log'})")

    def halt(self):
        if self.service is None:
            return
        if self.service.poll() is None:
            self.stop_file.touch()
            try:
                self.service.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.service.kill()
                self.service.wait()
        self.service = None

    def refusals(self):
        with closing(sqlite3.connect(self.audit, timeout=5)) as conn:
            return conn.execute("select count(*) from audit_log where action = 'auth_failure' "
                                "and detail_json like '%session_revoked_or_expired%'").fetchone()[0]

    def pair_phone(self):
        known = {d["session_id"] for d in self.paired()["devices"]}
        subprocess.run([self.binary, "pair", "qr", "--token-store", self.run / "enroll-store.sqlite",
                        "--url", self.origin, "--project", "project-a", "--audit-db", self.audit], check=True)
        self.say("  Scan the code with the phone. Accept the certificate warning only for this address.")
        return self.wait_for(
            lambda: next((d["session_id"] for d in self.paired()["devices"]
                          if d["session_id"] not in known), None), "phone is paired")

    def pair_worker(self, state):
        known = {w["worker_id"] for w in self.paired()["workers"]}
        subprocess.run([self.binary, "pair", "code", "--session-store", self.sessions,
                        "--tls-cert", self.cert, "--audit-db", self.audit], check=True)
        self.say("  On the second machine (compare the fingerprint, type yes, then the code):")
        self.say(f"    ~/impkeeper-check worker pair --url {self.origin} --name second-machine "
                 f"--type agent --state ~/{state}")
        worker = self.wait_for(
            lambda: next((w["worker_id"] for w in self.paired()["workers"]
                          if w["worker_id"] not in known), None), "worker asked to pair")
        self.require(self.ask(f"Does the second machine print 'Paired as {worker}'?"),
                     "worker id matches", "owner")
        self.cli("pair", "confirm", "--session-store", self.sessions, "--worker", worker,
                 "--audit-db", self.audit)
        self.say("  On the second machine:")
        self.say(f"    ~/impkeeper-check worker status --state ~/{state} --status idle")
        self.wait_for(lambda: self.worker(worker)["last_status"] == "idle", "worker status arrived")
        return worker

    def worker_refused(self, worker, state, name):
        before = self.worker(worker)
        self.say("  On the second machine; this must now FAIL:")
        self.say(f"    ~/impkeeper-check worker status --state ~/{state} --status busy")
        refused = self.ask("Did it end with an error?")
        after = self.worker(worker)
        unchanged = all(before[k] == after[k] for k in ("last_status", "last_seen_at"))
        self.check(refused and unchanged, name, "owner + data")

    def steps(self):
        self.say("\n[0/5] Preparation")
        self.prepare()
        self.say(f"  Certificate SHA-256: {self.certificate(self.cert, self.key)}")
        self.start()
        copy = self.run / "impkeeper-check"
        shutil.copy2(self.binary, copy)
        if shutil.which("strip"):
            subprocess.run(["strip", copy], check=False)
        self.say("  Copy the program to the second machine (replace USER@SECOND-MACHINE):")
        self.say(f"    scp {copy} USER@SECOND-MACHINE:impkeeper-check")
        input("  Press Enter when it is there. ")

        self.say("\n[1/5] Pair the phone")
        phone = self.pair_phone()
        self.require(self.ask("Does the phone show the connected live view?"), "phone is connected", "owner")

        suffix = self.run.name.removeprefix("devices-")
        old_state, new_state = f"impkeeper-{suffix}-1.json", f"impkeeper-{suffix}-2.json"
        self.say("\n[2/5] Pair the worker")
        old_worker = self.pair_worker(old_state)

        self.say("\n[3/5] Change the certificate")
        next_cert, next_key = self.run / "cert.next.pem", self.run / "key.next.pem"
        fingerprint = self.certificate(next_cert, next_key)
        self.halt()
        os.replace(next_cert, self.cert)
        os.replace(next_key, self.key)
        self.start()
        self.check(True, "service presents the new certificate", "data")
        self.say(f"  New certificate SHA-256: {fingerprint}")
        self.say("  Reload the page on the phone. Accept the new certificate if asked; do not scan again.")
        connected = self.ask("Is the phone connected again without pairing?")
        devices = self.paired()["devices"]
        kept = len(devices) == 1 and devices[0]["session_id"] == phone and not devices[0]["revoked"]
        self.check(connected and kept, "phone stays paired after the certificate change", "owner + data")
        self.worker_refused(old_worker, old_state, "worker refuses the changed certificate")

        self.say("\n[4/5] Pair the worker again")
        new_worker = self.pair_worker(new_state)
        self.cli("enrollment", "revoke", "--session-store", self.sessions, "--session", old_worker,
                 "--audit-db", self.audit)
        states = {w["worker_id"]: w["state"] for w in self.paired()["workers"]}
        self.check(states.get(new_worker) == "confirmed" and states.get(old_worker) != "confirmed",
                   "only the new worker entry is valid", "data")

        self.say("\n[5/5] Revoke the phone")
        before = self.refusals()
        self.cli("enrollment", "revoke", "--session-store", self.sessions, "--session", phone,
                 "--audit-db", self.audit)
        self.say("  The phone is revoked. Reload the page on the phone.")
        self.wait_for(lambda: self.refusals() > before, "service refused the revoked phone")
        self.check(self.ask("Has the phone lost access (no project data, asks to pair)?"),
                   "phone shows no access", "owner")
        self.say(f"\n  Clean up the second machine: rm ~/impkeeper-check ~/{old_state} ~/{new_state}")

    def finish(self, complete):
        self.halt()
        for name in ("enroll.token", "owner.token", "vault.pass", "vault.bin", "key.pem",
                     "key.next.pem", "impkeeper-check"):
            (self.run / name).unlink(missing_ok=True)
        passed = complete and all(r["ok"] for r in self.results)
        result = {"result": "PASS" if passed else "FAIL", "complete": complete, "checks": self.results}
        (self.run / "result.json").write_text(json.dumps(result, indent=2) + "\n")
        self.say(f"\nRESULT: {result['result']}{'' if complete else ' (stopped early)'}")
        self.say(f"Details: {self.run / 'result.json'}")
        return 0 if passed else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--host", required=True, type=ipaddress.IPv4Address, help="LAN address of this computer")
    parser.add_argument("--port", type=int, default=8443)
    parser.add_argument("--bin", type=Path, default=REPO / "target/debug/impkeeper")
    parser.add_argument("--ui", type=Path, default=REPO / "ui/dist/web")
    parser.add_argument("--run-root", type=Path, default=Path.home() / ".cache/impkeeper/device-checks")
    args = parser.parse_args()
    if not args.host.is_private or args.host.is_unspecified or not 1 <= args.port <= 65535:
        parser.error("use a private LAN IPv4 address and a valid port")
    if not args.bin.is_file() or not (args.ui / "index.html").is_file():
        parser.error("build impkeeper and the web bundle first")

    def interrupt(_signum, _frame):
        raise KeyboardInterrupt

    for signum in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(signum, interrupt)
    os.umask(0o077)
    lab = Lab(args)
    complete = False
    try:
        lab.steps()
        complete = True
    except Stop:
        pass
    except (KeyboardInterrupt, EOFError):
        lab.say("\nInterrupted.")
    except (OSError, subprocess.SubprocessError, sqlite3.Error, ValueError) as error:
        lab.check(False, f"script error: {type(error).__name__}: {str(error)[:200]}", "data")
    finally:
        code = lab.finish(complete)
    return code


if __name__ == "__main__":
    sys.exit(main())
