# ADR 0217 — Read-only doctor checks for extension records, FTS5, workers/MCP and the served web UI bundle

- Status: proposed (standing owner approval for beta U10; fixture evidence only)
- Decision scope: WP01 lead with WP09/WP13 mirrors; doctor contract v1 check table rows 14–17 and optional `--ui-dir`; product API 32, SQLite schema 51, extension/knowledge/interface contracts unchanged

## Context

The beta [U10 row](../work-plan/beta-workbench.md) requires complete doctor checks for extension integrity, FTS5, workers/MCP and asset compatibility so that a broken installation fails with actionable diagnostics. Doctor contract v1 ([doctor-contracts.md](../contracts/doctor-contracts.md)) fixes 13 checks over the state database and setup-recorded files; later checks are appended without renaming, and the report shape stays version 1.

The record surfaces exist but no doctor check reads them:

- Extension installs store the (redacted) manifest, digests and file inventory (`migrations/0026_extensions.sql:7-46`); the offline cache stores a redacted rendition with `rendition_digest` (`migrations/0027_extension_lockfile.sql:6-39`, `crates/impkeeper-storage/src/extensions.rs:1539-1558`); lock revisions store `lock_json` and `revision_digest` (`migrations/0027_extension_lockfile.sql:41-55`). Install free-text fields are stored redacted (`extensions.rs:1302-1350`) while the package `integrity_digest` was computed over the original manifest, so an install's package digest is **not** recomputable from stored rows. Cache rendition and lock revision digests are exact.
- `events_fts` is the only FTS5 virtual table (`migrations/0001_foundation.sql:71-76`), written and pruned with events (`crates/impkeeper-storage/src/db.rs:588-608,1596-1601`). Knowledge has no FTS5 table; it has a strict schema guard (`crates/impkeeper-storage/src/knowledge.rs:227-284`).
- Worker-run and MCP server records (`migrations/0028_extension_workers.sql:6-113`) are validated against the install manifest, inventory, permission digest, transport and timeout at write time (`extensions.rs:5464-5631`, `crates/impkeeper-extensions/src/worker.rs:170-237,473-499`), and project deletion removes them with the project's installs (`extensions.rs:6030-6168`).
- The served web UI bundle is loaded fail-closed by `serve --api-ui-dir` (`crates/impkeeper-security/src/web_ui.rs:141-160`, `crates/impkeeper-cli/src/serve.rs:539-542`). The bundle directory is not recorded in the database or setup record; the bundle carries no contract-version manifest and the loader refuses `.json` assets (`web_ui.rs:61-74`); the desktop wrapper embeds the same build at build time (`ui/apps/desktop/src-tauri/tauri.conf.json:7`).

## Decision

- Append four checks to doctor contract v1 in this order: `doctor.extension_integrity`, `doctor.fts5`, `doctor.workers_mcp`, `doctor.asset_compatibility`. `DOCTOR_CONTRACT_VERSION` stays 1; the product API doctor route projects them unchanged (17 checks, under the 32-check bound) and stays CLI-stable.
- `doctor.extension_integrity` verifies stored records only: for every install the manifest parse/identity, permission digest, file inventory validity, file count, declared entry points and skill `SKILL.md` inventory; for every cache entry the manifest/permission digest, inventory validity, file count, exact `rendition_digest` and body rules; for every lock revision the lockfile parse, exact `revision_digest` and dependency closure. It does not recompute the install package `integrity_digest` (impossible from redacted rows) and does not repair anything; tampered packages remain refused at load/reproduce time (`extension_integrity_mismatch`).
- `doctor.fts5` asserts `events_fts` presence, FTS5 definition, all five FTS5 shadow tables, `events`/`events_fts` row-count parity and reports the read-only knowledge schema state (`exact`, `absent`, or not evaluated before schema 50); a drifted knowledge schema fails with `knowledge_schema`. No index rebuild exists (`--fix` is a non-goal).
- `doctor.workers_mcp` is record-only: it verifies every worker run and registered MCP server against the install row, manifest, file inventory, permission digest, transport and timeout, and reports orphaned MCP health/call rows. It never spawns a worker, calls an MCP server, opens a socket or re-evaluates review/activation state (runtime refusals cover that).
- `doctor.asset_compatibility` adds an optional `--ui-dir <path>` argument with the same bundle meaning as `serve --api-ui-dir`; without it the check is `info` and skipped (the default run used by the product API route and the `setup` closing report stays unchanged). With it, the check runs `WebUiBundle::load` read-only and verifies every local `src`/`href` reference in `index.html` resolves to an asset inside the bundle. It claims no UI-contract-version or product API compatibility: no bundle manifest exists and the loader refuses `.json`; the desktop wrapper check stays open.

## Consequences

- A broken installation with tampered extension records, a drifted or missing FTS5 index, dangling or mismatched worker/MCP records or a refused/incomplete web UI bundle fails with a stable check ID, detail object and actionable remedy, without writes, network, vault unlock or worker execution.
- The record checks can detect tampering of stored digests, inventories and exact cache/lock digests; they cannot prove an installed package's original package digest because free text is stored redacted, so runtime digest refusal stays authoritative for package content.
- Asset compatibility is recorded partial: bundle validity and index-reachable assets are proven with fixtures; a version binding needs an accepted bundle manifest (and a loader change to allow it), and the desktop wrapper stays a build-time concern.
- Beta U10 is recorded partial; no product API, schema, migration, contract version or dependency changes.
