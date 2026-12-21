# ADR 0098 — WP01 read-only installation doctor core checks

- Status: accepted under the standing owner approval; independently reviewed, locally verified and CI [50921110767](https://github.com/Andre1Becker/SynapBench/actions/runs/50921110767) passed on `dbe10f4`
- Decision scope: the new `synapbench doctor` CLI subcommand (`crates/synapbench-cli/src/doctor.rs`), the doctor report contract v1 (`DOCTOR_CONTRACT_VERSION = 1`), the read-only audit chain verification helper (`synapbench_security::audit::verify_chain_read_only`), the CLI wiring in `crates/synapbench-cli/src/main.rs` and the fixture tests in `crates/synapbench-cli/tests/doctor.rs`; [doctor contract](../contracts/doctor-contracts.md) version 1; schema 32, orchestrator contract 37 and all other contract versions unchanged

## Context

Round 23 (2026-12-21, Q285–Q289) decides a read-only offline installation doctor `synapbench doctor` analogous to `hermes doctor`. Before this slice, `audit-verify`, `assert-live-calls-disabled` and `scan-canaries` covered single checks only, and no command combined them under one versioned report. WP01 owns the command, the check/report contract and the core installation checks (binary/version, data directory and permissions, SQLite schema/migrations, audit hash chain, live-call guard, canary scan); owning packages add their checks when touched (Q285).

The existing helpers write by construction: `Database::open` sets `PRAGMA journal_mode = WAL`, `AuditLog::open` applies migrations, and even a `SQLITE_OPEN_READ_ONLY` connection to a WAL-mode database creates `-shm`/`-wal` side files in a writable data directory. Q288 requires the doctor to be strictly read-only: no migration, directory creation, permission change, token refresh or provider call.

## Decision

- Add `DoctorArgs` and `doctor_command` in a new `synapbench-cli` module `doctor.rs`; `Command::Doctor` exposes `synapbench doctor --db <path> [--data-dir <path>] [--json] [--strict] [--canary <value>]...`. `--data-dir` defaults to the database's parent directory. No `--fix`, no `--live` and no service or port probe exist; clap rejects unknown flags.
- Report contract v1 (`DOCTOR_CONTRACT_VERSION = 1` in `synapbench-core`): a JSON object `{contract_version, strict, passed, summary{ok,info,warn,fail}, checks[{id,severity,message,detail,remediation}]}` in fixed check order, printed as one line with `--json`; human output prints the same check lines plus a remediation line per `warn`/`fail` and a summary line. `remediation` is mandatory for `warn` and `fail` and omitted for `ok` and `info`. Exit code is 0 when no check is `fail` and `--strict` is either absent or there is no `warn`, otherwise 1.
- The seven WP01 core checks and their stable IDs: `doctor.binary_version`, `doctor.data_directory`, `doctor.schema_migrations`, `doctor.sqlite_integrity`, `doctor.audit_chain`, `doctor.live_call_guard`, `doctor.canary_scan`. Pending migrations fail with the pending list and the `synapbench migrate --db <path>` remediation; a schema newer than the binary fails closed; the data directory warns when unix group/other permission bits are set and fails when missing or not a directory; authorized live calls warn with the `synapbench assert-live-calls-disabled` remediation; the canary scan is opt-in (`--canary` repeatable, at most 16 values of at most 256 characters) and stays `info` when no canary is configured.
- Read-only access: the database is never opened in write mode. A `--db` symlink is resolved before side files are probed. Without a pending `<db>-wal` or `<db>-journal` the connection uses the SQLite `immutable=1` URI; with a non-empty side file the database and side file are copied into a private temporary directory outside the data directory and inspected there, so SQLite WAL recovery or hot-journal rollback never writes into the installation directory and no `-shm`/`-wal` side files are created there. The snapshot copy is released before the canary scan and the doctor expects no concurrent writer (offline check). A missing database is reported `missing` and never created.
- Pending migrations are the migrations missing from the applied-version set (not only versions above the maximum applied version), so a gap in `schema_migrations` is reported instead of a false current schema.
- Audit chain verification moves into a connection-level helper `verify_chain_read_only(conn)` in `synapbench_security::audit`, shared with `AuditLog::verify_chain`; the doctor does not call `AuditLog::open` (which applies migrations).
- Output never contains secret, token or canary values: canary findings list file paths only and invalid `--canary` configuration is reported with a fixed reason without echoing the value.
- Existing `audit-verify`, `assert-live-calls-disabled` and `scan-canaries` commands stay unchanged; the doctor is an additional read-only aggregate over the same boundaries.

## Consequences

- Installations gain one offline, scriptable (`--json`, stable IDs) health check with a documented v1 contract; owning packages can append their own check IDs later without renumbering.
- `synapbench-security` gains one public read-only helper; `AuditLog::verify_chain` keeps identical behaviour through the shared implementation.
- The doctor cannot confirm provider reachability or that a service is listening; `--live`/service probes, owning-package checks (vault, token metadata, routes/consent, extensions, knowledge FTS5, workers, emergency stop, UI version), WP15 release checks and an audited `--fix` stay carried forward.
- With a pending WAL the doctor copies the database and WAL once per run into the system temporary directory and removes the copy afterwards; this is the deliberate price for never writing into the installation directory.

## Alternatives rejected

- Open the database with `SQLITE_OPEN_READ_ONLY` directly: SQLite still creates `-shm`/`-wal` side files in a writable data directory, contradicting the strictly read-only rule.
- Reuse `Database::open` and `AuditLog::open`: both write (WAL pragma and migration application).
- Run `audit-verify`/`scan-canaries` as subprocesses: no versioned aggregate report, no stable check IDs and no `--strict` exit contract.
- Implement `--fix`, automatic migration or extension-supplied checks: Q288/Q289 reject them for this slice.
