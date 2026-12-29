# WP01 — Foundation

- Status: Complete. Open remainder: Round 23 installation doctor: remaining checks from owning packages carried forward; Round 25 (Q296–Q311; profile templates deferred, Q307): non-interactive `impkeeper setup` with a durable setup record [accepted with fixture evidence; review fixes not re-reviewed](#slice-2026-12-28--setup-record-and-non-interactive-impkeeper-setup-proposal); the [interactive `impkeeper setup` wizard](#slice-2--interactive-impkeeper-setup-wizard-proposal) accepted likewise; the [`doctor.setup` check](#slice-3--doctor-setup-check-proposal) accepted likewise; the [`project new`/`profile new` wizards](#slice-4--project-new-and-profile-new-terminal-wizards-proposal) accepted likewise; the [closing `doctor` run](#slice-5--closing-doctor-run-of-impkeeper-setup) accepted likewise; [activation enforcement](#slice-6--activation-enforcement) accepted likewise; the [interactive start of the first-run wizard](#slice-7--interactive-start-of-the-first-run-wizard) accepted likewise; [shared read-only first-run progress](#slice-8--shared-first-run-progress) accepted with fixture evidence; browser route and UI open; [core setup step audit, resume and activation evidence](#slice-11--interrupt-and-resume-evidence-for-the-core-setup-steps-beta-s1) (slice 11, beta S1) accepted with fixture evidence, [CI run 52368562401](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52368562401); [privacy and budget setup sections](#slice-12--privacy-and-budget-setup-sections-beta-s2) with safe skip defaults (slice 12, beta S2) accepted with fixture evidence, [CI run 52376834497](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52376834497); [local root binding with remote-root refusal, profile copy and inheritance, indexing filters and extension default](#slice-13--project-root-profile-inheritance-indexing-filters-and-extension-default-beta-s3) (slice 13, beta S3) accepted with fixture evidence, filters stored only, empty extension selection recorded and extension sections refused, [CI run 52399800342](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52399800342). The local pre-push gate script (`scripts/pre-push.sh`) is recorded 2026-12-23 in the [slice evidence](evidence/WP01-foundation-slices.md#local-pre-push-gate-script-scriptsprepushsh). The full status history and per-slice evidence are in the [slice evidence](evidence/WP01-foundation-slices.md#status-history). Effective project/profile autonomy and audited persistent overrides ([slice 14](#slice-14--effective-projectprofile-autonomy-and-persistent-overrides-beta-s4), beta S4) accepted with fixture evidence, [CI run 52414363485](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52414363485); no production effect yet. [Guarded setup review, step writes and activation over the product API](#slice-15--guarded-setup-writes-review-and-activation-over-the-product-api-beta-s5) (slice 15, beta S5), sharing the CLI setup logic, accepted with fixture evidence, [CI run 52429874823](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52429874823). Read-only doctor checks for vault, owner-authentication metadata, provider routes, provider consent and emergency stop ([slice 16](#slice-16--remaining-read-only-doctor-coverage-beta-s7), beta S7) accepted with fixture evidence, [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850).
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

## Slice 2026-12-28 — setup record and non-interactive `impkeeper setup` proposal

Status: proposal; implementation starts under the standing owner approval. Reviewer: independent review pending.

- Objective ([Q296–Q303](../round-25-decisions.md)): `impkeeper setup --manifest <file.toml> [--dry-run]` runs a version 1 manifest (unknown keys refused) through the mandatory Q299 steps (deployment mode, owner authentication, vault and unlock mode, at least one agent profile and project, activation), records each step in a durable setup record (SQLite schema 46) and activates only when all of them validate; `impkeeper setup status` reads the record. Contract: [setup contracts](../contracts/setup-contracts.md).
- Reuse: enrollment token file, sealed vault init, the `project new`/`profile new` manifest sections and creation code, the audit log. A mechanism that does not exist (any unlock mode but `manual`) is refused.
- Open (non-goals): interactive TTY wizard; UI and product API; refusing task execution before activation (Q300) and refusing `project new`/`profile new` before activation (Q303), so existing installations keep working; provider, budget, privacy, extension, Hermes-migration and first-task steps; the closing `doctor` run and the `setup.incomplete` check.
- Allowed files: `migrations/0046_setup_record.sql`, `crates/impkeeper-{core,storage,cli}`, existing tests that pin the schema version, `docs/contracts/`, this brief, `docs/roadmap.md`, `docs/packages/README.md`.
- Acceptance checks (CLI tests): complete run activates; `--dry-run` writes nothing; an interrupted run resumes; an activated installation is refused; an invalid manifest writes nothing; the passphrase appears in no output, database or audit row; full workspace tests, fmt and clippy.
- Budget: one session; fixtures only; no live provider calls, no paid services.

Result (2026-12-28, fixture-backed; implemented, awaiting independent review): commit `ed5c45a`, PR #9, CI run `52259935962` with `checks`, `commit-policy`, `ui` and `desktop` successful. Local: fmt and clippy `-D warnings` clean; `setup_cli` 3/3 and `registry_cli` 4/4; one full workspace run with 1707 passed and 32 failed on stale migration counts, then the 28 affected targets 319/0. Token and cost use are not exposed. Also open: a passphrase short enough to occur in the manifest text by chance is refused as `secret_in_manifest`, and there is no setup reset or edit.

Independent review of head `b1eb720` (PR #9, 2026-12-28): changes required. Fixed, each with a regression test: (High) concurrent runs could activate a record that did not match the side effects, now an exclusive `<db>.setup-lock` across validation and writes and a comparison of every recorded step before the first side effect; stored projects, listed or not, could contain the token, vault or passphrase files, including through a link; a fresh dry run accepted `<db>.sessions` as a root; TOML escapes bypassed `secret_in_manifest`; an existing token file was accepted with any mode; `project new` and the product API accepted roots holding the recorded secret files; low: reordered manifest entries were a `setup_conflict`. Low, contract corrected instead: a dry run on an existing WAL database may create `-wal`/`-shm`. The fixes have not been re-reviewed. Local after the fixes: fmt and workspace clippy `-D warnings` clean, `setup_cli`, `registry_cli`, `impkeeper-storage` and `impkeeper-cli` unit tests passing; no full local workspace run. CI is recorded on PR #9.

Accepted 2026-12-28 under the standing owner approval: `7778f04`, PR #9, CI 52267792222, all four jobs green. Fixture evidence only; the review fixes were not re-reviewed. This closes neither the Round 25 wizard remainder nor a gate.

## Slice 2 — interactive `impkeeper setup` wizard proposal

Status: proposal; implementation starts under the standing owner approval. Reviewer: independent review pending.

- Objective ([Q297, Q299–Q301](../round-25-decisions.md)): `impkeeper setup --db <state> --audit-db <audit>` without `--manifest` on a terminal asks for the mandatory Q299 values, shows the review (the `--dry-run` diff), asks for confirmation and then runs the same validation and steps as the manifest path. Without a terminal it is refused and writes nothing.
- Secrets: an existing passphrase file is used as is; a missing one is created (mode 0600, never overwritten) from a passphrase typed twice with echo off, and only after the review is confirmed. The passphrase never reaches output, the manifest, a database or an audit row.
- Resume: a partial record is not asked again for recorded steps; the wizard continues at the first missing one.
- Reuse: `Plan::validate`/`apply` and the version 1 manifest model; no second setup logic, no new step contract, no schema or API change, no new dependency unless one is unavoidable.
- Open (non-goals): starting the wizard from `serve`, a bare `impkeeper` or the UI (Q297); skippable steps (providers, budgets, privacy, extensions, migration, first task) and the closing `doctor` run; `project new`/`profile new` wizards (Q302, Q303); activation enforcement (Q300, Q303); unlock modes other than `manual`.
- Allowed files: `crates/impkeeper-cli`, `crates/impkeeper-security/src/secret_input.rs`, `docs/contracts/setup-contracts.md`, this brief, `docs/roadmap.md`, `docs/packages/README.md`.
- Acceptance checks (tests on a pseudo-terminal): a complete run activates; declining the review writes nothing; end of input writes nothing; no terminal is refused; an interrupted run resumes; the passphrase is not echoed and appears in no output, database or audit row; terminal echo is restored; `setup_cli` stays green; fmt and clippy.
- Budget: one session; fixtures only; no live provider calls, no paid services.

Result (2026-12-28, fixture-backed): commits `01ad562`, `23c5d9e` and the review fix. Independent review: changes required. Fixed: an invalid new passphrase path passed the review and left the passphrase in a file (Medium, regression test added); the file is now written only after revalidation under the lock and removed after a failed write; pending input is discarded before the confirmation; the review names a new passphrase file. Recorded as open: SIGTERM, SIGHUP or SIGQUIT can leave echo off; a refused answer is reported only after all questions. The fixes have not been re-reviewed. Local: `setup_cli` 10/10, `setup_wizard` 4/4, fmt and clippy for both crates clean; no local full workspace run.

Accepted 2026-12-28 under the standing owner approval: PR #10, CI run `52272074347`, all four jobs green. Fixture evidence only; the review fixes were not re-reviewed, and the wizard was not tried by hand on a real terminal. This closes neither the Round 25 remainder nor a gate.

## Slice 3 — doctor setup check proposal

Recorded before implementation under the standing owner approval.

- Objective ([Q299, Q300](../round-25-decisions.md)): `impkeeper doctor` appends `doctor.setup` as its eighth check, read from the setup record: `info` when not started, `warn` `setup.incomplete` with the missing steps when partial or not yet activated, `ok` when activated, `fail` when the record cannot be read.
- Open (non-goals): activation enforcement, the closing `doctor` run inside `setup`, checking the recorded files, `project new`/`profile new` wizards, UI.
- Allowed files: `crates/impkeeper-cli/src/doctor.rs`, `crates/impkeeper-cli/tests/doctor.rs`, `.github/workflows/ci.yml` (check ID list), `docs/contracts/doctor-contracts.md`, `docs/contracts/setup-contracts.md`, this brief and indexes. Contract version 1 stays (appended check ID), schema 46.
- Acceptance checks: the four states in `doctor` tests, the data directory unchanged; the doctor tests, fmt, clippy `-D warnings` for the CLI and CI pass.
- Budget: one session; fixtures only, no live calls.

Result (2026-12-28, fixture-backed): PR #11, CI run `52279697481` with all four jobs green. Local: doctor tests 26/26, fmt and CLI clippy `-D warnings` clean. Independent review approved; its one low finding (stale contract sentence) is fixed. Open nits: a damaged schema-46 database without `setup_record` reports `not_started`; no pre-46 doctor test. Accepted under the standing owner approval.

## Slice 4 — `project new` and `profile new` terminal wizards proposal

Recorded before implementation under the standing owner approval.

- Objective ([Q302–Q304](../round-25-decisions.md)): `impkeeper project new` and `profile new` without field flags and `--manifest` ask on a terminal, show the validated records, ask for confirmation and create them through the existing validation and audit. A new project selects, copies or newly creates its agent profile; `profile new` creates or copies one. Without a terminal the call is refused and writes nothing.
- Non-goals: refusing creation before setup activation (Q303, existing installations keep working); budget and routing overrides and knowledge indexing (Q304, no stored fields yet); UI; new schema, API or manifest keys.
- Allowed files: `crates/impkeeper-cli`, `docs/contracts/registry-contracts.md`, this brief and indexes.
- Acceptance checks (pseudo-terminal): project with a new profile; project with a copied profile; profile copy; a declined review writes nothing; no terminal is refused; partial flags are refused; `registry_cli`, `setup_wizard`, fmt and clippy.
- Budget: one implementation session, one independent review; fixtures only, no live calls.

Result (2026-12-28, fixture-backed): `9dac42f` and `e98e15c`, PR #12, CI run `52286564804` with all four jobs green. Local: `registry_wizard`, `registry_cli`, `setup_wizard` and CLI clippy `-D warnings` clean. Independent review: changes required (the review on a database without a registry skipped checks that creation applies and left a profile behind; the contract misstated the confirmation). Both fixed with a regression test for the session-store root; the fixes were not re-reviewed, and the older-than-schema-42 case is not tested. Not tried by hand on a real terminal. Accepted under the standing owner approval; this closes neither the Round 25 remainder nor a gate.

## Slice 5 — closing `doctor` run of `impkeeper setup`

Recorded before delivery under the standing owner approval.

- Objective ([Q299](../round-25-decisions.md)): after activation, `setup` (manifest and terminal wizard) runs the read-only doctor once and returns its report as `doctor`; a `fail` check is named on standard error without undoing or failing the activated setup. [Contract](../contracts/setup-contracts.md#closing-doctor-run).
- Non-goals: optional first task and other skippable steps, activation enforcement (Q300/Q303), UI. No new check, schema, API or manifest key.
- Allowed files: `crates/impkeeper-cli`, `docs/contracts/setup-contracts.md`, this brief and indexes.
- Acceptance checks: `setup_cli`, `setup_wizard`, `doctor`, fmt, CLI clippy, CI.
- Budget: one session; fixtures only, no live calls. Low-risk read-only addition: no independent review.

Result (2026-12-28, fixture-backed): local `doctor` 26/26, `setup_cli` 10/10, `setup_wizard` 4/4, fmt and CLI clippy `-D warnings` clean. The failing-check warning path has no test. PR and CI run: see below.

Accepted 2026-12-28 under the standing owner approval: PR #13, CI run `52290792738`, all four jobs green. Fixture evidence only; no independent review. This closes neither the Round 25 remainder nor a gate.

## Slice 6 — activation enforcement

Status: accepted 2026-12-28 with fixture evidence.

**Objective.** While a setup record exists without activation (Q300, Q303), claim and run no task and refuse `project new`, `profile new` and the product API project and agent profile creation. Queued tasks stay queued; the reason is `setup.incomplete`.

**Non-goals.** No schema migration or contract version bump; chat replies; starting the wizard; restricting installations without a setup record.

**Allowed files.** Storage setup/claim code, the runner and service, the registry CLI and product API registry path, their focused tests, the setup, runner and registry/product API contracts, this brief and the status indexes.

**Acceptance checks.** `crates/impkeeper-cli/tests/setup_activation.rs` (partial setup: `serve` and `run` execute nothing and the task stays queued, creation refused and audited; after activation the same task completes and creation works; unreadable record fails closed); existing runner, service, registry and setup tests (no record: unchanged); `product_api_registry_is_refused_until_setup_is_activated`.

**Budget.** One session, fixtures only, no live provider calls, no paid services.

**Deviation from Q297/Q300/Q303 (coordinator's choice, open).** An installation with no setup record, which includes all existing installs, behaves as before. Only a started, unactivated setup restricts it.

Result (2026-12-28, fixture-backed): PR #14, commits `73802ba` and `3300a50`, CI run `52304792469`, all four jobs green. Independent review of `73802ba`: approved, no blocker. Fixed afterwards and not re-reviewed: a test for the gate inside the claim transaction, a `busy` tick instead of a stop when setup starts between discovery and claim (no test), and a stale WP18 note. Open: running leases are not interrupted; chat replies, task submission and controls are not gated; the creation check is not atomic with the write; a started setup cannot be abandoned, so leaving one unfinished on an existing installation halts its tasks; the web UI shows the raw label; the new label bumps no contract version.

Accepted under the standing owner approval. This closes neither the Round 25 remainder nor a gate.

## Slice 7 — interactive start of the first-run wizard

Recorded before implementation under the standing owner approval.

**Objective ([Q297](../round-25-decisions.md)).** `impkeeper` without a subcommand on a terminal is an interactive start: it reads the setup record at the default data directory and, when the record is missing or partial, runs the same terminal wizard, resuming at the first missing step; when it is activated it prints the `setup status` JSON and exits 0. Without a terminal the invocation stays an argument error (exit 2) and writes nothing. [Contract](../contracts/setup-contracts.md#interactive-start).

**Defaults (coordinator's choice, open).** Default data directory `$XDG_DATA_HOME/impkeeper` when `XDG_DATA_HOME` is an absolute path, else `$HOME/.local/share/impkeeper`; state database `service.sqlite`, audit database `audit.db`; a missing directory is created mode 0700, parents included, after the terminal check and before the first question. No CLI flag overrides it in this slice.

**Non-goals.** Starting the wizard from `serve` or the first UI connect (Q297), UI and product API, skippable steps (Q299), `doctor` changes, schema, manifest, record or contract version changes, new CLI flags.

**Allowed files.** `crates/impkeeper-cli/src/main.rs`, `crates/impkeeper-cli/src/setup_command.rs`, `crates/impkeeper-cli/tests/support/pty.rs`, `crates/impkeeper-cli/tests/setup_interactive.rs`, `docs/contracts/setup-contracts.md`, this brief and the status indexes.

**Acceptance checks.** `crates/impkeeper-cli/tests/setup_interactive.rs` (pseudo-terminal): a bare start runs the wizard and activates; an activated installation prints the status and asks nothing; a partial record in the default data directory resumes at the first missing step; without a terminal the start is refused (exit 2) and writes nothing; a relative `XDG_DATA_HOME` falls back to `$HOME/.local/share`; without `HOME` or `XDG_DATA_HOME` it is `data_dir_unavailable` and writes nothing. Existing `setup_wizard`, `setup_cli` and `setup_activation` tests, fmt and CLI clippy `-D warnings`.

**Budget.** One implementation session and one independent review; fixtures only, no live provider calls, no paid services.

Result (2026-12-28, fixture-backed): commits `58a7652` and `e36d281` (PR #15 head before the rebase merge: `fd79038`, `b29e78c`), CI run 52311464011, all four jobs green. Independent review of `fd79038`: changes required. Fixed in `b29e78c`, not re-reviewed: the default data directory is resolved with `canonicalize` before the state and audit files are derived (a symlinked ancestor made the audit database open fail after all questions) and must pass the trusted-parent rule before the first question; the activated test waits bounded for exit and asserts the drained terminal shows no prompt; `finish` drains the terminal after exit; tests added for a terminal on one stream only, a file as the data directory, a group-writable directory, an empty `XDG_DATA_HOME` and a symlinked `XDG_DATA_HOME`; the data directory is named on standard error and `--help` names the bare start. Local: fmt, CLI clippy `-D warnings`, `setup_interactive` 10/10, `setup_wizard` 4/4, `setup_cli` 10/10, `setup_activation` 1/1, `docs_links` 1/1. Open: no flag overrides the default data directory; the wizard was not tried by hand on a real terminal.

Accepted 2026-12-28 under the standing owner approval: PR #15, CI run `52311464011` on `b29e78c` and `52313802855` on the acceptance commit `f40625d`, all four jobs green. Fixture evidence only; the review fixes were not re-reviewed. This closes neither the Round 25 remainder nor a gate.

## Slice 8 — Shared first-run progress

Proposal under standing owner approval (Round 25 Q297/Q301): give the future UI renderer a shared, read-only view of setup progress, and use it in `doctor.setup` without changing the existing doctor output. Distinguish not started, partial, awaiting activation (partial with no mandatory steps left), and activated. Publish only step names and phase; never read step details. Preserve legacy missing-record behavior and propagate unreadable records as errors. No browser route, new authentication path, setup writes, schema change, or UI integration in this slice.

Scope: `impkeeper-storage` setup module and its focused tests, CLI doctor, setup contract and WP01 status. Budget: one local implementation and independent review, targeted Rust tests and CI; no live provider calls or paid product use. Acceptance: check absent, partial, ready-for-activation, activated, unreadable and no-disclosure cases in a local SQLite fixture and run the existing doctor setup tests.

Local evidence: `cargo test --locked -p impkeeper-storage --lib progress_tests` (2 passed) and `cargo test --locked -p impkeeper-cli --test doctor setup` (1 passed). The doctor regression test also verifies that a missing steps table fails after activation. Independent review approved; two documentation nits addressed.

Accepted 2026-12-28 under standing owner approval: [PR #16](https://github.com/Andre1Becker/ImpKeeper/pull/16), [CI run 52318698003](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52318698003) on `cd39efb416cef087e38a8e17bc6e68875204f2c5`, all four jobs passed. Fixture evidence only. The browser route, first-connect trigger and UI wizard remain open; this slice closes no gate.

## Slice 9 — Setup progress route and live setup notice

Proposal under standing owner approval (Round 25 Q297/Q301): let the browser see that first-run setup is unfinished. Add the owner-only, read-only product API route `GET /api/v1/setup` over the Slice 8 view, returning the phase and the done and missing step names, never step details. It uses the existing product API authentication, audit, redaction and read-only rules; a legacy database without a record answers `not_started`, and an unreadable record answers `503 source_unavailable`. The live view (`?live=1`) shows a notice while setup is `partial` or `awaiting_activation` and names the terminal command; it shows nothing for `activated` or `not_started`. No setup write, browser wizard, new authentication path or schema change.

Scope: `impkeeper-storage` setup module, `impkeeper-security` product API and remote routes with tests, version expectations (`scripts/mvp`, tests, golden fixture), the design-system live client and a notice component, product API, interface and setup contracts, this brief. Versions: product API 23 to 24, UI contract 53 to 54. Budget: one local implementation, fixture tests and CI; no live provider calls or paid product use. Acceptance: a route test for absent, partial, awaiting activation, activated, unreadable, unauthenticated and non-owner requests without step details; one UI unit test and one e2e case at phone width; `cargo fmt`, `clippy -D warnings`, targeted `cargo test`, UI format, lint, typecheck, unit and e2e.

Local evidence (fixtures only): `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test -p impkeeper-storage -p impkeeper-security -p impkeeper-cli` 829 passed; UI format, lint, typecheck and policy check clean; Vitest 557 tests (two failures fixed and their files rerun); Playwright with system Chromium 117 tests (nine request allow-lists updated and rerun). Independent review required changes (bare `doctor` command in the notice, notice hidden by a failed re-check, doc comment, untested audit claim, non-JSON body); all fixed in `3b7aa17`, fixes not re-reviewed, checked by the focused route and UI tests, typecheck, lint and clippy for `impkeeper-security`.

Accepted 2026-12-28 under standing owner approval: [PR #17](https://github.com/Andre1Becker/ImpKeeper/pull/17), [CI run 52325168144](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52325168144) on `3b7aa17ce2a63156f120f261c23b0544acae053f`, all four jobs passed. Fixture evidence only. The browser wizard, setup writes and first-connect trigger remain open; this slice closes no gate.

## Slice 10 — provider step of the setup manifest

Proposal under standing owner approval (Round 25 Q299, "providers and model activation"): an activated installation can run a task without hand-seeding vault credential, consent, broker grant and route file. Objective: an optional `[provider]` manifest section for one `openai_compatible` primary route, applied through the existing audited `vault put`, `provider-consent` and `broker-grant` paths. Contract: [setup contracts](../contracts/setup-contracts.md#provider-section); the API key comes only from an owner-only file, consent is explicit, there is no failover, paid fallback, provider call, schema migration or new mandatory step.

Allowed files: `impkeeper-cli` setup, vault and broker-grant modules and tests, the credential file reader and a read-only grant store open in `impkeeper-security`, the setup file protection in `impkeeper-storage`, setup contracts and this brief. Budget: one session, local fixtures only, no live provider calls or paid services. Non-goals: wizard prompts, UI and product API, failover, subscription OAuth, budget, privacy and extension steps.

Acceptance: setup with the section followed by `impkeeper serve --provider-route` completes a task against a loopback TLS fixture; missing consent, a missing or group-readable credential file, the key in the manifest and a differing route file or credential write nothing; an interrupted run resumes; `--dry-run` writes nothing; the key is in no output or database. No independent review or acceptance is claimed, and no gate or package is closed.

Local evidence (fixtures only): `cargo fmt --all --check` and `cargo clippy --locked -p impkeeper-cli -p impkeeper-storage -p impkeeper-security --all-targets -- -D warnings` clean; the CLI test targets `operator_seeding` (28, including the two new ones), `setup_cli`, `setup_wizard`, `setup_interactive`, `setup_activation` and `registry_cli`, the `impkeeper-security` `secret_input` and `broker` unit tests, the `impkeeper-storage` tests and `docs_links` passed. No live provider call was made. CI [run 52331559252](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52331559252) passed all four jobs on `cf4438b` ([PR #18](https://github.com/Andre1Becker/ImpKeeper/pull/18)).

Independent review of `cf4438b`: changes required. Fixed: a symlinked `ca_certificate_file` passed validation and dry-run and failed after all writes (now `invalid_path: ca_certificate_file` before the first write, with a test); publishing the route file could remove a staging file it had not created; the contract named the wrong audit actor for the grant. The fixes were not re-reviewed.

Accepted 2026-12-28 under the standing owner approval: [CI run 52336034579](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52336034579) on `82d02a1`, all four jobs green (before the rebase onto the docs-only `9a200f5`). Fixture evidence only, no live provider call; open: wizard prompts, UI, failover, budget, privacy and extension steps, adding a provider to an activated installation. No gate or package is closed.

## Slice 11 — interrupt and resume evidence for the core setup steps (beta S1)

Recorded under the standing owner approval for beta S1.

**Gap analysis (code at `d08bda1`).** The four items of the [beta row S1](../work-plan/beta-release-ready.md) are already bound to audited writes; no new command or step is missing. `setup_command.rs` gives every unrecorded step a `policy_change` `started` and `allowed` entry around its write. `deployment_mode` is a record only. `owner_authentication` issues the token with the same functions as `enrollment issue`. `vault` runs `vault init` itself, with its `intent` entry. The unlock mode (Q299, Q41) is a value of the `vault` step: only `manual` exists, and a taken-over or resumed vault must unlock with the passphrase file and have that mode. `setup` leaves nothing unlocked and no unlock state is persisted, so there is no unlock state a separate step could commit; `serve` with a provider route unlocks in memory at each start (`broker.unlock_vault`, `VaultUnlocked` audit row); vault lock and unlock controls are beta row U3. Missing is evidence: the tests interrupt only before `projects`, assert no setup step audit entry and do not cover a missing token, a wrong passphrase file or another stored unlock mode on resume.

**Objective.** Prove the row's exit test with the real CLI: interrupt the record write of `deployment_mode`, `owner_authentication`, `vault`, `agent_profiles` and `projects` in turn (each after that step's own write), then the activation write, resume, and show that the token and vault are not written again, recorded values are kept, nothing activates early and each step has its audit entries. One exception: after an interrupted `deployment_mode` record write there is no setup record, so the installation is not yet restricted (the open deviation in the [setup contracts](../contracts/setup-contracts.md)); the test asserts `not_started` there and checks no refusal.

**Non-goals.** Production code, new commands or steps, unlock modes other than `manual`, deployment mode behaviour, auditing the standalone `enrollment issue`, UI and product API, skippable steps, schema or version changes.

**Contracts.** [Setup contracts](../contracts/setup-contracts.md#steps), unchanged in behaviour; one sentence states that unlock is part of the `vault` step.

**Allowed files.** `crates/impkeeper-cli/tests/setup_cli.rs`, `docs/contracts/setup-contracts.md` and this brief. A defect that the tests find is reported before production code changes.

**Acceptance checks.** `setup_cli`: the five step interruptions and the activation interruption on one installation, with status `partial` and `profile new` refused once a record exists (not after the first interruption), unchanged token and vault bytes and earlier step records, one `vault init` entry, exact `started`/`allowed` counts per step and activation, and no token or passphrase in output or audit rows; on resume a missing token, a wrong passphrase file and a stored non-`manual` unlock mode are refused without recreating anything. Existing setup tests, fmt and CLI clippy `-D warnings`.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

Local evidence (fixtures only): `setup_cli` 12, `setup_wizard` 4, `setup_interactive` 10 and `setup_activation` 1 passed; `cargo clippy --locked -p impkeeper-cli -p impkeeper-storage -p impkeeper-security --all-targets -- -D warnings` clean; `scripts/pre-push.sh --base origin/master` passed with 484 tests. Its first run had 483 passed and one failure in `live_evidence_controls` (429 retry-after case), outside this slice's changes; the unchanged rerun passed. Independent review required changes (a false unlock-state sentence and wording gaps, including the untested activation interruption); all were fixed in `bd8d20b` and the focused re-review approved.

Accepted 2026-12-28 under the standing owner approval: [PR #22](https://github.com/Andre1Becker/ImpKeeper/pull/22), [CI run 52368562401](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52368562401) on `bd8d20b98b530bf8d3a9f250381a866e3f6b0298`, all four jobs green. Fixture evidence only; no production code changed. The early-activation exception after an interrupted `deployment_mode` record write remains open. This closes neither the Round 25 remainder nor a gate.

## Slice 12 — privacy and budget setup sections (beta S2)

Status: accepted 2026-12-28 under the standing owner approval with fixture evidence, [CI run 52376834497](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52376834497). Recorded before implementation under the same approval for beta S2.

**Gap analysis (code at `a780cd4`).** The [beta row S2](../work-plan/beta-release-ready.md) is partly met. Provider consent and model are the `[provider]` section of slice 10 (`setup_command/provider.rs`: consent refusal at line 92, `projects` step detail at line 149). A project has a mandatory `policy_preset` (`registry.rs:263`) and the fixed `data_class` `confidential` (`registry.rs:30`, `:272`). Paid fallback is off unless a decision authorizes it (`quota_failover.rs` `resolve_route_policy`) and stored route-scope rows can deny a route file opt-in (`failover.rs:297`). The provider capability registry (not the state database) has `project_provider_constraints` with `local_only`, which the provider client enforces (`client.rs:232`), and `spending_limit_eur`, which nothing enforces (`migrations/0003_provider_catalog.sql:54`, left to WP06); setup writes neither. Without a route `run` and `serve` refuse with `provider_route` (`run.rs:136`, `serve.rs:635`). Missing: an optional privacy and budget section in the manifest, their recorded skip defaults, and a named no-route reason in the setup result (`setup_command.rs:714` adds only `provider_route`).

**Objective.** Optional `[privacy]` and `[budget]` manifest sections, recorded in the `projects` step with their skip defaults, bound where an existing store enforces them (project route-scope rows), and `no_route_reason` in the setup result.

**Reading of Q299 and the beta row.** Skipping privacy does not set `local_only`. This deviates from a literal reading of Q299 ("privacy defaults (most restrictive)"): `true` would be stricter. Here "restrictive privacy" on skip means the `confidential` data class and no provider route, consent or grant unless the manifest's `[provider]` section gives explicit consent; `local_only` is set only when the manifest opts in. Reason: `local_only` is refused together with `[provider]`, the only provider section, so it as a default would refuse every provider manifest that omits `[privacy]`.

**Non-goals.** A spending store or new enforcement, non-zero budgets, paid fallback authorization, selectable data classes, wizard prompts, UI and product API, changes to the provider section, schema or version changes, provider calls.

**Contracts.** [Setup contracts, privacy and budget sections](../contracts/setup-contracts.md#privacy-and-budget-sections).

**Allowed files.** `crates/impkeeper-cli/src/setup_command.rs` and `setup_command/`, the setup CLI test targets, the setup contracts and this brief.

**Acceptance checks.** `setup_cli`: sections recorded with their route-scope rows and audit entries; `--dry-run` writes nothing; changed, added or removed sections after the step and a differing stored row are `setup_conflict`; an interrupted run resumes without rewriting a row; omitted sections record the defaults and write no row, route file, consent or grant; `[provider]` with `[budget]` writes a `standard` row that only denies paid fallback, and `[privacy] local_only = false` alone writes none; `run` without a route names `provider_route`; invalid values, `local_only` with a provider and a secret in a section are refused before the first write; existing setup tests stay green.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Recorded and enforced.** Both values are recorded in the `projects` step. The route-scope rows are enforced by the chat reply gate and failover route selection (`local_only`) and deny a later route file's paid fallback opt-in (`[budget]`); the configured primary route of `run` and `serve --provider-route` does not read them. The capability registry's separate `local_only` is enforced by the provider client on every call, the primary route included, and its `spending_limit_eur` column exists but is unenforced; setup writes neither. The paid budget itself is a recorded value, not a spending enforcement.

Local evidence (fixtures only): `setup_cli` 17, `setup_wizard` 4, `setup_interactive` 10 and `setup_activation` 1 passed; clippy `-D warnings` clean; `scripts/pre-push.sh --base origin/master` passed with 489 tests. The `setup_cli` privacy and budget tests are `omitted_privacy_and_budget_record_the_safe_defaults_and_leave_no_route`, `privacy_and_budget_sections_are_recorded_bound_resumed_and_fixed`, `a_budget_with_a_provider_writes_a_standard_row_and_local_only_false_writes_none` (`[provider]` with `[budget]`, and `local_only = false` alone), `a_record_without_privacy_and_budget_resumes_as_the_defaults` and `invalid_privacy_and_budget_values_write_nothing`. Independent review required changes (a false statement that no spending-limit store exists, the unrecorded reading of the Q299 skip default, two untested row cases and wording gaps); they were fixed before the implementation commit and the focused re-review approved. The fixes were not reviewed beyond that focused re-review.

Accepted 2026-12-28 under the standing owner approval: [PR #23](https://github.com/Andre1Becker/ImpKeeper/pull/23), [CI run 52376834497](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52376834497) on `04c5c4ba0f83eecae3d7874ae1c156c6cbced2f5`, all four jobs green. Fixture evidence only, no live provider call. The skip default `local_only = false` remains a recorded deviation from a literal reading of Q299, and the limits in the [setup contracts](../contracts/setup-contracts.md#privacy-and-budget-sections) remain open. This closes neither the Round 25 remainder nor a gate.

## Slice 13 — project root, profile inheritance, indexing filters and extension default (beta S3)

Status: accepted 2026-12-28 under the standing owner approval with fixture evidence, [CI run 52399800342](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52399800342). Recorded before implementation under the same approval for beta S3.

**Gap analysis (code at `e3a9841`).** The items of the [beta row S3](../work-plan/beta-release-ready.md):

| Item | State | Evidence |
|---|---|---|
| Local root | partial | `check_root` (`crates/impkeeper-storage/src/registry.rs:231`) requires an absolute existing or creatable directory and `check_reach` (`:298`) applies the root limits. Nothing refuses a remote form: the CLI joins the raw value to a base directory first (`registry_command.rs:150`, `:205`, `registry_command/wizard.rs:121`, `setup_command.rs:489`). A `project new --dry-run` probe accepted `host:path`, `\\host\share` and `//…` as local paths; `ssh://host/path` and `user@host:/path` failed only because the joined parent did not exist. |
| Profile copy and inheritance | present, undocumented | `profile new` and `project new` copy `instructions`, `preferred_model` and `autonomy_level` (`registry_command/wizard.rs:60`); a project stores only the profile slug (`registry.rs:94`) and reads the profile when used (`project_with_profile`, `registry.rs:593`; chat model choice, `chat.rs:677`). The other Q296 values (routing mode, effort, budgets, workspace preset, enabled extensions) are stored in no profile, and the policy preset is a project field. Missing: the contract statement and a manifest/terminal parity test. |
| Indexing filters | missing | No registry record, manifest, wizard or API field (`registry.rs:57`, `migrations/0042_project_registry.sql:69`). `ProjectSnapshot.explicit_exclusions` (`crates/impkeeper-knowledge/src/index.rs:101`) takes path prefixes, not globs, and no production path builds a snapshot: the only callers of `index_project_snapshot` are the orchestrator wrapper (`orchestrator/src/knowledge.rs:73`) and CLI fixtures. |
| Disabled extensions | partial | Installs are `installed_disabled` ([extension contracts](../contracts/extension-contracts.md#extension-types-and-activation)) and the setup manifest has no extension section (`setup_command.rs:81`, unknown keys refused), but the Q299 skip default "extensions (none)" is not recorded (`setup_command.rs:601`). |

**Objective.** Refuse remote-form roots in every creation path before any write; record the optional knowledge indexing filters of a project (Q304); state the profile inheritance semantics; record the empty extension selection with the `projects` setup step; show that manifest dry-run and terminal review give the same records.

**Non-goals.** Reading or enforcing the stored filters (no production indexing path exists), project overrides of budget or routing, further profile fields, detecting network filesystems mounted at a local path, extension sections, install or activation (WP09), editing stored records, provider calls.

**Contracts.** [Registry](../contracts/registry-contracts.md) (version 2, SQLite schema 47, additive migration `0047_project_indexing.sql`), [setup](../contracts/setup-contracts.md), product API 25 and interface contract 56 (the project record gains the nullable `indexing` key). No ADR: no new trade-off beyond the recorded non-goals.

**Allowed files.** `migrations/0047_project_indexing.sql`; `impkeeper-storage` registry, migrations and tests; `impkeeper-core` schema version; `impkeeper-cli` `registry_command*`, `setup_command*` and their tests; `impkeeper-security` product API and remote routes with tests; `ui/` registry client, version literals, fixtures and tests; `scripts/mvp/`; version and schema literals in existing tests; the contracts above, their changelogs and this brief.

**Acceptance checks.** Remote-form roots are `invalid_root` with no directory created and nothing written through flags, manifest, terminal wizard, setup manifest, setup wizard and product API draft; filters are stored, shown by dry run, refused before the first write when invalid or secret-shaped, and a differing value on setup resume is `setup_conflict`; manifest dry run and terminal review agree on a fresh, a partial and an activated installation; a copied profile equals its source in the three copied fields; extension sections are refused and the empty selection is recorded without any extension row.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Result (2026-12-28, local fixtures).** Built as above; filters are stored only, and real extension install and activation stay with WP09. Review findings fixed. Local gates: `cargo fmt --all --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings` clean; `cargo test --locked --workspace --no-fail-fast` 1794 passed, 0 failed (`setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `registry_cli` 5, `registry_wizard` 2, `docs_links` 1, storage `registry` 10); in `ui/`, `format:check`, `lint`, `typecheck`, `policy:check` and `build` clean, `test` 562 passed, Playwright `live-workspace.spec.ts` and `chat.spec.ts` 36 passed with system Chromium; `gitleaks dir` over the changed files found no leaks. `scripts/pre-push.sh --base origin/master` passed with 1795 tests, 0 failed. Independent review required changes; they were fixed before the implementation commit and the focused re-review approved.

**Recorded and enforced.** Remote-form roots are refused before any write; a relative root whose first segment contains `:` must be written as `./name:x`, and a network filesystem mounted at a local path is not detected. A profile copy (terminal only) copies `instructions`, `preferred_model` and `autonomy_level`; a project stores only the profile slug. The indexing filters are stored only: nothing reads or enforces them, and there is no CLI flag or UI for them. Setup records the empty extension selection and refuses extension sections; install and activation stay with WP09. Manifest and wizard equality is covered by `manifest_and_wizard_agree_on_fresh_partial_and_activated_installations` (`setup_wizard`). Versions: SQLite schema 47, product API 25, interface contract 56.

Accepted 2026-12-28 under the standing owner approval: [PR #24](https://github.com/Andre1Becker/ImpKeeper/pull/24), [CI run 52399800342](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52399800342) on `86e699a629fe26c5c5e92c71c55950425eb12a4b`, all four jobs green. Fixture evidence only, no live provider call. This closes neither the Round 25 remainder nor a gate.

## Slice 14 — effective project/profile autonomy and persistent overrides (beta S4)

Status: accepted 2026-12-29 under the standing owner approval with fixture evidence, [CI run 52414363485](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52414363485) on `7b71664`, all four jobs green ([PR #25](https://github.com/Andre1Becker/ImpKeeper/pull/25)); no live provider call. The proposal was recorded under the same approval before implementation. This closes neither the Round 25 remainder nor a gate.

**Gap analysis (code at `af1cb79`).** The items of the [beta row S4](../work-plan/beta-release-ready.md):

| Item | State | Evidence |
|---|---|---|
| Stored level | present, unread | `agent_profiles.autonomy_level` (`migrations/0042_project_registry.sql`, `crates/impkeeper-storage/src/registry.rs:276`, default `autonomous`, `:28`). Its only readers are the record, list and audit paths (`registry.rs:730`, `:751`, `registry_command.rs:394`). |
| Effective level | missing | No resolution exists. The one policy decision that can write takes a `Profile` declared by the caller (`crates/impkeeper-orchestrator/src/file_changes.rs:132`, `:171`, `:296`; [ADR 0183](../adr/0183-wp05-file-change-authority.md): "the library cannot prove it"), so a project with an `observer` profile can be written with `Profile::Developer`. |
| Persistent override (Q306, Q309) | missing | No table, record, command or route. `ProjectPolicy` and `PolicyEngine::set_project_policy` (`crates/impkeeper-security/src/policy.rs:62`, `:101`) are in-memory, set by library hosts and fixtures only, and hold no profile. |
| Audit of a change | missing | Creation writes `policy_change` (`registry_command.rs:466`); nothing can change a level. |
| Report read of the runner and service | no gap in decisions | The dispatch evaluates `Profile::Observer` at `R0Observe` (`crates/impkeeper-runtime/src/lib.rs:836`). Every storable level allows `R0Observe` (`policy.rs:155`, `:167`), so wiring the level there changes no decision and no test could prove it. The impact admission uses `Autonomous` only to find denials (`orchestrator/src/impact.rs:87`). |
| Other policy evaluations | no production caller | Shell, browser, dry-run and handoff dispatch take their profile from the caller and are called only by fixtures and tests (`run_dry_run` from `cli/src/dry_run.rs`, `run_shell` from `shell_fixture.rs`, `run_browser` from `browser_fixture.rs`). |
| Invariants (Q310) | present | Cross-project, isolation and budget denials precede the profile (`policy.rs:119`–`:133`); file changes refuse secrets, emergency stop and over-budget admission independently of the profile. Provider spend and redaction take no profile input. |

**Objective.** Resolve the effective level deterministically (project override, else the agent profile's override, else the agent profile's level, else `autonomous` for an id without a project record); make the file-change boundary use it instead of a caller-declared profile; store, audit and clear overrides through one CLI command ([ADR 0193](../adr/0193-wp01-effective-autonomy.md)).

**Non-goals.** Wiring the level into the read-only report read (above) or into the fixture-only dispatchers; a product API route or UI (no autonomy write route exists to copy); the Q50 owner-session or passkey proof for the change; grants and security-level or preset overrides; editing profile records; provider calls.

**Contracts.** [Registry](../contracts/registry-contracts.md#autonomy-overrides) (version 3, SQLite schema 48, additive migration `0048_autonomy_overrides.sql`), [orchestrator](../contracts/orchestrator-contracts.md#reversible-file-changes) (version 49: the file-change calls lose their `profile` argument), [security](../contracts/security-contracts.md#policy-and-approval-contract). Product API and interface contract unchanged.

**Allowed files.** `migrations/0048_autonomy_overrides.sql`; `impkeeper-storage` `autonomy.rs`, `lib.rs`, migrations and tests; `impkeeper-core` version constants; `impkeeper-orchestrator` `file_changes.rs` and tests; a `policy.rs` test in `impkeeper-security`; `impkeeper-cli` `main.rs`, `registry_command.rs` and tests; version and schema literals in existing tests and the CLI orchestrator fixture; the contracts above, the foundation contract's schema row, their changelogs, the ADR index, this brief and the WP02/WP05 cross-references.

**Acceptance checks.** Resolution order for each tier; `observer` (profile or override) cannot modify while `autonomous` writes; a changed override changes the next write in both directions; set and clear audit actor, time, previous and new value; without `--confirm` nothing is written; unknown level, project or profile is refused; an unreadable record refuses the write; at `autonomous` by override another project, the emergency stop, a secret, a project-policy denial and an over-budget admission still refuse.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Result (local, 2026-12-29).** `cargo test --locked --workspace --no-fail-fast` 1798 passed, 0 failed; focused: storage `autonomy` 1, orchestrator `reversible_file_changes` 12, CLI `registry_cli` 6, `cli` 10, `doctor` 26, security `policy` 10, `docs_links` 1 passed; pre-push 1799 passed; `cargo fmt --all --check`, workspace clippy `-D warnings` and `gitleaks` over the changed files clean. Independent review approved with no blocking finding; its findings are applied (no separate re-review). [CI run 52414363485](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52414363485): `checks`, `commit-policy`, `desktop` and `ui` succeeded.

**Open remainder and limits.**

- No production effect yet: an override changes nothing under `run`, `serve` or chat. Only the library file-change calls consult the level, and they have no production caller. Report reads, chat replies and the other dispatchers are unaffected, although `autonomy show` prints an `effective` level. Owner: WP05, with the first production file-change caller and any further dispatcher or chat wiring.
- Q309's high-assurance confirmation for R4 and its dashboard or product API change route are not met; `--confirm` is a host confirmation only. Owner: WP02.
- Q311 reaches running tasks only at their next file-change call; a write already past the check is not stopped.
- Unregistered project ids now resolve to `autonomous`, also where a library host could previously pass `Observer`; they cannot be overridden ([ADR 0193](../adr/0193-wp01-effective-autonomy.md)).
- `autonomy show` and unconfirmed plans refuse `autonomy_unavailable` on a database older than schema 48; a confirmed change migrates it.
- No override test covers provider spend gates. That they take no autonomy input rests on code structure; an exhausted budget at `Autonomous` is covered by policy unit tests only.
- `--confirm` is a host flag, not the Q50 owner-session or passkey proof. A write refused after the `started` audit entry adds a `failed` entry (best effort).

## Slice 15 — guarded setup writes, review and activation over the product API (beta S5)

Status: accepted 2026-12-29 under the standing owner approval for beta S5, with fixture evidence only; implementation `ff94e21`, [CI run 52429874823](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52429874823), all four jobs passed. Cross-link: [WP13](WP13-live-ui-dashboards.md).

**Gap analysis (code at `878ed31`).** The items of the [beta row S5](../work-plan/beta-release-ready.md):

| Item | State | Evidence |
|---|---|---|
| Shared step contract and validation | present, CLI only | `Plan::validate` and `Plan::apply` are private to the CLI binary (`crates/impkeeper-cli/src/setup_command.rs:298`, `:678`). |
| Guarded step writes | missing | `apply` runs all five steps and the activation in one call (`setup_command.rs:694`–`:751`). The only setup route is the read `GET /api/v1/setup` (`crates/impkeeper-security/src/remote.rs:2057`, `:4931`); `ProductControlSource` has no setup method. |
| Review without writing | missing over the API | `--dry-run` only (`setup_command.rs:128`, `:641`). |
| Activation | missing over the API | Storage `activate_setup` requires all five steps (`crates/impkeeper-storage/src/setup.rs:277`); no route calls it. |
| Stale step refusal | missing | The record has no revision (`setup.rs:29`–`:35`). Steps are only added and never change (`:251`–`:270`), so the number of recorded steps is a monotonic revision without a migration. |
| Refusal after activation | present in storage and plan | `already_activated` (`setup.rs:248`, `:289`, `setup_command.rs:306`); no API write reaches it. |
| Never echo credentials | present for the CLI manifest | Secrets are file references and `secret_in_manifest` refuses their content (`setup_command.rs:401`–`:409`). CLI errors are free text, so a route needs a closed label mapping. |
| Owner role, read-only, CSRF, audit conventions | present, to reuse | `remote.rs:1439` (read-only), `:2884` (owner), `:3331` (audit before mutation), `:577` (source attached after start). |

**Objective.** `POST /api/v1/setup/review`, `POST /api/v1/setup/steps/{step}` and `POST /api/v1/setup/activate` on the write-capable `serve`, running the CLI's own plan and step code ([ADR 0194](../adr/0194-wp01-setup-write-routes.md), [setup contracts](../contracts/setup-contracts.md#product-api-setup-writes)). Product API contract 26.

**Non-goals.** UI rendering (S6); the closing `doctor` report over the API (S6); a first task; a record reset or edit; new manifest fields, record version or SQLite schema; provider requests; restricting installations without a record.

**Contracts.** [Setup](../contracts/setup-contracts.md#product-api-setup-writes), [product API](../contracts/product-api-contracts.md) version 26, [interface](../contracts/interface-contracts.md) 57 (mirror literal only).

**Allowed files.** `impkeeper-security` `product_api.rs`, `remote.rs` and tests; `impkeeper-cli` `setup_command.rs`, `setup_command/`, `serve.rs` and tests; contract version literals in tests, UI, fixtures and `scripts/mvp/`; the contracts above and the interface changelog, ADR 0194 and its index, this brief, the WP13 brief, the roadmap and package index.

**Acceptance checks.** Real `serve` over loopback with a paired owner: exact response key sets; `401` anonymous, `403 owner_required`, read-only refusal, unknown keys refused; review equals the CLI `--dry-run` and writes nothing; each step commits and resumes a partial record; stale revision `version_conflict`, wrong order `step_out_of_order`, after activation `already_activated`; `policy_change` `started` and `allowed`; canary token, passphrase and provider key absent from responses and audit rows; activation refused while a step is missing, then `GET /api/v1/setup` reports `activated`; CLI setup tests stay green.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Result (local, 2026-12-29, fixtures).** Built as above. A review is audited like a write, and the three secret inputs may not name one of the service's own files. `cargo fmt --all --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings` clean; `cargo test --locked --workspace --no-fail-fast` 1805 passed, 0 failed (`setup_api` 6, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `setup_activation` 1, `service_product_api` 46, `docs_links` 1); `gitleaks dir` over the changed files found no leaks. In `ui/`, run before the review: `format:check`, `lint`, `typecheck`, `policy:check` and `build` clean, 562 unit and 36 e2e tests passed; the review fixes change no UI file, so e2e was not rerun. `scripts/pre-push.sh --base origin/master` passed with 1496 Rust tests of the affected packages, 0 failed, and repeated the UI checks without e2e. Independent review approved with no blocking finding; its two important and its minor findings are applied in `ff94e21`, and the focused re-review approved.

**Limits.**

- Every request carries the complete valid manifest.
- An owner session can name server files; [ADR 0194](../adr/0194-wp01-setup-write-routes.md#consequences) states what remains, including an owner-only file sent as a credential to a chosen `base_url`.
- Side effect of reserving the service's own files: a service started with the setup-issued `owner.token` (or with a `--provider-route` whose passphrase file the draft names) refuses to resume setup over the API with `invalid_path: enrollment_token_file` (or `invalid_path: passphrase_file`). It fails closed. Workaround: pair the service with a separate token file, or resume with the CLI. S6 has to document this.
- `serve` still needs `--project`, `--project-root` and a model route before setup exists, and does not load a route file that setup writes (S6).
- Activation over the API runs no closing `doctor` (S6).
- A read-only service answers `403 route_not_allowed`, the existing convention.
- A review is audited and answers `503 source_unavailable` if its `allowed` audit row fails; the audit-failure paths of a review have no test.
- No migration: the revision is the number of recorded steps. `ui/README.md` still names interface contract 17; that predates this slice and stays open.

## Slice 16 — remaining read-only doctor coverage (beta S7)

Status: accepted with fixture evidence under the standing owner approval for beta S7; implementation `9dff11f`, [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850) with all four jobs green. No live evidence is claimed.

**Gap analysis (code at `f30ac96`).** The items of the [beta row S7](../work-plan/beta-release-ready.md):

| Item | State | Evidence |
|---|---|---|
| Existing coverage | eight checks, none for the five areas | `crates/impkeeper-cli/src/doctor.rs:26`–`:33`, `:930`–`:940`; `doctor.setup` states that recorded files are not checked (`:816`). |
| Vault | missing | No check. The record names the vault and passphrase files (`setup_command.rs:659`–`:666`); the vault refuses a wider mode, foreign owner, hard link, oversize file or untrusted parent (`crates/impkeeper-security/src/vault.rs:293`, `:372`–`:387`). |
| Owner auth metadata | missing | No check. The record names the enrollment token file (`setup_command.rs:655`–`:658`); the reader refuses symlinks, non-files and oversize files (`enrollment.rs:133`–`:150`). |
| Provider routes | missing | No check. The record names the route file (`setup_command/provider.rs:149`–`:160`); `load_provider_route` validates it but also opens the vault and passphrase files (`provider_route.rs:262`, `:344`). |
| Consent | missing | No check. A read-only registry reader exists (`crates/impkeeper-providers/src/capability.rs:555`, `:930`). |
| Emergency stop | missing | No check. State lives in `emergency_stop_state` in the state database; the storage reader needs a writable-type `Database` (`crates/impkeeper-storage/src/emergency_stop.rs:342`). |
| Record details over a read-only connection | missing | `read_setup_progress` returns step names only (`crates/impkeeper-storage/src/setup.rs:90`); `setup_record` needs a `Database` (`:186`). |
| Strict exit codes, stable IDs | present | `doctor.rs:878`, `:968`; new IDs are appended. |

**Objective.** Append `doctor.vault`, `doctor.owner_auth`, `doctor.provider_routes`, `doctor.provider_consent` and `doctor.emergency_stop` to [doctor contract v1](../contracts/doctor-contracts.md), in this order. Paths come from the setup record.

**Non-goals.** No unlock or decryption, no read of vault, passphrase or token content, no write, migration, network or `--fix`; no new CLI flag, schema or contract version; no checks for files the setup record does not name.

**Contracts.** [Doctor](../contracts/doctor-contracts.md) check table. `DOCTOR_CONTRACT_VERSION` stays 1: checks are only appended.

**Allowed files.** `crates/impkeeper-cli/src/doctor.rs`, `crates/impkeeper-cli/src/provider_route.rs` (split parsing from the referenced-file checks, no behaviour change), `crates/impkeeper-cli/tests/doctor.rs`, read-only helpers in `crates/impkeeper-storage` (`setup.rs`, `emergency_stop.rs`), one constant made public in `crates/impkeeper-security` (`enrollment.rs`), `.github/workflows/ci.yml` (check-ID list), the doctor contract, this brief, the roadmap and package index.

**Acceptance checks.** `tests/doctor.rs` runs the binary against fixtures for the ok, info, warn and fail states of each new check, `--strict` exit codes, human and JSON agreement, an unchanged data directory, no token, passphrase or vault content in output, and fail-closed unreadable sources.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Stays open.** Token stores (subscription OAuth, enrollment, session and grant stores) and hand-written route files are named only on command lines, so the doctor cannot find them. Durable task state, quota, knowledge, extension and UI checks stay with their packages.

**Result (2026-12-29, local fixture evidence).** The five checks are implemented. The independent review blocked on one finding and raised one important and four minor ones; the fixes were applied and the focused re-review approved:

- The registry-schema remediation no longer names `impkeeper migrate`, which switches the registry to WAL; it names `serve` or `run` with `--provider-route`.
- Metadata refusals of the real readers are now reported: passphrase file without owner-read bit, hard-linked or over 514 bytes; unreadable route references; hard-linked token file.
- Fixtures were added for vault size, passphrase non-file and the CA file; the emergency-stop `migrate` path is quoted.

Commands and counts: `cargo fmt --all --check` clean; `cargo clippy --locked --workspace --all-targets -- -D warnings` clean; `cargo test --locked --workspace --no-fail-fast` 1811 passed, 0 failed (of these `doctor` 32, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `setup_api` 6, `setup_activation` 1, `provider_route` 11, `docs_links` 1, `impkeeper-security` library 247, `impkeeper-storage` library 7); `scripts/pre-push.sh --base origin/master` passed; gitleaks on the changed files found no leaks. Implementation [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850): `commit-policy`, `checks`, `ui` and `desktop` succeeded.

**Limits.**

- Metadata only: the vault, passphrase, credential and token files are never opened, so a wrong passphrase or invalid token content is not detected.
- Only files the setup record names are covered, plus what the route file names. Token stores and route files passed only on a command line are not.
- An absent passphrase file is `info` in `doctor.vault`; `doctor.provider_routes` reports `fail` when the route names it.
- Check 12 recognises `registry schema is not current` by the `RegistryError::Migration` message string. A typed variant would need a change in `impkeeper-providers`.
- Foreign file owners and the upgrade of an older registry through `serve` or `run` are untested.
- Metadata refusals: the passphrase file warns when hard-linked, over 514 bytes or without owner-read (`0o400`); referenced route files without `0o400` fail; a hard-linked token file warns.
- The registry remediation names `serve` or `run` with `--provider-route`, never `migrate`.
- `DOCTOR_CONTRACT_VERSION` stays 1; check IDs 9–13 are appended and the CI check-ID list includes them.
- Open, non-blocking (re-review observation): the readability closure in `doctor.provider_routes` omits `valid_cli_path`, so a path over 1024 bytes or with control characters could show `ok` while `load_provider_route` rejects it.
- Open: older `database_remediation` strings remain unquoted.

## Slice history

- [Remaining read-only doctor coverage](#slice-16--remaining-read-only-doctor-coverage-beta-s7) — accepted 2026-12-29 with fixture evidence; workspace 1811 passed (147 suites), `doctor` 32, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `setup_api` 6, `setup_activation` 1, `provider_route` 11, security library 247, storage library 7, `docs_links` 1 passed, clippy and fmt clean, pre-push passed, gitleaks clean; block fixed and focused re-review approved; [CI run 52450048850](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52450048850)
- [Guarded setup writes, review and activation over the product API](#slice-15--guarded-setup-writes-review-and-activation-over-the-product-api-beta-s5) — accepted 2026-12-29 with fixture evidence; workspace 1805 passed, `setup_api` 6, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `setup_activation` 1, `service_product_api` 46, `docs_links` 1 passed, clippy and fmt clean, pre-push passed (1496 Rust tests of the affected packages, 562 UI unit tests, UI gates), gitleaks clean, UI e2e 36 passed before the review and not rerun (no UI file changed by the fixes); review and focused re-review approved; [CI run 52429874823](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52429874823)
- [Effective project/profile autonomy and persistent overrides](#slice-14--effective-projectprofile-autonomy-and-persistent-overrides-beta-s4) — accepted 2026-12-29 with fixture evidence; workspace 1798 passed, storage `autonomy` 1, `reversible_file_changes` 12, `registry_cli` 6, `cli` 10, `doctor` 26, `policy` 10, `docs_links` 1 passed, clippy clean, pre-push 1799 passed, gitleaks clean; review approved; [CI run 52414363485](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52414363485)
- [Project root, profile inheritance, indexing filters and extension default](#slice-13--project-root-profile-inheritance-indexing-filters-and-extension-default-beta-s3) — accepted 2026-12-28 with fixture evidence; workspace 1794 passed, `setup_cli` 20, `setup_wizard` 6, `setup_interactive` 10, `registry_cli` 5, `registry_wizard` 2, storage `registry` 10, UI 562 unit and 36 e2e passed, clippy and fmt clean, pre-push 1795 passed; focused re-review approved; [CI run 52399800342](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52399800342)
- [Privacy and budget setup sections](#slice-12--privacy-and-budget-setup-sections-beta-s2) — accepted 2026-12-28 with fixture evidence; `setup_cli` 17, `setup_wizard` 4, `setup_interactive` 10, `setup_activation` 1, clippy clean, pre-push 489 passed; focused re-review approved; [CI run 52376834497](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52376834497)
- [Interrupt and resume evidence for the core setup steps](#slice-11--interrupt-and-resume-evidence-for-the-core-setup-steps-beta-s1) — accepted 2026-12-28 with fixture evidence; review fixes re-reviewed
- [Provider step of the setup manifest](#slice-10--provider-step-of-the-setup-manifest) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Setup progress route and live setup notice](#slice-9--setup-progress-route-and-live-setup-notice) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Shared first-run progress](#slice-8--shared-first-run-progress) — accepted 2026-12-28 with fixture evidence
- [Interactive start of the first-run wizard](#slice-7--interactive-start-of-the-first-run-wizard) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Activation enforcement](#slice-6--activation-enforcement) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Closing `doctor` run of `setup`](#slice-5--closing-doctor-run-of-impkeeper-setup) — 2026-12-28, fixture evidence

- [Doctor setup check](#slice-3--doctor-setup-check-proposal) — accepted 2026-12-28 with fixture evidence
- [`project new` and `profile new` terminal wizards](#slice-4--project-new-and-profile-new-terminal-wizards-proposal) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
Accepted slice proposals and their results are recorded verbatim in the [WP01 slice evidence](evidence/WP01-foundation-slices.md). New accepted slices add one line here and their detail there.

- [Interactive `impkeeper setup` wizard](#slice-2--interactive-impkeeper-setup-wizard-proposal) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Setup record and non-interactive `impkeeper setup`](#slice-2026-12-28--setup-record-and-non-interactive-impkeeper-setup-proposal) — accepted 2026-12-28 with fixture evidence; review fixes not re-reviewed
- [Accepted slice — Round 23 installation doctor core checks (`impkeeper doctor`)](evidence/WP01-foundation-slices.md#accepted-slice--round-23-installation-doctor-core-checks-synapbench-doctor)

## Result

Per-slice results are in the [slice evidence](evidence/WP01-foundation-slices.md#result):

- [2026-12-16 — implementation and local acceptance checks complete (awaiting owner review / first CI run)](evidence/WP01-foundation-slices.md#2026-12-16--implementation-and-local-acceptance-checks-complete-awaiting-owner-review--first-ci-run)