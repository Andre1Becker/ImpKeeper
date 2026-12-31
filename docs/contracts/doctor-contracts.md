# Installation doctor contracts (WP01)

Read-only, offline installation doctor `impkeeper doctor` (Round 23 Q285–Q289, [Round 23](../round-23-decisions.md)). Contract version 1 (`DOCTOR_CONTRACT_VERSION = 1` in `impkeeper-core`).

## CLI surface

`impkeeper doctor --db <path> [--data-dir <path>] [--ui-dir <path>] [--json] [--strict] [--canary <value>]...`

- `--db <path>` (required): installation SQLite database, inspected read-only.
- `--data-dir <path>` (optional): installation data directory; defaults to the database's parent directory.
- `--ui-dir <path>` (optional): served web UI bundle directory, inspected read-only under the same bundle rules as `impkeeper serve --api-ui-dir`; when omitted `doctor.asset_compatibility` is `info` and skipped.
- `--json`: print the versioned JSON report on stdout instead of human-readable text.
- `--strict`: treat `warn` findings as failure for the exit code (the report carries `strict: true`).
- `--canary <value>` (optional, repeatable): canary value scanned across the data directory; at most 16 values of at most 256 characters each; values are never printed in output, errors or remediation hints.
- No `--fix`, no `--live`, no service or port probe, no provider call, no network access, no write, no migration and no directory or permission change. Unknown flags fail argument parsing.
- Built-in checks compiled into the CLI only; extension-contributed check code is never executed (Q289).

The [product API route](product-api-contracts.md#get-apiv1doctor-contract-version-28) runs this command with `--json` and publishes the report without `detail`; that does not change contract version 1.

## Read-only guarantee

- The database is never opened in write mode. A `--db` symlink is resolved before any side file is probed or opened.
- Without a pending write-ahead log or rollback journal the resolved database is opened through the SQLite `immutable=1` URI with `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only = ON`, so SQLite creates no `-shm`/`-wal` side files in the data directory.
- With a non-empty `<db>-wal` or `<db>-journal` file next to the resolved database, the database and that side file are copied into a private temporary directory outside the data directory and inspected there; SQLite WAL recovery or hot-journal rollback runs on the disposable copy only. The temporary copy is released before the canary scan starts and removed when the command ends. The installation directory is not modified in either path. Without a temporary directory outside the data directory the database checks fail with reason `snapshot_unavailable`.
- The doctor expects no concurrent writer on the installation database (offline check): the snapshot copy is not atomic against a live writer and a hot-journal recovery is only performed on the copy.
- The audit chain is verified over the read-only connection (`impkeeper_security::audit::verify_chain_read_only`); `AuditLog::open` (which applies migrations) is not used.
- The setup-recorded vault, passphrase and token files are inspected by metadata only.
- The canary scan resolves the data directory before walking it, reads files only, skips symlink entries and reports file paths only.
- Missing databases or files are never created.

## Report contract (JSON)

One JSON object on stdout (single line):

- `contract_version`: `1` (u32).
- `strict`: boolean, the effective `--strict` flag.
- `passed`: boolean, `true` exactly when the exit code is 0.
- `summary`: object with counts `ok`, `info`, `warn`, `fail` covering every check (their sum equals `checks.len()`).
- `checks`: array in the fixed order below; each entry has `id` (stable string), `severity` (`ok`, `info`, `warn`, `fail`), `message` (human sentence), `detail` (object, always present, check-specific metadata) and `remediation` (string, present for every `warn` and `fail`, omitted for `ok` and `info`).

## Human output contract

First line `impkeeper doctor (contract v1)`, then one line per check `<severity> <check id> <message>`, a line `     remediation: <hint>` directly under every `warn`/`fail`, and a final line `summary: ok=<n> info=<n> warn=<n> fail=<n> strict=<bool> passed|failed`.

## Exit codes

- `0` when no check is `fail` and (`--strict` is not set or no check is `warn`).
- `1` when any check is `fail`, or when `--strict` is set and any check is `warn` (also on an internal serialization failure).
- Argument parsing errors use the CLI's clap exit code (non-zero).

## Output redaction

Output (human, JSON, stderr and error text) never contains secret, token or canary values; canary findings list file paths only, and invalid `--canary` configuration is reported without echoing the value.

## Check IDs, v1 (fixed order)

| Order | Check ID | Severities | Detail keys | Remediation |
|---|---|---|---|---|
| 1 | `doctor.binary_version` | `ok` | `name`, `version`, `contract_version` | — |
| 2 | `doctor.data_directory` | `ok`, `warn` (unix group/other permission bits set), `fail` (missing or not a directory) | `path`, `exists`, `mode` (unix four-digit octal, when a directory exists) | `chmod 700 '<dir>'` for wide permissions; create the directory and run `impkeeper migrate` when missing |
| 3 | `doctor.schema_migrations` | `ok`, `fail` (`schema_migrations` table missing, pending migrations computed from the applied-version set, schema newer than the binary, database missing/unreadable/not a SQLite database) | `schema_version`, `expected_schema_version`, `pending_migrations` (`[{version, name}]` for applied versions missing from `schema_migrations`), `reason` on unreadable input | `impkeeper migrate --db <path>` for missing or unmigrated databases; upgrade the binary for a newer schema; restore from backup otherwise |
| 4 | `doctor.sqlite_integrity` | `ok`, `fail` | `quick_check` (`ok` on success, `problems` with `rows` (first five `PRAGMA quick_check` rows) and `row_count` on problems), `reason` on unreadable input | restore from backup and verify with `impkeeper audit-verify --db <path>`; `impkeeper migrate --db <path>` when the database is missing |
| 5 | `doctor.audit_chain` | `ok`, `fail` (missing table, broken chain with `broken_at_seq`, unreadable log) | `entries`, `head_hash` on success; `broken_at_seq` or `reason` on failure | `impkeeper migrate --db <path>` for a missing table; `impkeeper audit-verify --db <path>` otherwise |
| 6 | `doctor.live_call_guard` | `ok` (live calls disabled, with the fixed denial label), `warn` (live calls authorized in the environment) | `live_calls_disabled`, `label` or `route_count` | unset `IMPKEEPER_ALLOW_LIVE_CALLS` and `IMPKEEPER_LIVE_ROUTES` (default CI guard: `impkeeper assert-live-calls-disabled`) |
| 7 | `doctor.canary_scan` | `info` (no canary configured, scan skipped), `ok` (clean scan), `fail` (canary found, invalid configuration, unreadable or missing data directory) | `canaries_configured`, plus `files_scanned` and `findings` (paths) on `ok`/`fail`, `reason` on configuration, directory or I/O failure | remove or redact the listed files and rotate the exposed secret; pass valid `--canary` values; check data-directory permissions |
| 8 | `doctor.setup` | `warn` (`setup.incomplete`: setup not started, steps missing or not activated), `ok` (activated), `fail` (database or record unreadable) | `state` (`not_started`, `partial`, `activated`), `missing_steps`; `reason` on failure. The recorded files are not checked | `impkeeper setup --db <path> --audit-db <audit>` when incomplete; database remediation on failure |
| 9 | `doctor.vault` | `info` (no setup vault step, or passphrase file absent), `ok`, `warn` (passphrase file wider than owner-only, foreign, not a regular file, not owner-readable, hard-linked or larger than the passphrase readers accept, 514 bytes), `fail` (vault file missing, not a regular file, group/other bits or not owner-readable, foreign owner, hard link, oversize, untrusted parent directory; setup record unreadable or without absolute paths) | `state` (`not_recorded`, `recorded`), `path`, `issues`, `mode` (when the file exists); `reason` when the record cannot be used | restore the vault file from backup, `chmod 600` on the vault and passphrase files, remove group/other write access from the directory |
| 10 | `doctor.owner_auth` | `info` (no owner-authentication step), `ok`, `warn` (token file missing, group/other bits, foreign owner or hard link), `fail` (not a regular file, not owner-readable, size outside the token bounds, record unreadable or invalid) | as `doctor.vault`, for the enrollment token file | `chmod 600`; `impkeeper enrollment issue --token-file <path>` for a missing or invalid file |
| 11 | `doctor.provider_routes` | `info` (setup recorded no provider), `ok`, `warn` (route file wider than owner-only or foreign), `fail` (route file missing, not a regular file or invalid; a referenced file missing or not a regular file; a vault, passphrase, capability or CA file without the owner-read bit; two referenced paths are one file; record unreadable or invalid) | as `doctor.vault`, for the route file; `issues` names the failing route fields | restore the route file and the files it names; `setup` never replaces a route file |
| 12 | `doctor.provider_consent` | `info` (setup recorded no provider), `ok` (every route and failover model is catalogued with enabled consent), `warn` (consent missing or declined, or registry schema not current), `fail` (route or registry unreadable, record unreadable or invalid) | `state`, `models`, `consented`; `reason` on unreadable input | `impkeeper provider-consent list --capability-db <path>`; for a registry schema that is not current, `impkeeper serve` or `impkeeper run` with `--provider-route <route file>` (keeps the journal mode). Never `impkeeper migrate`, which switches the registry to WAL, a mode this check refuses |
| 13 | `doctor.emergency_stop` | `ok` (not active), `warn` (active, or the database predates migration 12), `fail` (database or state unreadable, tables missing although migration 12 is recorded) | `state` (`released`, `active`, `unavailable`), `stop_epoch`; `reason` on failure | review the stop report before an owner release; `impkeeper migrate --db <path>`; database remediation on failure |
| 14 | `doctor.extension_integrity` | `info` (database predates migration 26, `state: not_recorded`), `ok`, `fail` (database or table unreadable/missing, or a recorded install, cache rendition or lock revision check fails) | `installs`, `cache_entries`, `lock_revisions`, `issue_count`, `issues` (failing record check labels), `subjects` (`id@version` of up to eight affected records); `reason` on unreadable input, `missing_tables` on a missing table | restore the installation database from backup; stored extension records must match their digests (`extension_integrity_mismatch` refuses a tampered package); `impkeeper migrate --db <path>` for a missing table |
| 15 | `doctor.fts5` | `ok`, `fail` (`table_missing`, `not_fts5`, `shadow_tables_missing`, `row_mismatch`, `knowledge_schema`, `unreadable`) | `events`, `indexed_events`, `knowledge_schema` (`exact`, `absent`, `not_current` before schema 50) on success; `reason` on failure, plus `events`, `indexed_events` on `row_mismatch` and `missing_tables` on `shadow_tables_missing` | restore the installation database from backup; `impkeeper migrate --db <path>` when `events_fts` is missing. No index rebuild exists |
| 16 | `doctor.workers_mcp` | `info` (database predates migration 28, `state: not_recorded`), `ok`, `fail` (database or table unreadable/missing, or a worker-run, MCP server or MCP history record check fails) | `worker_runs`, `mcp_servers`, `registered_servers`, `issue_count`, `issues`, `subjects` (bounded as in 14); `reason` on unreadable input, `missing_tables` on a missing table | restore the installation database from backup; worker and MCP records must match the installed manifest and file inventory (the runtime refuses mismatches with `extension_worker_*` and `extension_mcp_*` labels) |
| 17 | `doctor.asset_compatibility` | `info` (no `--ui-dir` given, check skipped), `ok`, `fail` (`ui_dir_missing`, `bundle_invalid` (the bundle would be refused by `impkeeper serve --api-ui-dir`), `asset_missing` (index.html references bundle assets that are absent)) | `ui_dir`, `assets_checked`; `reason` on `ui_dir_missing`/`bundle_invalid`, `missing` on `asset_missing` | rebuild the web UI bundle (`cd ui && npm run build`) and pass the directory with `--ui-dir` and `impkeeper serve --api-ui-dir`; keep it a real directory of regular files with no symlinks |

Checks 9–12 look only at files the setup record names (for 11 and 12 the route file and what it names). They report metadata: the vault, passphrase, credential and token files are never opened, so content, passphrase fit and token validity are not checked. Check 11 reads the route file and check 12 reads the capability registry, read-only and without migrating it. Check 12 tells a registry schema that is not current from an unreadable registry by the `RegistryError::Migration` message `registry schema is not current`; a wording change there must update the check. Token stores (subscription OAuth, enrollment, sessions, grants) and route files passed only on a command line are not covered.

Checks 14–16 read stored extension, FTS5 and worker/MCP records only. Check 14 does not recompute an install's package integrity digest (free-text manifest fields are stored redacted, `crates/impkeeper-storage/src/extensions.rs`); it verifies record identity, permission digests, inventories and the exact cache-rendition and lock-revision digests. Check 16 never spawns a worker, calls an MCP server or re-evaluates review/activation state. Check 17 runs only with `--ui-dir` (CLI-only; the product API route and the `setup` closing run report `info`), validates the bundle with the `impkeeper serve --api-ui-dir` loader and checks that every local asset referenced by `index.html` exists in the bundle; no bundle carries a UI-contract or product API contract version, so no version compatibility is claimed.

## Check ownership

WP01 owns the command, this versioned report contract and the core checks above. Checks 9–13 were appended for beta S7 ([WP01 slice 16](../packages/evidence/WP01/records-07.md#slice-16--remaining-read-only-doctor-coverage-beta-s7)). Checks 14–17 were appended for beta U10 ([WP01 records 10](../packages/evidence/WP01/records-10.md#slice-proposal--u10-read-only-doctor-checks-for-extension-integrity-fts5-workersmcp-and-asset-compatibility-beta-u10); [ADR 0217](../adr/0217-wp01-doctor-extension-fts5-workers-asset-checks.md)). Owning packages append their checks when touched (WP02 further security state, WP03 token-store metadata, WP05 durable task state, WP06 circuit-breaker and quota state, WP08 remaining knowledge state, WP09 provenance/registry records, WP12/WP13 asset version binding) and WP15 adds release and degraded-mode checks (Round 23 Q285). Later check IDs are appended to this contract's check list without renaming or renumbering existing IDs; a breaking report change increments `DOCTOR_CONTRACT_VERSION`.
