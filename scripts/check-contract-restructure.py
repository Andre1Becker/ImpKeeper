#!/usr/bin/env python3
"""Check that restructuring a contract document lost no contract fact.

Compares the contract file at a base git revision with the restructured
working-tree file plus the documents that now own the moved facts (the
contract changelog and the package contracts). Every fact extracted from the
old text must appear verbatim in at least one of the new documents:

* every inline-code token (identifiers, labels, event types, signatures,
  migration and fixture paths, version literals),
* every relative Markdown link target (ADRs, other contracts, evidence),
* every migration file name.

A version literal such as `ORCHESTRATOR_CONTRACT_VERSION = 30` is also
satisfied by a changelog table row that starts with `| 30 |` when the
constant is passed with --version-table.

Inbound anchors from the rest of the repository into the restructured file
must still resolve to a heading of the new file.

Usage (stdlib only):
  python3 scripts/check-contract-restructure.py \
      --base <git-rev> --contract docs/contracts/orchestrator-contracts.md \
      --owner docs/contracts/changelog/orchestrator-contracts.md \
      --owner docs/contracts/quota-failover-contracts.md ... \
      --version-table ORCHESTRATOR_CONTRACT_VERSION=docs/contracts/changelog/orchestrator-contracts.md

Exit status 0 when nothing is missing, 1 otherwise.
"""

from __future__ import annotations

import argparse
import posixpath
import re
import subprocess
import sys
from pathlib import Path

CODE = re.compile(r"`([^`\n]+)`")
LINK = re.compile(r"\]\(([^)\s#]+)(?:#[^)\s]*)?\)")
MIGRATION = re.compile(r"\b\d{4}_[a-z0-9_]+\.sql\b")
VERSION_LITERAL = re.compile(r"^([A-Z][A-Z0-9_]*_VERSION) = (\d+)$")
SECTION = re.compile(r"^#{1,6} ")


def git_show(rev: str, path: str) -> str:
    return subprocess.run(
        ["git", "show", f"{rev}:{path}"], check=True, capture_output=True, text=True
    ).stdout


def slug(heading: str) -> str:
    return re.sub(r"[^\w\s-]", "", heading.strip().lower()).replace(" ", "-")


def heading_slugs(text: str) -> set[str]:
    seen: dict[str, int] = {}
    out: set[str] = set()
    fenced = False
    for line in text.splitlines():
        if line.startswith("```"):
            fenced = not fenced
            continue
        if fenced or not SECTION.match(line):
            continue
        base = slug(line.lstrip("#"))
        n = seen.get(base, 0)
        out.add(base if n == 0 else f"{base}-{n}")
        seen[base] = n + 1
    return out


def facts_by_section(text: str, source_dir: str) -> dict[str, set[tuple[str, str]]]:
    """Map each heading of the old file to the facts stated below it."""
    sections: dict[str, set[tuple[str, str]]] = {}
    current = "(preamble)"
    for line in text.splitlines():
        if SECTION.match(line):
            current = line.lstrip("# ").strip()
            sections.setdefault(current, set())
            continue
        bucket = sections.setdefault(current, set())
        for token in CODE.findall(line):
            bucket.add(("code", token))
        for target in LINK.findall(line):
            if "://" in target:
                bucket.add(("link", target))
                continue
            resolved = posixpath.normpath(posixpath.join(source_dir, target))
            bucket.add(("link", resolved))
        for name in MIGRATION.findall(line):
            bucket.add(("migration", name))
    return sections


def resolved_links(path: str, text: str) -> set[str]:
    base = posixpath.dirname(path)
    out: set[str] = set()
    for target in LINK.findall(text):
        out.add(target if "://" in target else posixpath.normpath(posixpath.join(base, target)))
    return out


def inbound_anchors(contract: str) -> list[tuple[str, str]]:
    name = posixpath.basename(contract)
    result = subprocess.run(
        ["git", "grep", "-n", "-E", rf"{re.escape(name)}#[A-Za-z0-9_-]+"],
        capture_output=True,
        text=True,
    ).stdout
    hits = []
    for line in result.splitlines():
        where = line.split(":", 2)
        if where[0] == contract:
            continue
        for anchor in re.findall(rf"{re.escape(name)}#([A-Za-z0-9_-]+)", line):
            hits.append((f"{where[0]}:{where[1]}", anchor))
    return hits


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--base", required=True, help="git revision of the old contract text")
    parser.add_argument("--contract", required=True, help="repo-relative contract path")
    parser.add_argument("--owner", action="append", default=[], help="document that now owns moved facts")
    parser.add_argument(
        "--version-table",
        action="append",
        default=[],
        metavar="CONSTANT=FILE",
        help="changelog whose '| N |' rows satisfy 'CONSTANT = N'",
    )
    args = parser.parse_args()

    old = git_show(args.base, args.contract)
    new_paths = [args.contract, *args.owner]
    new_texts = {p: Path(p).read_text(encoding="utf-8") for p in new_paths}
    corpus = "\n".join(new_texts.values())
    links = set().union(*(resolved_links(p, t) for p, t in new_texts.items()))

    tables: dict[str, set[str]] = {}
    for spec in args.version_table:
        constant, _, file = spec.partition("=")
        rows = re.findall(r"^\|\s*(\d+)\s*\|", Path(file).read_text(encoding="utf-8"), re.M)
        tables[constant] = set(rows)

    missing: dict[str, list[str]] = {}
    total = 0
    for section, facts in facts_by_section(old, posixpath.dirname(args.contract)).items():
        for kind, value in sorted(facts):
            total += 1
            if kind == "link":
                ok = value in links
            else:
                ok = value in corpus
                literal = VERSION_LITERAL.match(value) if kind == "code" else None
                if not ok and literal and literal.group(1) in tables:
                    ok = literal.group(2) in tables[literal.group(1)]
            if not ok:
                missing.setdefault(section, []).append(f"{kind}: {value}")

    slugs = heading_slugs(new_texts[args.contract])
    broken = [(where, a) for where, a in inbound_anchors(args.contract) if a not in slugs]

    old_bytes, new_bytes = len(old.encode()), len(new_texts[args.contract].encode())
    print(f"facts checked: {total}; sections: {len(facts_by_section(old, '.'))}")
    print(f"contract bytes: {old_bytes} -> {new_bytes} ({100 * new_bytes // max(old_bytes, 1)} %)")
    for section, items in missing.items():
        print(f"MISSING in '{section}':")
        for item in items:
            print(f"  - {item}")
    for where, anchor in broken:
        print(f"BROKEN inbound anchor {where} -> #{anchor}")
    if missing or broken:
        print(f"FAIL: {sum(map(len, missing.values()))} missing facts, {len(broken)} broken anchors")
        return 1
    print("OK: every fact of the old contract is stated in the new document set")
    return 0


if __name__ == "__main__":
    sys.exit(main())
