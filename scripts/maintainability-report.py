#!/usr/bin/env python3
"""Report changed file sizes against a supplied base for local review.

Opt-in local report. Compares the working tree (tracked modifications plus
non-ignored untracked files) against a supplied git revision. For every
changed path it prints old lines, new lines, delta and a category derived
from explicit path rules. Size growth is never an error and no threshold is
enforced: exit status 0 only means the report was produced.

Categories (first matching rule wins):
  fixtures  path segment `fixtures`, or basename contains `fixture`
  tests     path segment `tests` or `__tests__`, basename starts with
            `test_`, basename ends with `_test.<ext>`, or basename contains
            `.test.` or `.spec.`
  docs      path under `docs/`, extension .md or .rst, or basename starts
            with README, LICENSE, CHANGELOG, CONTRIBUTING or GLOSSARY
  source    extension in .rs .py .ts .tsx .js .jsx .mjs .cjs .go .sql
            .css .html .sh
  config    extension in .toml .json .yaml .yml .ini .cfg .lock, or
            basename Makefile or Dockerfile
  unknown   anything not matched above; listed explicitly in the report

Change shape: when the total delta is 0 and at least one file grew while
another shrank, the report states the change as a pure move (net-neutral).
Per-file old lines, new lines and deltas are always shown.

Usage (stdlib only):
  python3 scripts/maintainability-report.py --base <git-rev>

Exit status:
  0  report produced (growth or unknown paths never change the exit status)
  1  invalid base revision, not a git repository, or git read failure
  2  invalid command line
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

CATEGORY_ORDER = ("fixtures", "tests", "docs", "source", "config", "unknown")

SOURCE_EXTENSIONS = {
    ".rs",
    ".py",
    ".ts",
    ".tsx",
    ".js",
    ".jsx",
    ".mjs",
    ".cjs",
    ".go",
    ".sql",
    ".css",
    ".html",
    ".sh",
}
CONFIG_EXTENSIONS = {".toml", ".json", ".yaml", ".yml", ".ini", ".cfg", ".lock"}
DOC_EXTENSIONS = {".md", ".rst"}
DOC_PREFIXES = ("README", "LICENSE", "CHANGELOG", "CONTRIBUTING", "GLOSSARY")
CONFIG_NAMES = {"Makefile", "Dockerfile"}


def classify(path: str) -> str:
    """Return the category of a repo-relative POSIX path."""
    parts = path.split("/")
    name = parts[-1]
    lower = name.lower()

    if "fixtures" in parts[:-1] or "fixture" in lower:
        return "fixtures"
    if (
        "tests" in parts[:-1]
        or "__tests__" in parts[:-1]
        or lower.startswith("test_")
        or any(lower.endswith(f"_test{ext}") for ext in SOURCE_EXTENSIONS | CONFIG_EXTENSIONS)
        or ".test." in lower
        or ".spec." in lower
    ):
        return "tests"
    if (
        "docs" in parts[:-1]
        or name.endswith(".md")
        or name.endswith(".rst")
        or name.startswith(DOC_PREFIXES)
    ):
        return "docs"
    suffix = Path(name).suffix
    if suffix in SOURCE_EXTENSIONS:
        return "source"
    if suffix in CONFIG_EXTENSIONS or name in CONFIG_NAMES:
        return "config"
    return "unknown"


def count_lines(data: bytes) -> int:
    return len(data.decode("utf-8", errors="replace").splitlines())


def run_git(args: list[str], cwd: Path) -> subprocess.CompletedProcess:
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True)


def changed_paths(repo: Path, base: str) -> dict[str, str]:
    """Map path -> status for working-tree changes and untracked files."""
    diff = run_git(["diff", "--name-status", "--no-renames", "-z", base, "--"], repo)
    if diff.returncode != 0:
        raise RuntimeError(
            diff.stderr.decode("utf-8", errors="replace").strip() or "git diff failed"
        )
    tokens = diff.stdout.split(b"\0")
    changes: dict[str, str] = {}
    for index in range(0, len(tokens) - 1, 2):
        status = tokens[index].decode("utf-8", errors="replace")
        path = tokens[index + 1].decode("utf-8", errors="replace")
        if path:
            changes[path] = status
    untracked = run_git(["ls-files", "--others", "--exclude-standard", "-z"], repo)
    if untracked.returncode != 0:
        raise RuntimeError(
            untracked.stderr.decode("utf-8", errors="replace").strip()
            or "git ls-files failed"
        )
    for token in untracked.stdout.split(b"\0"):
        if token:
            changes.setdefault(token.decode("utf-8", errors="replace"), "untracked")
    return changes


def old_bytes(repo: Path, base: str, path: str) -> bytes:
    shown = run_git(["show", f"{base}:{path}"], repo)
    return shown.stdout if shown.returncode == 0 else b""


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--base",
        required=True,
        help="git revision to compare the working tree against",
    )
    args = parser.parse_args()
    cwd = Path.cwd()

    inside = run_git(["rev-parse", "--is-inside-work-tree"], cwd)
    if inside.returncode != 0 or inside.stdout.strip() != b"true":
        print(f"error: not inside a git work tree: {cwd}", file=sys.stderr)
        return 1
    toplevel = run_git(["rev-parse", "--show-toplevel"], cwd)
    if toplevel.returncode != 0:
        print("error: cannot resolve the git work tree root", file=sys.stderr)
        return 1
    repo = Path(toplevel.stdout.decode("utf-8", errors="replace").strip())

    verified = run_git(
        ["rev-parse", "--verify", "--quiet", f"{args.base}^{{commit}}"], repo
    )
    if verified.returncode != 0:
        print(f"error: invalid base revision: {args.base}", file=sys.stderr)
        return 1
    base_commit = verified.stdout.decode().strip()

    try:
        changes = changed_paths(repo, base_commit)
    except RuntimeError as failure:
        print(f"error: git read failed: {failure}", file=sys.stderr)
        return 1
    rows: list[dict[str, object]] = []
    for path in sorted(changes):
        status = changes[path]
        old = 0 if status in ("A", "untracked") else count_lines(old_bytes(repo, base_commit, path))
        if status == "D":
            new = 0
        else:
            target = repo / path
            new = count_lines(target.read_bytes()) if target.is_file() else 0
        rows.append(
            {
                "path": path,
                "status": status,
                "category": classify(path),
                "old": old,
                "new": new,
                "delta": new - old,
            }
        )

    print(f"base: {args.base} ({base_commit[:12]})")
    print(f"mode: working tree (tracked changes and non-ignored untracked files)")
    print(f"changed files: {len(rows)}")
    print()
    if rows:
        path_width = max(len("PATH"), *(len(str(row["path"])) for row in rows))
        print(
            f"{'PATH':<{path_width}}  {'STATUS':<9}  {'CLASS':<8}  {'OLD':>7}  {'NEW':>7}  {'DELTA':>7}"
        )
        for row in rows:
            print(
                f"{row['path']:<{path_width}}  {row['status']:<9}  {row['category']:<8}  "
                f"{row['old']:>7}  {row['new']:>7}  {row['delta']:+7d}"
            )
        print()

    totals: dict[str, dict[str, int]] = {
        category: {"files": 0, "old": 0, "new": 0, "delta": 0}
        for category in CATEGORY_ORDER
    }
    for row in rows:
        bucket = totals[str(row["category"])]
        bucket["files"] += 1
        bucket["old"] += int(row["old"])
        bucket["new"] += int(row["new"])
        bucket["delta"] += int(row["delta"])

    print("Totals by category:")
    for category in CATEGORY_ORDER:
        bucket = totals[category]
        print(
            f"  {category:<8}  files={bucket['files']:<3}  "
            f"old={bucket['old']:<7}  new={bucket['new']:<7}  delta={bucket['delta']:+d}"
        )
    total_old = sum(bucket["old"] for bucket in totals.values())
    total_new = sum(bucket["new"] for bucket in totals.values())
    net = total_new - total_old
    print(f"Total: old={total_old} new={total_new} delta={net:+d}")

    grew = sum(int(row["delta"]) for row in rows if int(row["delta"]) > 0)
    shrank = -sum(int(row["delta"]) for row in rows if int(row["delta"]) < 0)
    if net == 0 and grew > 0 and shrank > 0:
        shape = f"pure move (net-neutral; +{grew} and -{shrank} across files)"
    elif net > 0:
        shape = f"growth (+{net} lines)"
    elif net < 0:
        shape = f"shrink ({net} lines)"
    else:
        shape = "no net change"
    print(f"Change shape: {shape}")

    unknown = [str(row["path"]) for row in rows if row["category"] == "unknown"]
    if unknown:
        print(f"Unknown paths ({len(unknown)}):")
        for path in unknown:
            print(f"  - {path}")
    else:
        print("Unknown paths: none")
    return 0


if __name__ == "__main__":
    sys.exit(main())
