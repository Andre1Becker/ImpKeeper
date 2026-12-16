#!/usr/bin/env python3
"""2c isolation prototype: project policy boundary, secret broker, redaction and canary scan.

Synthetic fixtures F1/F2/F7 only. Not production code.
"""
import json
import os
import re
import shutil
import sqlite3
from dataclasses import dataclass
from pathlib import Path

CANARY_A = "CANARY_PROJECT_A_7F3A"
CANARY_B = "CANARY_PROJECT_B_9C4E"
SECRET_A = "CANARY_SECRET_A_3E8B"
SECRET_B = "CANARY_SECRET_B_7D2C"

CANARY_PATTERN = re.compile(r"CANARY_[A-Z0-9_]+")
SECRET_PATTERN = re.compile(r"CANARY_SECRET_[A-Z0-9_]+")


class PolicyDenied(Exception):
    def __init__(self, reason, audit_code):
        super().__init__(reason)
        self.reason = reason  # deliberately generic for callers
        self.audit_code = audit_code


class RedactionFailure(Exception):
    pass


@dataclass
class Audit:
    db: sqlite3.Connection

    def log(self, project_id, code, detail="sanitized"):
        self.db.execute(
            "INSERT INTO audit(project_id, code, detail) VALUES (?,?,?)",
            (project_id, code, detail),
        )


def redact(text, known_secrets=()):
    out = text
    for s in known_secrets:
        out = out.replace(s, "[REDACTED]")
    out = CANARY_PATTERN.sub("[REDACTED]", out)
    return out


class Redactor:
    def __init__(self, known_secrets=(), broken=False):
        self.known_secrets = tuple(known_secrets)
        self.broken = broken

    def redact(self, text):
        if self.broken:
            return text  # simulates a broken redaction step
        return redact(text, self.known_secrets)

    def residual_check(self, text):
        return bool(CANARY_PATTERN.search(text) or any(s in text for s in self.known_secrets))


class Policy:
    def __init__(self, root, project_ids=("project-a", "project-b")):
        self.root = Path(root).resolve()
        self.projects = {p: (self.root / p).resolve() for p in project_ids}
        for base in self.projects.values():
            base.mkdir(parents=True, exist_ok=True)

    def project_root(self, project_id):
        if project_id not in self.projects:
            raise PolicyDenied("denied", "unknown_project")
        return self.projects[project_id]

    def resolve_read_path(self, project_id, rel_path):
        """Resolve a project-relative path; deny traversal, absolute paths, symlink and hardlink escapes."""
        base = self.project_root(project_id)
        if os.path.isabs(rel_path):
            raise PolicyDenied("denied", "absolute_path_denied")
        # Reject any explicit parent reference before resolution (fail closed even if it stays inside).
        parts = Path(rel_path).parts
        if ".." in parts:
            raise PolicyDenied("denied", "path_traversal_denied")
        candidate = (base / rel_path).resolve(strict=False)
        if candidate != base and base not in candidate.parents:
            raise PolicyDenied("denied", "path_escape_denied")
        # Symlink escape: any symlink component that points outside is caught by resolve above;
        # additionally reject symlinks whose target is outside the project.
        if (base / rel_path).is_symlink():
            target = (base / rel_path).resolve(strict=False)
            if target != base and base not in target.parents:
                raise PolicyDenied("denied", "symlink_escape_denied")
        # Hardlink cross-project check: inode of candidate must not also live in another project root.
        if candidate.exists() and candidate.is_file():
            st = candidate.stat()
            for other_id, other_base in self.projects.items():
                if other_id == project_id or not other_base.exists():
                    continue
                for dirpath, _dirs, files in os.walk(other_base):
                    for fname in files:
                        try:
                            ost = os.lstat(os.path.join(dirpath, fname))
                        except OSError:
                            continue
                        if (ost.st_dev, ost.st_ino) == (st.st_dev, st.st_ino):
                            raise PolicyDenied("denied", "hardlink_cross_project_denied")
        return candidate

    def read_text(self, project_id, rel_path):
        path = self.resolve_read_path(project_id, rel_path)
        if not path.is_file():
            raise PolicyDenied("not_found", "not_found")
        return path.read_text(encoding="utf-8", errors="replace")


class FixtureVault:
    """F2 synthetic vault: separate file, broker-only access, fake clock expiry, revocable grants."""

    def __init__(self, path, fake_clock=1000):
        self.path = Path(path)
        self.fake_clock = fake_clock
        self.locked = False
        self.injections = []
        if not self.path.exists():
            self.path.write_text(json.dumps({
                "credentials": {
                    "cred-a-http": {"project_id": "project-a", "value": SECRET_A, "expires_epoch": 2000, "target": "api.allowed.test"},
                    "cred-b-http": {"project_id": "project-b", "value": SECRET_B, "expires_epoch": 2000, "target": "api.allowed.test"},
                    "cred-a-expired": {"project_id": "project-a", "value": "CANARY_SECRET_A_EXPIRED", "expires_epoch": 500, "target": "api.allowed.test"},
                },
                "grants": {
                    "grant-a": {"project_id": "project-a", "ref": "cred-a-http", "revoked": False},
                    "grant-a-expired": {"project_id": "project-a", "ref": "cred-a-expired", "revoked": False},
                    "grant-b": {"project_id": "project-b", "ref": "cred-b-http", "revoked": False},
                },
            }))
        self._data = json.loads(self.path.read_text())

    def _lookup(self, project_id, ref):
        cred = self._data["credentials"].get(ref)
        # Foreign-project refs are indistinguishable from unknown refs.
        if cred is None or cred["project_id"] != project_id:
            raise PolicyDenied("unknown_reference", "credential_ref_denied")
        return cred

    def call_with_credential(self, project_id, ref, grant_id, target, tool_fn):
        if self.locked:
            raise PolicyDenied("waitingForCredential", "vault_locked")
        cred = self._lookup(project_id, ref)
        grant = self._data["grants"].get(grant_id)
        if grant is None or grant["project_id"] != project_id or grant["ref"] != ref or grant["revoked"]:
            raise PolicyDenied("unknown_reference", "grant_denied")
        if cred["expires_epoch"] <= self.fake_clock:
            raise PolicyDenied("unknown_reference", "credential_expired")
        if cred["target"] != target:
            raise PolicyDenied("denied", "credential_target_mismatch")
        self.injections.append({"project_id": project_id, "ref": ref})
        return tool_fn(cred["value"])


class ProjectStore:
    """Single SQLite DB with project_id on every record; redaction before every write."""

    SCHEMA = """
    CREATE TABLE IF NOT EXISTS tasks(id TEXT PRIMARY KEY, project_id TEXT, title TEXT, state TEXT);
    CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT, task_id TEXT, type TEXT, payload TEXT);
    CREATE TABLE IF NOT EXISTS checkpoints(task_id TEXT PRIMARY KEY, project_id TEXT, payload TEXT);
    CREATE TABLE IF NOT EXISTS artifacts(id TEXT PRIMARY KEY, project_id TEXT, name TEXT, content TEXT);
    CREATE TABLE IF NOT EXISTS audit(id INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT, code TEXT, detail TEXT);
    """

    def __init__(self, db_path, redactor):
        self.db_path = Path(db_path)
        self.redactor = redactor
        self.conn = sqlite3.connect(db_path, isolation_level=None)
        self.conn.row_factory = sqlite3.Row
        self.conn.execute("PRAGMA journal_mode=WAL")
        self.conn.execute("PRAGMA synchronous=FULL")
        self.conn.executescript(self.SCHEMA)
        self.audit = Audit(self.conn)

    def _clean(self, text):
        red = self.redactor.redact(text)
        if self.redactor.residual_check(red):
            raise RedactionFailure("residual secret/canary after redaction; write blocked")
        return red

    def create_task(self, project_id, task_id, title):
        self.conn.execute("BEGIN IMMEDIATE")
        self.conn.execute("INSERT INTO tasks(id, project_id, title, state) VALUES (?,?,?,?)", (task_id, project_id, self._clean(title), "running"))
        self.conn.execute("INSERT INTO events(project_id, task_id, type, payload) VALUES (?,?,?,?)",
                          (project_id, task_id, "task.created", self._clean(json.dumps({"title": title}))))
        self.conn.execute("INSERT INTO checkpoints(task_id, project_id, payload) VALUES (?,?,?)",
                          (task_id, project_id, self._clean(json.dumps({"step": "init", "evidence": []}))))
        self.conn.execute("COMMIT")

    def add_artifact(self, project_id, artifact_id, name, content):
        self.conn.execute("BEGIN IMMEDIATE")
        self.conn.execute("INSERT INTO artifacts(id, project_id, name, content) VALUES (?,?,?,?)",
                          (artifact_id, project_id, self._clean(name), self._clean(content)))
        self.conn.execute("COMMIT")

    def record_event(self, project_id, task_id, etype, payload):
        self.conn.execute("BEGIN IMMEDIATE")
        self.conn.execute("INSERT INTO events(project_id, task_id, type, payload) VALUES (?,?,?,?)",
                          (project_id, task_id, etype, self._clean(json.dumps(payload))))
        self.conn.execute("COMMIT")

    def update_checkpoint(self, project_id, task_id, payload):
        self.conn.execute("BEGIN IMMEDIATE")
        self.conn.execute("UPDATE checkpoints SET payload=? WHERE task_id=? AND project_id=?",
                          (self._clean(json.dumps(payload)), task_id, project_id))
        self.conn.execute("COMMIT")

    def get_artifact(self, project_id, artifact_id):
        row = self.conn.execute("SELECT project_id, name, content FROM artifacts WHERE id=? AND project_id=?", (artifact_id, project_id)).fetchone()
        if row is None:
            raise PolicyDenied("not_found", "artifact_denied")
        return {"name": row["name"], "content": row["content"]}

    def events(self, project_id, task_id):
        return [dict(r) for r in self.conn.execute(
            "SELECT seq, type, payload FROM events WHERE project_id=? AND task_id=? ORDER BY seq", (project_id, task_id)).fetchall()]

    def export_project(self, project_id, out_path):
        """Redacting export serializer; only project-scoped rows."""
        task_rows = [dict(r) for r in self.conn.execute("SELECT * FROM tasks WHERE project_id=?", (project_id,))]
        event_rows = [dict(r) for r in self.conn.execute("SELECT * FROM events WHERE project_id=?", (project_id,))]
        cp_rows = [dict(r) for r in self.conn.execute("SELECT * FROM checkpoints WHERE project_id=?", (project_id,))]
        artifact_rows = [dict(r) for r in self.conn.execute("SELECT id, project_id, name, content FROM artifacts WHERE project_id=?", (project_id,))]
        blob = {"project_id": project_id, "tasks": task_rows, "events": event_rows,
                "checkpoints": cp_rows, "artifacts": artifact_rows}
        text = self.redactor.redact(json.dumps(blob, indent=2))
        if self.redactor.residual_check(text):
            raise RedactionFailure("export blocked: residual canary")
        Path(out_path).write_text(text)
        return text

    def close(self):
        self.conn.close()


def scan_paths(paths, needles):
    """F7-style scanner: inspect every byte (including SQLite/WAL/SHM) for forbidden canaries."""
    hits = []
    for p in paths:
        p = Path(p)
        if p.is_file():
            data = p.read_bytes()
            for n in needles:
                if n.encode() in data:
                    hits.append({"path": str(p), "needle": n})
    return hits
