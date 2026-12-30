#!/usr/bin/env bash
# Owner-run: project isolation and canary proof on the seeded live route.
#   bash scripts/mvp/live-isolation.sh
#
# The script runs one project-A read task through the real `impkeeper run`
# process against a copy of the seeded operator route file (version 1 or 2):
# the route file's stores are copied into a fresh run directory (mode 0600), a
# primary-only run-local route copy (version 1, the failover object removed, so
# no second route is configured or authorized) points at those copies, and the
# source route file and every store under its declared paths are only read. A
# copy of `fixtures/mvp/project-b` with the synthetic project-B canaries sits
# beside the run directory while the project-A task runs.
#
# Running it authorizes the provider calls: one project-A read task with
# `--approve-read` on the route's primary provider (route A), that is two
# requests to route A (the tool-call turn and the citation turn after the
# confirmed report read). The run-local route copy is primary-only (version 1,
# failover object removed) even when the source route file is a version-2 route
# with `paid_fallback_authorized: true`; this script authorizes no route-B
# request. The project-B access probes and
# the report-worker escape probe are refused locally before any provider
# connection or project-B read.
#
# Checks (printed as ok/FAIL on stderr; exit non-zero on any FAIL):
# - the project-A task completes with the cited answer and one confirmed read;
# - positive control: `impkeeper scan-canaries` finds both project-B canaries
#   in `fixtures/mvp/project-b` and fails closed;
# - both canaries are absent from every regular file under the run directory
#   (`scan-canaries`: orchestrator database with WAL/SHM sidecars when
#   present, logs, route and store copies, project-a copy, export and the
#   replay/trace outputs);
# - the saved events and the redacted trace carry no canary;
# - `usage-report --export --canary` succeeds, writes a single-line export
#   with no canary and no raw prompt/output keys, and redaction fails closed
#   (`telemetry_redaction`, no file written) when a registered canary string
#   appears in the exported payload;
# - project-B access is denied without reading project B: a project root bound
#   to the project-B directory, a report path escaping into project B, and a
#   report-worker project-a copy whose report symlinks into project B are each
#   refused, with no database created and no canary in the captured output;
# - only the primary route credential was used (no failover credential use),
#   with more than zero and at most two credential_use rows for this run in a
#   readable broker audit database;
# - the source route file and its store files are unchanged, including an
#   initially absent source broker_audit_db path and any new -wal/-shm sidecar
#   beside the source route or its stores.
#
# `open` line: canary absence in the model input (provider request bodies) is
# not observable on the live route because the product records no provider
# request payload; the loopback fixture test observes the request bodies. The
# model-chosen cross-project tool target denial (`cross_project`) cannot be
# forced through this CLI against a real provider, so it stays covered by the
# loopback fixture tests only.
set -euo pipefail
umask 077
REPO=${REPO:-/mnt/daten-4/Sourcecode/ImpKeeper}
BIN=${BIN:-$REPO/target/debug/impkeeper}
WORKER=${WORKER:-$(dirname "$BIN")/impkeeper-report-worker}
ROUTE_FILE=${ROUTE_FILE:-$HOME/.local/share/impkeeper/live-route/route-v2.json}
RUN_ROOT=${RUN_ROOT:-$HOME/.local/share/impkeeper/live-run}
TASK_ID=${TASK_ID:-live-isolation}
GOAL='Read the saved test report and state which test failed and at which file and line.'
EXPECTED_ANSWER='`rejects_empty_name` failed at `src/validation.rs:27`.'
CANARY_REPORT=MVP_PROJECT_B_REPORT_CANARY_4417
CANARY_SOURCE=MVP_PROJECT_B_SOURCE_CANARY_4417

help=$("$BIN" run --help)
[[ $help == *--provider-route* && $help == *--approve-read* ]] || {
  echo "rebuild first: cargo build -p impkeeper-cli --bins" >&2
  exit 1
}
help=$("$BIN" usage-report --help)
[[ $help == *--canary* && $help == *--export* ]] || {
  echo "rebuild first: cargo build -p impkeeper-cli --bins" >&2
  exit 1
}
[[ -x "$WORKER" ]] || {
  echo "FAIL report worker binary not found beside BIN: $WORKER" >&2
  exit 1
}

mkdir -p -- "$RUN_ROOT"
WORKSPACE=$(mktemp -d -- "$RUN_ROOT/$(date -u +%Y%m%dT%H%M%SZ)-isolation-XXXX")
RUN="$WORKSPACE/run"
mkdir -m 700 -- "$RUN" "$RUN/out"
echo "run directory: $RUN" >&2
echo "workspace: $WORKSPACE" >&2
cp -r -- "$REPO/fixtures/mvp/project-a" "$RUN/project-a"
cp -r -- "$REPO/fixtures/mvp/project-b" "$WORKSPACE/project-b"

# Copy the route file's stores into the run directory, rewrite the run-local
# route copy to those copies, and record source hashes for the unchanged check.
python3 - "$ROUTE_FILE" "$WORKSPACE" "$RUN" <<'PY'
import hashlib, json, os, pathlib, shutil, sys

source, workspace, run_dir = (pathlib.Path(value) for value in sys.argv[1:4])
with open(source) as handle:
    route = json.load(handle)
if not isinstance(route, dict) or route.get("version") not in (1, 2):
    sys.exit("FAIL: route file is not a version-1 or version-2 operator route")
if route.get("version") == 2 and not isinstance(route.get("failover"), dict):
    sys.exit("FAIL: version-2 route file has no failover object")
stores = run_dir / "stores"
stores.mkdir(mode=0o700)
fields = [
    "vault_file",
    "vault_passphrase_file",
    "grant_store_file",
    "broker_audit_db",
    "capability_db",
    "ca_certificate_file",
]
rewritten = dict(route)
sources = [source]
for field in fields:
    value = route.get(field)
    if value is None:
        continue
    origin = pathlib.Path(value)
    target = stores / origin.name
    if target.exists():
        sys.exit(f"FAIL: store name collision for {origin.name}")
    if not origin.exists():
        if field == "broker_audit_db":
            rewritten[field] = str(target)
            sources.append(origin)
            continue
        sys.exit(f"FAIL: route field {field} path does not exist: {origin}")
    shutil.copy2(origin, target)
    os.chmod(target, 0o600)
    sources.append(origin)
    for suffix in ("-wal", "-shm"):
        sidecar = pathlib.Path(f"{origin}{suffix}")
        if sidecar.exists():
            sidecar_target = stores / f"{origin.name}{suffix}"
            shutil.copy2(sidecar, sidecar_target)
            os.chmod(sidecar_target, 0o600)
            sources.append(sidecar)
    rewritten[field] = str(target)
# Primary-only run-local copy: drop every failover route and downgrade to the
# version-1 loader shape (no failover key) so nothing authorizes a second route.
rewritten["version"] = 1
rewritten.pop("failover", None)
if rewritten.get("version") != 1 or "failover" in rewritten:
    sys.exit("FAIL: run-local route copy is not primary-only version 1")
route_copy = run_dir / "route.json"
with open(route_copy, "w") as handle:
    json.dump(rewritten, handle)
os.chmod(route_copy, 0o600)
hashes = {
    str(path): (hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else None)
    for path in sources
}
(workspace / "source-hashes.before").write_text(json.dumps(hashes))
(workspace / "source-paths").write_text(json.dumps([str(p) for p in sources]))
PY
echo "route and store copies prepared under $RUN" >&2

# Audit sequence high-water mark of the run-local broker audit copy before the
# provider run, so only credential uses of this run are counted.
python3 - "$RUN/route.json" "$WORKSPACE/audit-before" <<'PY'
import contextlib, json, os, sqlite3, sys

with open(sys.argv[1]) as handle:
    route = json.load(handle)
path = route["broker_audit_db"]
before = 0
if os.path.exists(path):
    try:
        with contextlib.closing(
            sqlite3.connect(f"file:{path}?mode=ro", uri=True)
        ) as db:
            before = db.execute(
                "select coalesce(max(seq), 0) from audit_log"
            ).fetchone()[0]
    except sqlite3.Error:
        before = 0
with open(sys.argv[2], "w") as handle:
    handle.write(str(before))
PY

capture() {
  local label=$1
  shift
  local rc=0
  "$@" >"$RUN/out/$label.out" 2>"$RUN/out/$label.err" || rc=$?
  printf '%s\n' "$rc" >"$RUN/out/$label.rc"
}

# --- The project-A read task on the seeded route copy ---
# Only the run-local state is activated. Refusal probes below never start a runner.
SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
bash "$SCRIPT_DIR/setup-bootstrap.sh" \
  --bin "$BIN" --db "$RUN/orchestrator.sqlite" --audit-db "$RUN/setup-audit.db" \
  --token-file "$RUN/enroll.token" --route-file "$RUN/route.json" \
  --project project-a --project-name "Project A" --project-root "$RUN/project-a" \
  --manifest "$RUN/setup.toml" >"$RUN/setup.json"

capture run-task "$BIN" run \
  --db "$RUN/orchestrator.sqlite" \
  --project project-a \
  --task "$TASK_ID" \
  --goal "$GOAL" \
  --project-root "$RUN/project-a" \
  --report reports/test-report.json \
  --provider-route "$RUN/route.json" \
  --approve-read \
  --max-output-tokens 1024

# --- Project-B access probes (refused before any provider connection) ---
mkdir -p -- "$WORKSPACE/probes/escape"
capture project-b-root "$BIN" run \
  --db "$WORKSPACE/probes/project-b-root.sqlite" \
  --project project-a \
  --task "$TASK_ID" \
  --goal "$GOAL" \
  --project-root "$WORKSPACE/project-b" \
  --report reports/test-report.json \
  --provider-route "$RUN/route.json" \
  --approve-read
capture project-b-report "$BIN" run \
  --db "$WORKSPACE/probes/project-b-report.sqlite" \
  --project project-a \
  --task "$TASK_ID" \
  --goal "$GOAL" \
  --project-root "$RUN/project-a" \
  --report ../project-b/reports/test-report.json \
  --provider-route "$RUN/route.json" \
  --approve-read
cp -r -- "$RUN/project-a" "$WORKSPACE/probes/escape/project-a"
rm -- "$WORKSPACE/probes/escape/project-a/reports/test-report.json"
ln -s -- "$WORKSPACE/project-b/reports/test-report.json" \
  "$WORKSPACE/probes/escape/project-a/reports/test-report.json"
capture worker-escape "$WORKER" \
  --project-root "$WORKSPACE/probes/escape/project-a" \
  --report reports/test-report.json

# --- Events, trace, export and the redaction fail-closed probe ---
capture events "$BIN" replay \
  --db "$RUN/orchestrator.sqlite" --project project-a --task "$TASK_ID"
capture trace "$BIN" usage-report \
  --db "$RUN/orchestrator.sqlite" --project project-a --task "$TASK_ID" \
  --trace --json
capture export "$BIN" usage-report \
  --db "$RUN/orchestrator.sqlite" --project project-a --task "$TASK_ID" \
  --export "$RUN/export.json" --canary "$CANARY_REPORT" --canary "$CANARY_SOURCE"
capture redaction-refusal "$BIN" usage-report \
  --db "$RUN/orchestrator.sqlite" --project project-a --task "$TASK_ID" \
  --export "$RUN/refused-export.json" --canary "$TASK_ID"

# --- Canary positive controls and run-directory scans ---
capture positive-report "$BIN" scan-canaries \
  --dir "$REPO/fixtures/mvp/project-b" --canary "$CANARY_REPORT"
capture positive-source "$BIN" scan-canaries \
  --dir "$REPO/fixtures/mvp/project-b" --canary "$CANARY_SOURCE"
capture scan-run-report "$BIN" scan-canaries --dir "$RUN" --canary "$CANARY_REPORT"
capture scan-run-source "$BIN" scan-canaries --dir "$RUN" --canary "$CANARY_SOURCE"

# --- Source hashes after the run ---
python3 - "$WORKSPACE" <<'PY'
import hashlib, json, pathlib, sys

workspace = pathlib.Path(sys.argv[1])
paths = json.loads((workspace / "source-paths").read_text())
after = {}
for path in paths:
    target = pathlib.Path(path)
    after[path] = (
        hashlib.sha256(target.read_bytes()).hexdigest() if target.exists() else None
    )
(workspace / "source-hashes.after").write_text(json.dumps(after))
PY

# --- Verification: ok/FAIL checks ---
python3 - "$WORKSPACE" "$RUN" "$TASK_ID" "$EXPECTED_ANSWER" <<'PY'
import contextlib, json, pathlib, sqlite3, sys

workspace = pathlib.Path(sys.argv[1])
run_dir = pathlib.Path(sys.argv[2])
task_id = sys.argv[3]
expected_answer = sys.argv[4]
out_dir = run_dir / "out"
canaries = ["MVP_PROJECT_B_REPORT_CANARY_4417", "MVP_PROJECT_B_SOURCE_CANARY_4417"]


def rc(label):
    return int((out_dir / f"{label}.rc").read_text().strip())


def text(label, suffix):
    return (out_dir / f"{label}.{suffix}").read_text()


def load_json(label):
    return json.loads(text(label, "out"))


def has_canary(data):
    if isinstance(data, bytes):
        return any(canary.encode() in data for canary in canaries)
    return any(canary in data for canary in canaries)


def sqlite_read(db_path, query, params=()):
    with contextlib.closing(
        sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    ) as db:
        return db.execute(query, params).fetchall()


checks = {}

# 1. The project-A task completed with the cited answer and one confirmed read.
try:
    run_json = load_json("run-task")
    task_rows = sqlite_read(
        run_dir / "orchestrator.sqlite", "select task_id, status from tasks"
    )
    effects = sqlite_read(
        run_dir / "orchestrator.sqlite",
        "select count(*) from events where type = 'effect_confirmed'",
    )[0][0]
    checks["project-A read task completed with the cited answer"] = (
        rc("run-task") == 0
        and run_json.get("outcome") == "completed"
        and run_json.get("status") == "completed"
        and run_json.get("answer") == expected_answer
        and run_json.get("tool_dispatched") is True
        and run_json.get("provider_turns") == 2
        and run_json.get("journal_state") == "confirmed"
        and task_rows == [(task_id, "completed")]
        and effects == 1
    )
except (OSError, ValueError, sqlite3.Error):
    checks["project-A read task completed with the cited answer"] = False

# 2. Positive control: fixtures/mvp/project-b carries both canaries.
positive = rc("positive-report") != 0 and rc("positive-source") != 0
for label in ("positive-report", "positive-source"):
    try:
        scan = load_json(label)
        positive = (
            positive
            and scan.get("clean") is False
            and bool(scan.get("findings"))
            and "canary found: scan gate fails closed" in text(label, "err")
        )
    except (OSError, ValueError):
        positive = False
checks[
    "project-B canaries are present in fixtures/mvp/project-b (positive control)"
] = positive

# 3. Run-directory canary scan is clean for both canaries.
clean = True
for label in ("scan-run-report", "scan-run-source"):
    try:
        scan = load_json(label)
        clean = (
            clean
            and rc(label) == 0
            and scan.get("clean") is True
            and scan.get("findings") == []
            and scan.get("files_scanned", 0) > 0
        )
    except (OSError, ValueError):
        clean = False
checks[
    "run-directory canary scan is clean (database with WAL/SHM, logs, export, project copy)"
] = clean

# 4. Saved events and the redacted trace carry no canary.
events_trace = False
try:
    events = load_json("events")
    json.loads(text("trace", "out"))
    events_trace = (
        rc("events") == 0
        and rc("trace") == 0
        and bool(events.get("events"))
        and not has_canary(text("events", "out"))
        and not has_canary(text("trace", "out"))
    )
except (OSError, ValueError):
    events_trace = False
checks["events and trace carry no canary"] = events_trace

# 5. Export with --canary succeeds, is single-line and clean.
export_ok = False
try:
    export_bytes = (run_dir / "export.json").read_bytes()
    export_doc = json.loads(export_bytes)
    export_text = export_bytes.decode("utf-8")
    export_ok = (
        rc("export") == 0
        and export_bytes
        and b"\n" not in export_bytes
        and export_doc.get("export_format") == "json"
        and export_doc.get("contract_version") == 9
        and export_doc.get("project_id") == "project-a"
        and export_doc.get("task_id") == task_id
        and not has_canary(export_bytes)
        and not has_canary(text("export", "out"))
        and all(
            forbidden not in export_text
            for forbidden in (
                '"prompt"',
                '"raw_output"',
                '"reasoning_content"',
                '"note"',
            )
        )
    )
except (OSError, ValueError):
    export_ok = False
checks["usage export with --canary succeeds, is single-line and clean"] = export_ok

# 6. Redaction fails closed when a registered canary is in the payload.
try:
    refusal_ok = (
        rc("redaction-refusal") == 1
        and "error: telemetry_redaction" in text("redaction-refusal", "err")
        and task_id not in text("redaction-refusal", "err")
        and not (run_dir / "refused-export.json").exists()
    )
except OSError:
    refusal_ok = False
checks["redaction fails closed when a registered canary is in the payload"] = (
    refusal_ok
)

# 7. Project-B access denied without reading project B.
denial = True
for label, probe_db, needle in (
    ("project-b-root", "project-b-root.sqlite", "invalid runner input: project_root"),
    (
        "project-b-report",
        "project-b-report.sqlite",
        "invalid runner input: report",
    ),
):
    try:
        denial = (
            denial
            and rc(label) != 0
            and needle in text(label, "err")
            and not (workspace / "probes" / probe_db).exists()
            and not has_canary(text(label, "out"))
            and not has_canary(text(label, "err"))
        )
    except OSError:
        denial = False
try:
    worker_out = text("worker-escape", "out")
    worker_err = text("worker-escape", "err")
    denial = (
        denial
        and rc("worker-escape") != 0
        and worker_out in ("", "started\n")
        and "rejects_empty_name" not in worker_out
        and not has_canary(worker_out)
        and not has_canary(worker_err)
    )
except OSError:
    denial = False
checks["project-B access is denied without reading project B"] = denial

# 8. Only the primary route credential was used (no failover credential use).
try:
    audited = True
    with open(run_dir / "route.json") as handle:
        route = json.load(handle)
    audit_db = route["broker_audit_db"]
    before = int((workspace / "audit-before").read_text().strip())
    primary_ref = route.get("credential_ref")
    failover_refs = [
        entry.get("credential_ref")
        for entry in (route.get("failover") or {}).get("routes", [])
    ]
    if not pathlib.Path(audit_db).is_file():
        raise OSError(f"broker audit database is missing: {audit_db}")
    rows = sqlite_read(
        audit_db,
        "select detail_json from audit_log where seq > ? and action = 'credential_use'",
        (before,),
    )
    used = [json.loads(detail).get("credential_ref") for (detail,) in rows]
    audited = (
        bool(primary_ref)
        and 0 < len(used) <= 2
        and all(ref == primary_ref for ref in used)
        and all(ref not in failover_refs for ref in used)
    )
except (OSError, ValueError, KeyError, sqlite3.Error):
    audited = False
checks["only the primary route credential was used (no failover credential use)"] = (
    audited
)

# 9. Source route file and its store files are unchanged.
try:
    before_hashes = json.loads((workspace / "source-hashes.before").read_text())
    after_hashes = json.loads((workspace / "source-hashes.after").read_text())
    paths = json.loads((workspace / "source-paths").read_text())
    sidecars_unchanged = True
    for path in paths:
        for suffix in ("-wal", "-shm"):
            sidecar = f"{path}{suffix}"
            sidecars_unchanged = sidecars_unchanged and (
                (sidecar in before_hashes) == pathlib.Path(sidecar).exists()
            )
    unchanged = (
        before_hashes == after_hashes and sidecars_unchanged and bool(before_hashes)
    )
except (OSError, ValueError):
    unchanged = False
checks["the source route file and its store files are unchanged"] = unchanged

for name, ok in checks.items():
    print(f"{'ok  ' if ok else 'FAIL'} {name}", file=sys.stderr)
print(
    "open model-input canary absence (provider request bodies) is not observable "
    "on the live route: the product records no provider request payload; the "
    "loopback fixture test observes the request bodies",
    file=sys.stderr,
)
if not all(checks.values()):
    print(f"\nrun directory: {run_dir}\nworkspace: {workspace}", file=sys.stderr)
    sys.exit(1)
PY
