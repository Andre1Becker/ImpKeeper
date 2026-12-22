# ADR 0116 — Contract document format: current state, changelog and cross-package references

- Status: accepted 2026-12-22 under the standing owner approval (owner request to review and slim the contract documents; pilot applied to the orchestrator contract)
- Decision scope: the document format of `docs/contracts/*.md`, the per-contract changelog directory `docs/contracts/changelog/`, the fact-preservation check `scripts/check-contract-restructure.py` and the pilot restructure of the [orchestrator contract](../contracts/orchestrator-contracts.md); no code, contract version constant, schema or behaviour changes

## Context

The contract documents total about 900 KB across 24 files. The largest, `orchestrator-contracts.md`, had grown to 170 KB because every slice appended a `Contract N` section and extended a single status line that chained twenty earlier versions ("…which extended the version N contract…", 11.8 KB in one line). From version 13 on, most of the appended sections restated contracts owned by WP06–WP09 (quota/failover, context engine, project knowledge, extensions), so every package slice grew two documents. The same history is already recorded in the ADRs, in `docs/packages/evidence/*-slices.md` and in Git. Agents that load a contract to work on one section paid for the whole history, and reviewers could not see the current rule without reading the change log.

## Decision

- A contract document states only the current contract. It opens with a short field table (contract constants, SQLite schema where relevant, owning package, latest change with ADR, links to the changelog, the slice evidence and this ADR), then a scope section, then sections by topic. A slice that changes the contract edits the affected topic section; it does not append a per-version section or extend the status line.
- Version history moves to `docs/contracts/changelog/<contract-file-name>.md`: one table row per version with date, ADR, one-line change, implementing commit, schema, new migration, affected package contract version and new event type. The pre-restructure text stays reachable through a pinned Git permalink in the changelog instead of a verbatim copy under `docs/archive/`, because ADRs, slice evidence and Git already preserve it and a second copy would keep the size in the repository.
- A contract does not restate another package's contract. Integration with a contract owned by another package is listed in a `Cross-package integration` section: a table naming the package contract, its current version constant, the integrating versions and the orchestrator or storage modules, plus short bullets for facts that only the integrating side owns (composed call paths, boundary crossings, upgrade defaults, fixtures).
- Before a restructure is committed, `scripts/check-contract-restructure.py` must pass. It extracts every inline-code token, relative link target and migration file name from the contract at the base revision and requires each to appear in the restructured contract, its changelog or the named owning package contracts (a version literal is also satisfied by a changelog row for that version), and it requires every inbound `<contract>.md#anchor` link in the repository to resolve to a heading of the new file.
- Rollout: the orchestrator contract is the pilot. The remaining large contracts (`interface`, `runner`, `extension`, `quota-failover`, `live-smoke`) follow in separate docs-only slices with the same check; verification lists (test inventories, CI command lists) move to the slice evidence files as part of those slices.

## Consequences

- `orchestrator-contracts.md` shrinks from 170,118 to 99,917 bytes (−41 %) and its longest line from 11,829 to 3,131 characters (an unchanged orchestrator-owned paragraph); the 2,057 facts of the old text pass the check, and the only inbound anchor (`#fixture-delegation-boundary`) still resolves.
- Orchestrator-owned sections (lifecycle, queue and leases, steering, recovery, delegation, conflicts, loop detection, triggers, emergency stop, drift detection, failover handover integration, fixture scenarios, limitations) keep their text verbatim in the pilot; splitting their long paragraphs into shorter bullets is a later, separately reviewed step because it rewrites normative wording.
- Slice briefs that touch a contract now name the topic section to update and the changelog row to add; reviewers compare the topic section diff instead of a new appended block.
- Residual risk: the check proves that identifiers, labels, links and migrations survive, not that every prose rule survives. Removed prose is limited to restatements of package contracts whose identifiers the check found in the owning contract; the Git permalink keeps the old wording for comparison.

## Alternatives rejected

- Keeping the append-only format and only reflowing the status line: removes 12 KB but leaves the duplicated package contracts and the per-slice growth.
- Archiving the full old text under `docs/archive/`: duplicates 170 KB that Git, the ADRs and the slice evidence already hold, and the archive would still be found by repository searches.
- Splitting the orchestrator contract into one file per topic now: changes many inbound links at once; the field table and topic sections give most of the benefit first, and a split can follow if a topic still dominates.
