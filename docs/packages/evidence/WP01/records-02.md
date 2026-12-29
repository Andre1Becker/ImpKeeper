# WP01 · Records 02

[Previous](records-01.md) · [Index](../../WP01-foundation.md) · [Next](records-03.md)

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

**Objective ([Q297](../../../round-25-decisions.md)).** `impkeeper` without a subcommand on a terminal is an interactive start: it reads the setup record at the default data directory and, when the record is missing or partial, runs the same terminal wizard, resuming at the first missing step; when it is activated it prints the `setup status` JSON and exits 0. Without a terminal the invocation stays an argument error (exit 2) and writes nothing. [Contract](../../../contracts/setup-contracts.md#interactive-start).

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
