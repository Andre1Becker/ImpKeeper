#!/usr/bin/env bash
# Owner-run: one real restart-after-checkpoint sequence on the seeded live route.
#   bash scripts/mvp/live-restart-run.sh
#
# The first `impkeeper serve` process runs with the documented adapter-boundary
# quota injection at request 2 and denied paid fallback: the tool turn reaches
# DeepSeek, the injected continuation response makes no provider connection and
# the task waits in `waiting_for_quota` after its confirmed report read. The
# script stops that service through its stop file, starts a second service on
# the same database and run-local route/store copies WITHOUT injection, and
# waits until the due wake retries the continuation on DeepSeek and completes
# the task.
#
# Running it authorizes the provider calls: two real DeepSeek requests in total
# (the tool turn in run 1 and the resumed continuation in run 2); the injected
# request makes no provider connection and the denied paid fallback makes no
# Mistral request. The seeded route file and every store under
# ~/.local/share/impkeeper/live-route are only read and copied into the run
# directory (mode 0600); the copies receive all runtime SQLite writes and the
# originals stay untouched.
set -euo pipefail
umask 077
SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
REPO=${REPO:-$(cd -- "$SCRIPT_DIR/../.." && pwd)}
BIN=${BIN:-$REPO/target/debug/impkeeper}
ROUTE_FILE=${ROUTE_FILE:-$HOME/.local/share/impkeeper/live-route/route-v2.json}
RUN_ROOT=${RUN_ROOT:-$HOME/.local/share/impkeeper/live-run}
TASK_ID=${TASK_ID:-live-restart}
GOAL='Read the saved test report and state which test failed and at which file and line.'
POLL_MILLIS=${POLL_MILLIS:-500}
WAIT_TIMEOUT=${WAIT_TIMEOUT:-120}
EXPECTED_ANSWER='`rejects_empty_name` failed at `src/validation.rs:27`.'
EXPECTED_EFFECTS=1

help=$("$BIN" serve --help)
[[ $help == *--inject-quota-at-request* ]] || {
  echo "rebuild first: cargo build -p impkeeper-cli --bins" >&2
  exit 1
}
mkdir -p -- "$RUN_ROOT"
DIR=$(mktemp -d -- "$RUN_ROOT/$(date -u +%Y%m%dT%H%M%SZ)-restart-XXXX")
cp -r -- "$REPO/fixtures/mvp/project-a" "$DIR/project-a"
echo "run directory: $DIR" >&2

# Copy the route file's inputs into the run directory, rewrite the run-local
# route copy to those copies and verify the denied-fallback preflight.
python3 - "$ROUTE_FILE" "$DIR" <<'PY'
import json, os, pathlib, shutil, sys
source, run_dir = sys.argv[1], pathlib.Path(sys.argv[2])
with open(source) as handle:
    route = json.load(handle)
failover = route.get("failover")
if route.get("version") != 2 or not isinstance(failover, dict):
    sys.exit("FAIL: route file is not a version-2 route with a failover object")
if failover.get("paid_fallback_authorized") is not False:
    sys.exit("FAIL: route file does not have paid_fallback_authorized: false")
routes = failover.get("routes")
if not isinstance(routes, list) or not routes:
    sys.exit("FAIL: route file has no failover routes")
for index, entry in enumerate(routes):
    if entry.get("fallback_billed") is not True:
        sys.exit(
            f"FAIL: failover route {index} is not fallback_billed: true; "
            "the denied-fallback scenario needs a billed fallback"
        )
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
            continue
        sys.exit(f"FAIL: route field {field} path does not exist: {origin}")
    shutil.copy2(origin, target)
    os.chmod(target, 0o600)
    for suffix in ("-wal", "-shm"):
        sidecar = pathlib.Path(f"{origin}{suffix}")
        if sidecar.exists():
            sidecar_target = stores / f"{origin.name}{suffix}"
            shutil.copy2(sidecar, sidecar_target)
            os.chmod(sidecar_target, 0o600)
    rewritten[field] = str(target)
route_copy = run_dir / "route.json"
with open(route_copy, "w") as handle:
    json.dump(rewritten, handle)
os.chmod(route_copy, 0o600)
PY
echo "route and store copies prepared under $DIR" >&2

# Bootstrap the run-local database once. Both service processes reuse it.
bash "$SCRIPT_DIR/setup-bootstrap.sh" \
  --bin "$BIN" --db "$DIR/orchestrator.sqlite" --audit-db "$DIR/setup-audit.db" \
  --token-file "$DIR/enroll.token" --route-file "$DIR/route.json" \
  --project project-a --project-name "Project A" --project-root "$DIR/project-a" \
  --manifest "$DIR/setup.toml" >"$DIR/setup.json"

PID1=""
PID2=""
process_running() {
  python3 - "$1" <<'PY'
import sys
try:
    with open(f"/proc/{sys.argv[1]}/stat") as handle:
        state = handle.read().split()[2]
except OSError:
    sys.exit(1)
sys.exit(0 if state != "Z" else 1)
PY
}
wait_process_exit() {
  local pid=$1 timeout=$2
  local deadline=$((SECONDS + timeout))
  while process_running "$pid"; do
    if (( SECONDS >= deadline )); then
      return 1
    fi
    sleep 0.1
  done
  return 0
}
cleanup() {
  local pid
  touch "$DIR/service.stop" 2>/dev/null || true
  for pid in "$PID1" "$PID2"; do
    if [ -n "$pid" ] && process_running "$pid"; then
      if ! wait_process_exit "$pid" 5; then
        kill -9 "$pid" 2>/dev/null || true
      fi
    fi
    if [ -n "$pid" ]; then
      wait "$pid" 2>/dev/null || true
    fi
  done
}
trap cleanup EXIT

AUDIT_BEFORE=$(python3 - "$DIR/route.json" <<'PY'
import contextlib, json, os, sqlite3, sys
with open(sys.argv[1]) as handle:
    route = json.load(handle)
if os.path.exists(route["broker_audit_db"]):
    with contextlib.closing(
        sqlite3.connect(f"file:{route['broker_audit_db']}?mode=ro", uri=True)
    ) as db:
        print(db.execute("select coalesce(max(seq), 0) from audit_log").fetchone()[0])
else:
    print(0)
PY
)

wait_for_state() {
  python3 - "$1" "$2" "$3" "$4" <<'PY'
import sqlite3, sys, time
db, pid, mode, timeout = sys.argv[1], int(sys.argv[2]), sys.argv[3], int(sys.argv[4])

def alive(pid):
    try:
        with open(f"/proc/{pid}/stat") as handle:
            return handle.read().split()[2] != "Z"
    except OSError:
        return False

deadline = time.time() + timeout
while time.time() < deadline:
    rows, reads = [], 0
    conn = None
    try:
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True, timeout=2)
        rows = conn.execute("select task_id, status from tasks").fetchall()
        reads = conn.execute(
            "select count(*) from events where type = 'effect_confirmed'"
        ).fetchone()[0]
    except sqlite3.Error:
        pass
    finally:
        if conn is not None:
            conn.close()
    if mode == "parked":
        if reads == 1 and len(rows) == 1 and rows[0][1] == "waiting_for_quota":
            print(rows[0][0])
            sys.exit(0)
    else:
        if len(rows) == 1 and rows[0][1] == "completed":
            print(rows[0][0])
            sys.exit(0)
    if not alive(pid):
        sys.exit(f"service exited before reaching the {mode} state")
    time.sleep(0.2)
sys.exit(f"timed out after {timeout}s waiting for the {mode} state")
PY
}

stop_service() {
  local pid=$1 label=$2 rc=0
  echo stop >"$DIR/service.stop"
  if ! wait_process_exit "$pid" "$WAIT_TIMEOUT"; then
    echo "FAIL $label did not stop within ${WAIT_TIMEOUT}s" >&2
    kill -9 "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    exit 1
  fi
  wait "$pid" || rc=$?
  rm -f -- "$DIR/service.stop"
  return "$rc"
}

# --- Run 1: injected quota on request 2, denied paid fallback, then stop ---
"$BIN" serve \
  --db "$DIR/orchestrator.sqlite" \
  --project project-a \
  --task "$TASK_ID" \
  --goal "$GOAL" \
  --project-root "$DIR/project-a" \
  --report reports/test-report.json \
  --provider-route "$DIR/route.json" \
  --max-output-tokens 1024 \
  --owner live-restart-serve \
  --poll-millis "$POLL_MILLIS" \
  --approve-read \
  --stop-file "$DIR/service.stop" \
  --inject-quota-at-request 2 >"$DIR/serve-1.out" 2>"$DIR/serve-1.err" &
PID1=$!
FIRST_TASK=$(wait_for_state "$DIR/orchestrator.sqlite" "$PID1" parked "$WAIT_TIMEOUT")
echo "$FIRST_TASK" >"$DIR/first-task.txt"

# --- Stop the service after the confirmed report read ---
if ! stop_service "$PID1" "first service"; then
  echo "FAIL first service exited non-zero (see $DIR/serve-1.out and $DIR/serve-1.err)" >&2
  exit 1
fi
PID1=""

# --- Run 2: same database and route/store copies, no injection, no seed ---
"$BIN" serve \
  --db "$DIR/orchestrator.sqlite" \
  --project project-a \
  --project-root "$DIR/project-a" \
  --report reports/test-report.json \
  --provider-route "$DIR/route.json" \
  --max-output-tokens 1024 \
  --owner live-restart-serve \
  --poll-millis "$POLL_MILLIS" \
  --stop-file "$DIR/service.stop" >"$DIR/serve-2.out" 2>"$DIR/serve-2.err" &
PID2=$!
SECOND_TASK=$(wait_for_state "$DIR/orchestrator.sqlite" "$PID2" completed "$WAIT_TIMEOUT")
echo "$SECOND_TASK" >"$DIR/second-task.txt"

# --- Stop the restarted service gracefully ---
SECOND_RC=0
stop_service "$PID2" "second service" || SECOND_RC=$?
PID2=""

# --- Verification: ok/FAIL checks ---
python3 - "$DIR" "$TASK_ID" "$EXPECTED_ANSWER" "$EXPECTED_EFFECTS" "$AUDIT_BEFORE" "$SECOND_RC" <<'PY'
import contextlib, json, sqlite3, sys

run_dir, task_id, expected_answer, expected_effects, before, second_rc = sys.argv[1:]
expected_effects = int(expected_effects)
before = int(before)
second_rc = int(second_rc)

def read_json_lines(path):
    values = []
    with open(path) as handle:
        for line in handle:
            line = line.strip()
            if not line:
                continue
            try:
                values.append(json.loads(line))
            except ValueError:
                pass
    return values

def load_task(path):
    with open(path) as handle:
        return handle.read().strip()

with open(f"{run_dir}/route.json") as handle:
    route = json.load(handle)
with contextlib.closing(
    sqlite3.connect(f"file:{route['broker_audit_db']}?mode=ro", uri=True)
) as audit:
    used = [
        json.loads(detail).get("credential_ref")
        for (detail,) in audit.execute(
            "select detail_json from audit_log where seq > ? and action = 'credential_use'",
            (before,),
        )
    ]
fallback_refs = [entry["credential_ref"] for entry in route["failover"]["routes"]]

with contextlib.closing(
    sqlite3.connect(f"file:{run_dir}/orchestrator.sqlite?mode=ro", uri=True)
) as run_db:
    rows = run_db.execute("select task_id, status from tasks").fetchall()
    effects = run_db.execute(
        "select count(*) from events where type = 'effect_confirmed'"
    ).fetchone()[0]
    journal_confirmed = run_db.execute(
        "select count(*) from journal where state = 'confirmed'"
    ).fetchone()[0]

lines1 = read_json_lines(f"{run_dir}/serve-1.out")
lines2 = read_json_lines(f"{run_dir}/serve-2.out")
tick1 = next((v for v in lines1 if v.get("kind") == "ran"), None)
summary1 = next((v for v in lines1 if "stop_reason" in v), None)
tick2 = next((v for v in lines2 if v.get("kind") == "ran"), None)
summary2 = next((v for v in lines2 if "stop_reason" in v), None)

first_task = load_task(f"{run_dir}/first-task.txt")
second_task = load_task(f"{run_dir}/second-task.txt")
runner1 = (tick1 or {}).get("runner") or {}
runner2 = (tick2 or {}).get("runner") or {}

checks = {
    "same task id across both service runs": (
        first_task == task_id
        and second_task == task_id
        and len(rows) == 1
        and rows[0][0] == task_id
        and (tick1 or {}).get("task_id") == task_id
        and (tick2 or {}).get("task_id") == task_id
    ),
    f"exactly {expected_effects} effect_confirmed": (
        effects == expected_effects and journal_confirmed == 1
    ),
    "one restart between parked wait and completion": (
        summary1 is not None
        and summary1.get("stop_reason") == "stop_requested"
        and runner1.get("status") == "waiting_for_quota"
        and runner1.get("injected_quota") is True
        and runner1.get("injected_quota_request") == 2
        and runner1.get("tool_dispatched") is True
        and summary2 is not None
        and summary2.get("stop_reason") == "stop_requested"
        and second_rc == 0
        and (tick2 or {}).get("reason") == "quota_wait_due"
        and runner2.get("injected_quota") is None
    ),
    "completed with the cited answer": (
        (tick2 or {}).get("kind") == "ran"
        and runner2.get("outcome") == "completed"
        and runner2.get("status") == "completed"
        and runner2.get("answer") == expected_answer
        and runner2.get("tool_dispatched") is False
        and runner2.get("journal_state") == "confirmed"
        and len(rows) == 1
        and rows[0][1] == "completed"
    ),
    "no Mistral/fallback credential access": all(
        used.count(reference) == 0 for reference in fallback_refs
    ),
}
print(file=sys.stderr)
for name, ok in checks.items():
    print(f"{'ok  ' if ok else 'FAIL'} {name}", file=sys.stderr)
if not all(checks.values()):
    print(
        f"\nrun directory: {run_dir}\n"
        f"first task: {first_task!r}, second task: {second_task!r}\n"
        f"task rows: {rows!r}\n"
        f"effect_confirmed: {effects}, confirmed journal rows: {journal_confirmed}\n"
        f"run 1 tick: {tick1!r}\nrun 1 summary: {summary1!r}\n"
        f"run 2 tick: {tick2!r}\nrun 2 summary: {summary2!r}\n"
        f"fallback credential uses: {[used.count(reference) for reference in fallback_refs]}",
        file=sys.stderr,
    )
sys.exit(0 if all(checks.values()) else 1)
PY
