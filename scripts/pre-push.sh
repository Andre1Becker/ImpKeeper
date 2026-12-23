#!/usr/bin/env bash
# Local pre-push gate for SynapBench. Requires bash >= 4.4, git, python3 and
# cargo; gitleaks and node/npm are used only when relevant and available.
#
# Runs fast checks for the commits in <base>..HEAD before they are pushed:
#   - DCO/Conventional Commit policy for the pushed range
#   - relative Markdown link check (docs_links test)
#   - gitleaks over a tracked+untracked non-ignored snapshot (when installed)
#   - docs-only changes: the three checks above and nothing else
#   - crates/ changes: fmt, clippy and tests for the changed workspace crates
#     plus their reverse dependents (full workspace when shared Rust inputs or
#     unknown paths changed)
#   - ui/ changes: UI format, lint, typecheck, unit tests, flake policy, build
#   - scripts/ changes: bash -n / python syntax checks
#   - other paths: conservative full workspace Rust gate
#
# The remote CI run remains the authoritative full gate (release build,
# cargo-deny, fixture scenarios, Playwright e2e, desktop wrapper/WebKitGTK).
if [ -z "${BASH_VERSINFO:-}" ] || [ "${BASH_VERSINFO[0]}" -lt 4 ] \
  || { [ "${BASH_VERSINFO[0]:-0}" -eq 4 ] && [ "${BASH_VERSINFO[1]:-0}" -lt 4 ]; }; then
  echo "error: scripts/pre-push.sh requires bash >= 4.4" >&2
  exit 2
fi
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/pre-push.sh [--base <ref>] [--plan]

  --base <ref>  Base commit/ref of the range to check (default: origin/master,
                falling back to master); must be non-empty
  --plan        Print the detected change classes and planned checks without
                running any check command
  -h, --help    Show this help

Exit codes: 0 checks passed or nothing to check, 1 check failed, 2 invalid
input or unresolved base ref. Underlying tool errors can propagate their status.
EOF
}

PLAN=0
BASE=""
SNAPSHOT=""
cleanup_snapshot() {
  if [ -n "${SNAPSHOT:-}" ]; then
    rm -rf -- "$SNAPSHOT"
    SNAPSHOT=""
  fi
}
trap cleanup_snapshot EXIT

while [ "$#" -gt 0 ]; do
  case "$1" in
    --base)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "error: --base requires a non-empty value" >&2
        exit 2
      fi
      BASE="$2"
      shift 2
      ;;
    --base=*)
      BASE="${1#--base=}"
      if [ -z "$BASE" ]; then
        echo "error: --base requires a non-empty value" >&2
        exit 2
      fi
      shift
      ;;
    --plan)
      PLAN=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

ROOT="$(git rev-parse --show-toplevel 2>/dev/null)" || {
  echo "error: not inside a git repository" >&2
  exit 2
}
cd "$ROOT"

if [ -n "$BASE" ]; then
  git rev-parse --verify --quiet "${BASE}^{commit}" >/dev/null || {
    echo "error: base ref not found: $BASE" >&2
    exit 2
  }
elif git rev-parse --verify --quiet "origin/master^{commit}" >/dev/null; then
  BASE="origin/master"
elif git rev-parse --verify --quiet "master^{commit}" >/dev/null; then
  BASE="master"
else
  echo "error: cannot resolve origin/master or master; pass --base <ref>" >&2
  exit 2
fi

if ! COMMIT_COUNT="$(git rev-list --count "$BASE..HEAD" 2>/dev/null)"; then
  echo "error: cannot resolve commit range $BASE..HEAD" >&2
  exit 2
fi
if [ "$COMMIT_COUNT" -eq 0 ]; then
  echo "no commits in $BASE..HEAD; nothing to check"
  if [ -n "$(git status --porcelain)" ]; then
    echo "note: working tree has uncommitted changes (diff-based checks and the secret scan do not run with no commits)"
  fi
  exit 0
fi

step() {
  local label="$1"
  shift
  echo "==> $label"
  if [ "$PLAN" -eq 1 ]; then
    printf '    (plan)'
    printf ' %q' "$@"
    printf '\n'
    return 0
  fi
  if ! "$@"; then
    echo "pre-push gate failed at: $label" >&2
    exit 1
  fi
}

mapfile -t -d '' CHANGED < <(git diff --no-renames --name-only -z "$BASE..HEAD")

rust_changed=0
rust_shared=0
ui_changed=0
scripts_changed=0
docs_changed=0
other_changed=0
CRATE_DIRS=()
SCRIPT_FILES=()
for path in "${CHANGED[@]}"; do
  case "$path" in
    docs/*|*.md)
      docs_changed=1
      ;;
    ui/*)
      ui_changed=1
      ;;
    crates/*)
      rust_changed=1
      rest="${path#crates/}"
      if [[ "$rest" == */* ]]; then
        dir="${rest%%/*}"
        CRATE_DIRS+=("crates/$dir")
      else
        rust_shared=1
      fi
      ;;
    migrations/*|fixtures/*|tests/*|Cargo.toml|Cargo.lock|rust-toolchain.toml)
      rust_changed=1
      rust_shared=1
      ;;
    scripts/*)
      scripts_changed=1
      SCRIPT_FILES+=("$path")
      ;;
    *)
      other_changed=1
      # Unknown paths force the conservative full workspace Rust gate.
      rust_changed=1
      rust_shared=1
      ;;
  esac
done

dedupe_paths() {
  local -n target="$1"
  local -A seen=()
  local deduped=() item
  for item in "${target[@]}"; do
    if [ -z "${seen[$item]+present}" ]; then
      seen[$item]=1
      deduped+=("$item")
    fi
  done
  target=("${deduped[@]}")
}
if [ "${#CRATE_DIRS[@]}" -gt 0 ]; then
  dedupe_paths CRATE_DIRS
fi
if [ "${#SCRIPT_FILES[@]}" -gt 0 ]; then
  dedupe_paths SCRIPT_FILES
fi

classes=()
[ "$docs_changed" -eq 1 ] && classes+=("docs")
[ "$ui_changed" -eq 1 ] && classes+=("ui")
if [ "$rust_changed" -eq 1 ]; then
  if [ "$rust_shared" -eq 1 ]; then
    classes+=("rust-shared")
  fi
  if [ "${#CRATE_DIRS[@]}" -gt 0 ]; then
    classes+=("rust-crates")
  fi
fi
[ "$scripts_changed" -eq 1 ] && classes+=("scripts")
[ "$other_changed" -eq 1 ] && classes+=("other")

if [ "${#classes[@]}" -eq 0 ]; then
  echo "pre-push gate: $COMMIT_COUNT commit(s) in $BASE..HEAD; net diff is empty"
  step "Commit policy ($BASE..HEAD)" bash scripts/check-commits.sh "$BASE..HEAD"
  if [ "$PLAN" -eq 1 ]; then
    echo "pre-push gate plan complete (nothing else planned)"
  else
    echo "pre-push gate passed (${SECONDS}s): commit policy only"
  fi
  exit 0
fi
echo "pre-push gate: $COMMIT_COUNT commit(s) in $BASE..HEAD; changed classes: ${classes[*]}"

run_secret_scan() {
  echo "==> Secret scan (gitleaks on tracked+untracked non-ignored snapshot)"
  if [ "$PLAN" -eq 1 ]; then
    echo "    (plan) gitleaks dir <snapshot> --config .gitleaks.toml --no-banner --redact (SKIP without a local gitleaks; remote CI always runs it)"
    return 0
  fi
  if ! command -v gitleaks >/dev/null 2>&1; then
    echo "    SKIP: gitleaks is not installed locally (remote CI runs it)"
    return 0
  fi
  if ! SNAPSHOT="$(mktemp -d "${TMPDIR:-/tmp}/synapbench-gitleaks.XXXXXX")"; then
    echo "pre-push gate failed at: secret scan snapshot (mktemp)" >&2
    exit 1
  fi
  if ! git ls-files -z -co --exclude-standard \
    | tar --null --ignore-failed-read -cf - -T - \
    | tar -xf - -C "$SNAPSHOT"; then
    echo "pre-push gate failed at: secret scan snapshot" >&2
    exit 1
  fi
  local rc=0
  gitleaks dir "$SNAPSHOT" --config .gitleaks.toml --no-banner --redact || rc=$?
  cleanup_snapshot
  if [ "$rc" -ne 0 ]; then
    echo "pre-push gate failed at: secret scan" >&2
    exit 1
  fi
  echo "    no leaks found"
}

resolve_workspace_packages() {
  python3 - "$ROOT" "${CRATE_DIRS[@]}" <<'PY'
import json
import os
import subprocess
import sys

root = sys.argv[1]
crate_dirs = sys.argv[2:]
meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"], cwd=root
    )
)
packages = {pkg["name"]: pkg for pkg in meta["packages"]}
dir_to_name = {
    os.path.relpath(os.path.dirname(pkg["manifest_path"]), root): pkg["name"]
    for pkg in meta["packages"]
}
unknown = [d for d in crate_dirs if d not in dir_to_name]
if unknown:
    print(
        "unknown crate directories: " + ", ".join(sorted(unknown)),
        file=sys.stderr,
    )
    sys.exit(3)
changed = {dir_to_name[d] for d in crate_dirs}
reverse = {}
for name, pkg in packages.items():
    for dep in pkg["dependencies"]:
        if dep.get("path") and dep["name"] in packages:
            reverse.setdefault(dep["name"], set()).add(name)
closure = set(changed)
stack = list(changed)
while stack:
    current = stack.pop()
    for dependent in reverse.get(current, ()):
        if dependent not in closure:
            closure.add(dependent)
            stack.append(dependent)
for name in sorted(closure):
    print(name)
PY
}

# 1. Commit policy (DCO + Conventional Commits) for the pushed range.
step "Commit policy ($BASE..HEAD)" bash scripts/check-commits.sh "$BASE..HEAD"

# 2. Markdown relative links always (cheap after the first build).
if [ -f Cargo.toml ]; then
  step "Docs links" cargo test --locked -p synapbench-core --test docs_links
fi

# 3. Secret scan snapshot.
run_secret_scan

# 4. Script syntax checks for changed scripts/ files.
for file in "${SCRIPT_FILES[@]}"; do
  case "$file" in
    *.sh)
      step "Shell syntax ($file)" bash -n "$file"
      ;;
    *.py)
      step "Python syntax ($file)" python3 -c \
        'import sys; compile(open(sys.argv[1], encoding="utf-8").read(), sys.argv[1], "exec")' "$file"
      ;;
  esac
done

# 5. UI fast gates when ui/ changed.
if [ "$ui_changed" -eq 1 ]; then
  if [ "$PLAN" -eq 0 ] && [ ! -d ui/node_modules ]; then
    echo "pre-push gate failed: ui/node_modules is missing; run (cd ui && npm ci)" >&2
    exit 1
  fi
  step "UI formatting" bash -c 'cd ui && npm run format:check'
  step "UI lint" bash -c 'cd ui && npm run lint'
  step "UI typecheck" bash -c 'cd ui && npm run typecheck'
  step "UI unit tests" bash -c 'cd ui && npm test'
  step "UI flake policy" bash -c 'cd ui && npm run policy:check'
  step "UI web build" bash -c 'cd ui && npm run build'
  echo "note: Playwright e2e and desktop wrapper/WebKitGTK gates run in CI"
fi

# 6. Rust fast gates for changed crates or shared Rust inputs.
if [ "$rust_changed" -eq 1 ]; then
  if [ "$rust_shared" -eq 1 ] || [ "${#CRATE_DIRS[@]}" -eq 0 ]; then
    step "Formatting" cargo fmt --all -- --check
    step "Lint" cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
    step "Tests (full workspace; shared Rust input changed)" \
      cargo test --workspace --all-targets --locked --no-fail-fast
  elif [ "$PLAN" -eq 1 ]; then
    echo "==> Affected workspace packages (from ${CRATE_DIRS[*]})"
    echo "    (plan) resolve changed crates and reverse dependents through cargo metadata"
    echo "    (plan) cargo fmt -p <packages> -- --check"
    echo "    (plan) cargo clippy --locked --all-targets --all-features -p <packages> -- -D warnings"
    echo "    (plan) cargo test --locked --all-targets --no-fail-fast -p <packages>"
  else
    if ! resolved="$(resolve_workspace_packages)"; then
      echo "pre-push gate failed: could not resolve workspace packages for ${CRATE_DIRS[*]}" >&2
      exit 1
    fi
    if [ -z "$resolved" ]; then
      echo "pre-push gate failed: no workspace package matched ${CRATE_DIRS[*]}" >&2
      exit 1
    fi
    mapfile -t PACKAGES <<< "$resolved"
    PACKAGE_ARGS=()
    for pkg in "${PACKAGES[@]}"; do
      PACKAGE_ARGS+=("-p" "$pkg")
    done
    echo "==> Affected packages: ${PACKAGES[*]}"
    step "Formatting (affected packages)" cargo fmt "${PACKAGE_ARGS[@]}" -- --check
    step "Lint (affected packages)" \
      cargo clippy --locked --all-targets --all-features "${PACKAGE_ARGS[@]}" -- -D warnings
    step "Tests (affected packages)" \
      cargo test --locked --all-targets --no-fail-fast "${PACKAGE_ARGS[@]}"
  fi
  echo "note: release build, cargo deny, fixture scenarios, desktop wrapper and Playwright gates run in CI"
fi

if [ "$PLAN" -eq 1 ]; then
  echo "pre-push gate plan complete (no check commands executed)"
else
  echo "pre-push gate passed (${SECONDS}s)"
fi
