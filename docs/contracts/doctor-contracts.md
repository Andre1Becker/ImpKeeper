# Installation doctor contracts (WP01)

Read-only, offline installation doctor `impkeeper doctor` (Round 23 Q285–Q289, [Round 23](../round-23-decisions.md)). Contract version 1 (`DOCTOR_CONTRACT_VERSION = 1` in `impkeeper-core`).

## CLI surface

`impkeeper doctor --db <path> [--data-dir <path>] [--json] [--strict] [--canary <value>]...`

- `--db <path>` (required): installation SQLite database, inspected read-only.
- `--data-dir <path>` (optional): installation data directory; defaults to the database's parent directory.
- `--json`: print the versioned JSON report on stdout instead of human-readable text.
- `--strict`: treat `warn` findings as failure for the exit code (the report carries `strict: true`).
- `--canary <value>` (optional, repeatable): canary value scanned across the data directory; at most 16 values of at most 256 characters each; values are never printed in output, errors or remediation hints.
- No `--fix`, no `--live`, no service or port probe, no provider call, no network access, no write, no migration and no directory or permission change. Unknown flags fail argument parsing.
- Built-in checks compiled into the CLI only; extension-contributed check code is never executed (Q289).

## Read-only guarantee

- The database is never opened in write mode. A `--db` symlink is resolved before any side file is probed or opened.
- Without a pending write-ahead log or rollback journal the resolved database is opened through the SQLite `immutable=1` URI with `SQLITE_OPEN_READ_ONLY` and `PRAGMA query_only = ON`, so SQLite creates no `-shm`/`-wal` side files in the data directory.
- With a non-empty `<db>-wal` or `<db>-journal` file next to the resolved database, the database and that side file are copied into a private temporary directory outside the data directory and inspected there; SQLite WAL recovery or hot-journal rollback runs on the disposable copy only. The temporary copy is released before the canary scan starts and removed when the command ends. The installation directory is not modified in either path. Without a temporary directory outside the data directory the database checks fail with reason `snapshot_unavailable`.
- The doctor expects no concurrent writer on the installation database (offline check): the snapshot copy is not atomic against a live writer and a hot-journal recovery is only performed on the copy.
- The audit chain is verified over the read-only connection (`impkeeper_security::audit::verify_chain_read_only`); `AuditLog::open` (which applies migrations) is not used.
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

## Check IDs, v1 (WP01 core checks, fixed order)

| Order | Check ID | Severities | Detail keys | Remediation |
|---|---|---|---|---|
| 1 | `doctor.binary_version` | `ok` | `name`, `version`, `contract_version` | — |
| 2 | `doctor.data_directory` | `ok`, `warn` (unix group/other permission bits set), `fail` (missing or not a directory) | `path`, `exists`, `mode` (unix four-digit octal, when a directory exists) | `chmod 700 '<dir>'` for wide permissions; create the directory and run `impkeeper migrate` when missing |
| 3 | `doctor.schema_migrations` | `ok`, `fail` (`schema_migrations` table missing, pending migrations computed from the applied-version set, schema newer than the binary, database missing/unreadable/not a SQLite database) | `schema_version`, `expected_schema_version`, `pending_migrations` (`[{version, name}]` for applied versions missing from `schema_migrations`), `reason` on unreadable input | `impkeeper migrate --db <path>` for missing or unmigrated databases; upgrade the binary for a newer schema; restore from backup otherwise |
| 4 | `doctor.sqlite_integrity` | `ok`, `fail` | `quick_check` (`ok` on success, `problems` with `rows` (first five `PRAGMA quick_check` rows) and `row_count` on problems), `reason` on unreadable input | restore from backup and verify with `impkeeper audit-verify --db <path>`; `impkeeper migrate --db <path>` when the database is missing |
| 5 | `doctor.audit_chain` | `ok`, `fail` (missing table, broken chain with `broken_at_seq`, unreadable log) | `entries`, `head_hash` on success; `broken_at_seq` or `reason` on failure | `impkeeper migrate --db <path>` for a missing table; `impkeeper audit-verify --db <path>` otherwise |
| 6 | `doctor.live_call_guard` | `ok` (live calls disabled, with the fixed denial label), `warn` (live calls authorized in the environment) | `live_calls_disabled`, `label` or `route_count` | unset `IMPKEEPER_ALLOW_LIVE_CALLS` and `IMPKEEPER_LIVE_ROUTES` (default CI guard: `impkeeper assert-live-calls-disabled`) |
| 7 | `doctor.canary_scan` | `info` (no canary configured, scan skipped), `ok` (clean scan), `fail` (canary found, invalid configuration, unreadable or missing data directory) | `canaries_configured`, plus `files_scanned` and `findings` (paths) on `ok`/`fail`, `reason` on configuration, directory or I/O failure | remove or redact the listed files and rotate the exposed secret; pass valid `--canary` values; check data-directory permissions |
| 8 | `doctor.setup` | `info` (setup not started), `warn` (`setup.incomplete`: steps missing or not activated), `ok` (activated), `fail` (database or record unreadable) | `state` (`not_started`, `partial`, `activated`), `missing_steps`; `reason` on failure. The recorded files are not checked | `impkeeper setup --db <path> --audit-db <audit>` when incomplete; database remediation on failure |

Beta S7 (proposed, [WP01 slice 16](../packages/WP01-foundation.md#slice-16--remaining-read-only-doctor-coverage-beta-s7)) appends, in this order: `doctor.vault`, `doctor.owner_auth`, `doctor.provider_routes`, `doctor.provider_consent`, `doctor.emergency_stop`.

## Check ownership

WP01 owns the command, this versioned report contract and the core checks above. Owning packages append their checks when touched (WP02 vault and security state, WP03 provider routes/consent/token-store metadata, WP05 emergency stop and durable task state, WP06 circuit-breaker and quota state, WP08 knowledge/FTS5 state, WP09 extension lockfile/manifest/worker registrations, WP12/WP13 UI asset and version binding) and WP15 adds release and degraded-mode checks (Round 23 Q285). Later check IDs are appended to this contract's check list without renaming or renumbering existing IDs; a breaking report change increments `DOCTOR_CONTRACT_VERSION`.
