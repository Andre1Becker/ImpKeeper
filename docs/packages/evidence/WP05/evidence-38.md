# WP05 · Evidence 38

[Previous](evidence-37.md) · [Index](../WP05-orchestrator-slices.md)

### Runner record: Provider-compatible tool turn

- **Compatibility.** No new outcome value, label, event type, route, migration, schema, crate or dependency; outcome, tick, summary and ready line reported `contract_version = 24` in version 24 (`32` since version 32); `PROVIDER_CONTRACT_VERSION = 5`.
- Evidence is fixture only (`crates/impkeeper-cli/tests/provider_tool_loop.rs`).

### Runner record: Documented live quota injection at the adapter boundary

- **Compatibility.** No new outcome value, failure label, event type, route, schema, migration, crate or dependency; outcome, tick, summary and ready line report `contract_version = 32`; `DB_SCHEMA_VERSION = 37` (migration `0037_task_impact_budget.sql`, ADR 0151; ADR 0151 added schema 37, ADR 0149 added schema 36, ADR 0137 added schema 35), `ORCHESTRATOR_CONTRACT_VERSION = 40`, `QUOTA_FAILOVER_CONTRACT_VERSION = 8`, `PROVIDER_CONTRACT_VERSION = 5`, `PRODUCT_API_CONTRACT_VERSION = 15` and `UI_CONTRACT_VERSION = 39` stay unchanged, and no UI code or golden JSON changes.
- Evidence is fixture only: real `impkeeper run`/`serve` processes against loopback TLS fixtures (`crates/impkeeper-cli/tests/provider_route_failover.rs`) and transport unit tests; the owner-executed live run remains open.

### Runner record: Quota-wait primary-route retry

- **Compatibility.** No new outcome value, fixed label, tick reason, event type, route, migration, schema, crate or dependency; `ORCHESTRATOR_CONTRACT_VERSION = 40`, `QUOTA_FAILOVER_CONTRACT_VERSION = 8`, `DB_SCHEMA_VERSION = 37`, `PRODUCT_API_CONTRACT_VERSION = 15`, `PROVIDER_CONTRACT_VERSION = 5` and `UI_CONTRACT_VERSION = 39` stay unchanged; outcome, tick, summary and ready line reported `contract_version = 26` in version 26 (`32` since version 32).
- Evidence is fixture only: real `impkeeper run`/`serve` processes over loopback TLS fixtures (`crates/impkeeper-cli/tests/provider_route_failover.rs`, including the two-process restart test) and the orchestrator `runner_failover` suite; no live provider call is made.

### Runner record: Operator extension commands

- `serve`, `run` and their outputs change only in the reported version.
- Real-process loopback tests are in `crates/impkeeper-cli/tests/extension_command.rs`; the owner's manual run is open.
- **Compatibility.** No new event type, route, migration, schema or dependency; `EXTENSION_CONTRACT_VERSION = 6`, `ORCHESTRATOR_CONTRACT_VERSION = 40`, `DB_SCHEMA_VERSION = 37`, `PRODUCT_API_CONTRACT_VERSION = 15` and `UI_CONTRACT_VERSION = 39` stay unchanged; outcome, tick, summary and ready line reported `contract_version = 27` in version 27 (`32` since version 32).

### Runner record: Web UI hosting

- No new product API route, response shape, event type, migration, schema or dependency; outcome, tick, summary and ready line report `contract_version = 32`.

### Runner record: Task controls during an invocation

- Before version 30 such a `finish` or `wait` refusal was an `error` tick that stopped the loop.
- **Compatibility.** No new outcome value, fixed label, event type, route, migration or dependency; `ORCHESTRATOR_CONTRACT_VERSION = 40` is unchanged.
- Outcome, tick, summary and ready line reported `contract_version = 30` in version 30 (`32` since version 32).

### Runner record: Bounded quota-wake retry

- **Compatibility.** No new outcome value, fixed label, event type, route, migration, schema or dependency; `ORCHESTRATOR_CONTRACT_VERSION = 40` and `QUOTA_FAILOVER_CONTRACT_VERSION = 8` are unchanged.
- Outcome, tick, summary and ready line reported `contract_version = 31` in version 31 (`32` since version 32).

### Runner record: Provider token usage evidence

- Outcome, tick, summary and ready line report `contract_version = 32`.

### Runner record: Project isolation and canary proof (recorded evidence)

- The recorded evidence is the zero report-job invocation count and the absent canaries in requests, outputs and stores; filesystem opens are not instrumented.

## Accepted slice — reversible worktree file changes (fixture-backed)

- **Scope:** [ADR 0182](../../../adr/0182-wp05-reversible-file-changes.md), orchestrator contract 46, schema 41 (`0041_task_file_changes.sql`). Proposal in the [package brief](records-01.md#accepted-slice--reversible-worktree-file-changes).
- **Fixture evidence:** `crates/impkeeper-orchestrator/tests/reversible_file_changes.rs`, 5 tests: round trips, later edit and later change, refusals with unchanged bytes, crash windows (unwritten intent, lost `applied` or `reverted` update, failed revert write) and upgrade from schema 40. Lost updates are simulated with a SQLite trigger, not a process kill. The same-project foreign-task case was added after the workspace run; only this test file was rerun.
- **Gates (local, 2026-12-27):** `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --all-features -- -D warnings`; `cargo test --workspace --all-targets --no-fail-fast` (run with `--offline`). No live evidence.
- **Review fixes (local, 2026-12-27):** an independent review led to closing never-written changes, joined-path keys, `.git` refusal and content-free `Debug`; the test file now has 8 tests and `confine_file` has one. `cargo fmt --all --check`, the same clippy command and `cargo test --workspace --no-fail-fast` were rerun.
- **Remote CI and acceptance:** [CI run 52136460340](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52136460340) on `bb48bd9` passed all four jobs; accepted under the standing owner approval. The review fixes were not re-reviewed.
- **Remaining:** no production caller; see the ADR consequences for race, retention and unresolved-change limits. (Beta C1 added the headless CLI caller: [records-04](records-04.md#slice--reversible-file-change-caller-and-checkpoint-fork-through-serve-beta-c1).)

## Implemented slice — historical ETA from completed work (fixture-backed)

- **Scope:** [ADR 0184](../../../adr/0184-wp05-historical-eta.md), [ETA contract](../../../contracts/eta-contracts.md) version 2, schema 41. Brief in the [package brief](records-02.md#implemented-slice--historical-eta-from-completed-work).
- **Fixture evidence:** `crates/impkeeper-orchestrator/tests/eta_historical.rs`, 8 tests on temporary databases with an injected clock. Workflow template links and the skewed and pruned timelines are injected with SQL. The `eta_ui_golden` records now include a `historical` payload, parsed by the UI contract test.
- **Gates (local, 2026-12-27):** `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --all-features -- -D warnings`; `cargo test --workspace --all-targets --locked --no-fail-fast` (1741 passed, 0 failed); in `ui/` `format:check`, `lint`, `typecheck` and `npm test` (522 passed). The release build, CI fixture reproductions, cargo-deny, gitleaks, the UI build and Playwright were not run.
- **Not done:** no independent review, no remote CI, no live evidence, no timing measurement of the recomputation.

Independent review (read-only, on `483989a`): no blocking finding. Fixed afterwards, not re-reviewed: a delayed retry (`next_eligible_at` in the future) showed a historical value. Accepted minor limits: `retry_later` on a lease-expired running task can count dead time as active work; a queued value is not refreshed while queued; the UI validator is looser than the contract for `historical` (scope and window); each unbounded recomputation scans the events of up to 50 tasks (not measured).

Remote CI: [run 52150465233](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52150465233) on `962178d` passed checks, UI, commit policy and desktop. Accepted under the standing owner approval; fixture evidence only, WP05 and Gate C remain open.
