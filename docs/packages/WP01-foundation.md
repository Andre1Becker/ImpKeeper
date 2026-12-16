# WP01 — Foundation

- Status: complete — owner accepted the WP01 results on 2026-12-16 after local acceptance checks and remote CI run 49877647937 passed
- Dependencies: WP00 (complete, accepted 2026-12-16); WP10 event schema starts alongside this package; WP12 mockups may start after WP00 per the [roadmap](../roadmap.md)
- Reviewer: owner (Andre1Becker) for gate A; independent review for the event/migration contracts and CI gates before sign-off

## Objective and non-goals

Establish the reproducible foundation the later packages build on: a Rust workspace, typed and versioned public contracts, SQLite migrations with FTS5, the atomic state-plus-event store with replay, deterministic fixtures and CI gates that enforce the accepted quality and security policy. Per the [decision review](../discovery/3-decision-review.md) and [ADR 0011](../adr/0011-runtime-dependency-budget.md), this confirms the Rust toolchain, SQLite integration and CI; the WP00 spikes are disposable fixtures, not a production language precedent.

The package must leave main buildable and CI green with real checks, not placeholder scaffolding (Round 2 Q14).

Non-goals: provider adapters or live provider calls (WP03), policy engine, vault, OS worker sandbox or encrypted backups (WP02), agent loop and tools (WP04), task orchestrator and recovery logic (WP05), context engine (WP07), product UI shell or editor selection (WP12), extension manager (WP09), remote deployment, real accounts, credentials, paid calls or spending. The desktop/Tauri build and web UI checks from Round 10 Q170 apply only to packages that exist; WP01 establishes the check structure and required gates for what is actually present.

## Scope

Allowed files and directories (create only where the package delivers real, tested content):

- `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` (pin the toolchain), `crates/` for the Rust workspace crates needed by this package (for example core contracts, storage/migrations, CLI/service entry point and test fixtures), `migrations/`, `fixtures/` (synthetic only), `tests/` and inline unit/contract tests
- `.github/workflows/` and repository CI configuration, `deny.toml` (or equivalent `cargo-deny` configuration), secret-scan and docs-link configuration, formatting/lint configuration
- `scripts/` or `xtask`-style tasks only where they implement reproducible build/migrate/replay checks used by CI
- TypeScript workspace configuration only if it carries real, tested content in this package (for example a generated/typed contract client verified by a test); otherwise defer TS scaffolding to WP12 to avoid empty scaffolding
- `docs/adr/` for new trade-offs, `docs/packages/WP01-foundation.md` for result updates, `CONTRIBUTING.md` for the DCO/Conventional Commit policy that takes effect in this package, and minimal status updates in existing docs (`docs/roadmap.md`, `docs/work-plan.md`, `docs/packages/README.md`)
- Do not modify or delete the completed WP00 discovery records or the `spikes/` fixtures, except to reference them.

Allowed tools: local Rust toolchain (`cargo`, `rustc`, `rustfmt`, `clippy`), local SQLite tooling, `cargo-deny` (or equivalent licence/advisory check), a local secret scanner, local Node/npm only if a TS component is actually included, local Git and file tools, package-registry downloads needed to build pinned dependencies. No live provider accounts, credentials, paid calls, remote deployment, telemetry or schedules. Default CI must make no live provider calls (Round 10 Q170/Q187).

Public contracts to agree before parallel work:

- Event envelope and schema: event types, `seq` cursor semantics, project/task binding, redaction boundary, schema version and retention/resync behavior (with WP10 event schema and telemetry start, and constrained by [ADR 0002](../adr/0002-state-and-events.md), Q16 and the [2-prototype contracts](../discovery/2-prototype-contracts.md)). Never store hidden reasoning content; store only presence/usage counters.
- Task/state projection and checkpoint/journal tables, migration numbering and schema-version policy, including separate versioning for schema, events and API with documented deprecation windows (Round 10 Q178).
- API/CLI surface skeleton and versioned contract format (OpenAPI or equivalent typed schema) sufficient for WP02–WP04 to integrate against a reviewed contract; no mocked endpoint behavior presented as implemented.
- Shared test fixtures and deterministic clock/ID/randomness injection interfaces (Round 10 Q173) used by later package tests.
- CI check-set definition and required-gate list that later packages extend.

Vendored or reused components must follow [ADR 0013](../adr/0013-third-party-reuse-boundaries.md) and Q184: permissive licence allowlist, pinned revision, licence file check, attribution notice and SBOM entry; GPL/AGPL/LGPL excluded from distributed binaries by default. Uncertain reuse is blocked.

## Acceptance tests

Per `docs/work-plan.md`, `docs/agent-harness-project-brief.md` and the round decisions:

- Brief exists from the [template](README.md) with objective, non-goals, dependencies, allowed files/tools, acceptance tests, budget and reviewer before work starts (Round 10 Q166).
- Build, database migration and event replay are reproducible in CI from a clean checkout (gate A exit; project brief WP01 acceptance).
- Rust workspace/CI confirmed: formatting, lint (`clippy`), type checks, unit and contract tests pass; development, test and production configurations are separated (project brief WP01; decision review carry-forward).
- SQLite migrations run forward on a fresh database and on an existing versioned database, record schema version, and use FTS5 where search is defined; migration/schema check runs in CI (decision review carry-forward; Q15).
- Atomic state-plus-events: interrupt a fixture service after a simulated remote effect succeeds but before local confirmation; after recovery prove a single effect, require reconciliation without blind replay when authoritative read-back is withheld, and verify state and event history agree (work-plan WP00/WP01 orchestration check; [ADR 0002](../adr/0002-state-and-events.md)). Replay from a saved cursor yields no gaps or duplicates and rejects tampered, cross-project or future cursors (Q16, 2d contract).
- Deterministic time/DST tests exist for the foundation clock interface and no wall-clock sleeps drive them; fixture-provider fault tests are scaffolded at the adapter boundary for WP03/WP04/WP06 reuse (work-plan WP01/WP04/WP06; Q172/Q173).
- CI gate negatives verified: a deliberately failing lint, test, licence check and secret-scan check each block the gate; a live provider call in default CI is rejected; a DCO-signed Conventional Commit is accepted (work-plan WP01 development checks; Q169/Q170).
- Default CI makes no live provider calls; scanned prompts/logs/checkpoints/exports/telemetry contain no synthetic secret canary (Q170/Q174/Q187).
- Public contracts (event schema, migrations/schema versioning, API contract format, test fixtures, CI gate definition) are recorded in the repository and reviewed before parallel WP02+ work (work-plan; project brief working rules).
- New ADRs recorded for any significant trade-off decided in the package; licence/notice/SBOM entries exist for every reused component.

## Budget

Proposed 2026-12-16, pending owner acceptance before execution:

- Time: cap of about 6 agent-hours.
- Cost: €0; no paid calls, no live provider accounts, no credentials.
- Environment: local repository and build/test tooling only; package-registry access for pinned dependencies only; no remote deployment, live services, telemetry or schedules.
- Actual time, token and cost use recorded per package in the Result section; estimates labelled separately.

## Result

### 2026-12-16 — implementation and local acceptance checks complete (awaiting owner review / first CI run)

- **Owner decision:** accepted the WP01 scope and proposed budget (~6 agent-hours, €0, local-only, no live accounts/credentials/calls) on 2026-12-16 and authorized implementation.
- **Changes:** created the Rust workspace (`crates/synapbench-core`, `crates/synapbench-storage`, `crates/synapbench-cli`, `crates/synapbench-fixture`), pinned toolchain (`rust-toolchain.toml`, Rust 1.98.1), SQLite migration `migrations/0001_foundation.sql` with FTS5, versioned public contracts in [docs/contracts/foundation-contracts.md](../contracts/foundation-contracts.md), CI workflow `.github/workflows/ci.yml`, `deny.toml` (Q184 licence allowlist), `.gitleaks.toml` (narrow synthetic-canary allowlist), `scripts/check-commits.sh`, CLI `migrate`/`replay`/`assert-live-calls-disabled` and synthetic fixture binary `demo`/`crash-after-effect`/`recover`.
- **Implemented contracts:** atomic state+event transaction with optimistic version check (ADR 0002), signed HMAC-SHA256 replay cursors bound to project/task with tampered/cross-project/cross-task/future rejection and retention-floor resync, FTS5 project-scoped search, redaction before persistence with fail-closed transaction rollback, journal states with recovery (read-back applied → reconciled without dispatch; not-applied → retry under same key; unavailable/ambiguous → `uncertain`/`reconciling` with zero retries), injected clock/IDs/randomness, live-call guard.
- **TypeScript workspace:** deferred to WP12 because no real TypeScript package exists yet (Round 2 Q14 no empty scaffolding); recorded in the contracts document.
- **Tests actually run (`cargo test --workspace --all-targets --locked`): 23 passed, 0 failed** — 10 core unit tests (cursor, redaction, live guard, deterministic IDs/clock including Europe/Berlin DST transitions), 1 docs-link test (all relative Markdown links resolve), 7 storage integration tests (migration/FTS5, atomic commit/rollback, replay/cursors, secret-canary scan of DB/WAL/exports, journal recovery, withheld read-back, not-applied retry), 2 CLI tests (migrate/replay round-trip, default live-call guard), 3 fixture tests (demo, crash-after-effect recovery, withheld read-back).
- **Other gates actually run:**
  - `cargo fmt --all -- --check`: pass; `cargo clippy --workspace --all-targets --all-features -- -D warnings`: pass.
  - `cargo build --workspace --release --locked`: pass; release binary sizes measured at 3,526,768 bytes (`synapbench`) and 3,653,656 bytes (`synapbench-fixture`) — build evidence only, not product footprint claims.
  - `cargo deny check`: advisories ok, bans ok, licenses ok, sources ok.
  - Gitleaks 8.30.1 with `.gitleaks.toml`: 12 commits scanned, no leaks found.
  - Reproducible migration/replay (scratch DB paths): fresh `synapbench migrate` → `{"applied":[{"name":"0001_foundation","version":1}],"schema_version":1}`; repeat → `{"applied":[],"schema_version":1}`; `synapbench-fixture demo` → `result: ok`, 4 events, `replay_after_cursor: 0`, `fts_hits: 1`, task `completed`.
  - Crash/recovery: `crash-after-effect` exit 86 after remote effect; `recover --readback authoritative` → `confirmed_from_read_back`, journal `reconciled`, `applied_count: 1`, `total_effects: 1`; repeat → `skipped_final`, `applied_count: 1` (no duplicate effect, no second dispatch).
  - Live-call guard: default environment prints `live calls disabled`; fully authorized test environment makes `assert-live-calls-disabled` exit 1 as required.
  - Negative gate checks (temporary files, then cleaned up): failing lint exit 101; failing test exit 101; licence violation (temporary MIT-only allowlist) exit 4; seeded AWS-like key in `config.py` caught by Gitleaks exit 1. Commit policy: current commit passes; temp repo with non-Conventional subject and missing DCO exits 1; valid Conventional + DCO commit passes.
- **Evidence class:** local workspace/fixture/tool output plus the first remote CI run recorded below; default CI makes no live provider calls, and no live provider/account/credential/spend was used. The DST test uses `jiff` with the host zoneinfo database; `chrono`/`chrono-tz` were removed after `cargo-deny` flagged them unmaintained (RUSTSEC-2026-0543/0555).
- **Remote CI evidence (2026-12-16, first run):** GitHub Actions run [49877647937](https://github.com/Andre1Becker/SynapBench/actions/runs/49877647937) on commit `c13ba37` completed with conclusion `success`; jobs `commit-policy` and `checks` both `success` (fmt, clippy, tests, release build, migration/replay reproduction, live-call guard, cargo-deny, gitleaks).
- **Budget/usage:** roughly 25 minutes wall-clock including environment setup, local tool download and remote CI wait; cost €0; within the ~6 agent-hour cap. Token usage is not exposed by this runtime and was not estimated.
- **Risks / carry-forward:** owner review of WP01 results is still pending before closing the package; cursor-signing key currently lives in SQLite `metadata` (vault-backed key management is WP02); `synapbench-fixture` intentionally has no `--version`; OS sandbox/vault/remote boundary remain WP02 gates; UI stack/React validation remains WP12.
- **Status:** complete. Owner review accepted the WP01 results on 2026-12-16 (local gates, 23 tests, remote CI run 49877647937 on `c13ba37`); gate A foundation is closed.
- **Owner decision (close-out):** the owner accepted the WP01 scope and budget on 2026-12-16, and accepted the recorded results as complete on 2026-12-16.

Next: WP02 (policy and vault) brief created from the template; implementation begins after owner acceptance of its scope and budget. WP12 mockups remain in the agreed order.
