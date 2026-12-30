# WP01 · Records 03

[Previous](records-02.md) · [Index](../../WP01-foundation.md) · [Next](records-04.md)

## Slice 10 — provider step of the setup manifest

Proposal under standing owner approval (Round 25 Q299, "providers and model activation"): an activated installation can run a task without hand-seeding vault credential, consent, broker grant and route file. Objective: an optional `[provider]` manifest section for one `openai_compatible` primary route, applied through the existing audited `vault put`, `provider-consent` and `broker-grant` paths. Contract: [setup contracts](../../../contracts/setup-contracts.md#provider-section); the API key comes only from an owner-only file, consent is explicit, there is no failover, paid fallback, provider call, schema migration or new mandatory step.

Allowed files: `impkeeper-cli` setup, vault and broker-grant modules and tests, the credential file reader and a read-only grant store open in `impkeeper-security`, the setup file protection in `impkeeper-storage`, setup contracts and this brief. Budget: one session, local fixtures only, no live provider calls or paid services. Non-goals: wizard prompts, UI and product API, failover, subscription OAuth, budget, privacy and extension steps.

Acceptance: setup with the section followed by `impkeeper serve --provider-route` completes a task against a loopback TLS fixture; missing consent, a missing or group-readable credential file, the key in the manifest and a differing route file or credential write nothing; an interrupted run resumes; `--dry-run` writes nothing; the key is in no output or database. No independent review or acceptance is claimed, and no gate or package is closed.

Local evidence (fixtures only): `cargo fmt --all --check` and `cargo clippy --locked -p impkeeper-cli -p impkeeper-storage -p impkeeper-security --all-targets -- -D warnings` clean; the CLI test targets `operator_seeding` (28, including the two new ones), `setup_cli`, `setup_wizard`, `setup_interactive`, `setup_activation` and `registry_cli`, the `impkeeper-security` `secret_input` and `broker` unit tests, the `impkeeper-storage` tests and `docs_links` passed. No live provider call was made. CI [run 52331559252](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52331559252) passed all four jobs on `cf4438b` ([PR #18](https://github.com/Andre1Becker/ImpKeeper/pull/18)).

Independent review of `cf4438b`: changes required. Fixed: a symlinked `ca_certificate_file` passed validation and dry-run and failed after all writes (now `invalid_path: ca_certificate_file` before the first write, with a test); publishing the route file could remove a staging file it had not created; the contract named the wrong audit actor for the grant. The fixes were not re-reviewed.

Accepted 2026-12-28 under the standing owner approval: [CI run 52336034579](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52336034579) on `82d02a1`, all four jobs green (before the rebase onto the docs-only `9a200f5`). Fixture evidence only, no live provider call; open: wizard prompts, UI, failover, budget, privacy and extension steps, adding a provider to an activated installation. No gate or package is closed.

## Slice 11 — interrupt and resume evidence for the core setup steps (beta S1)

Recorded under the standing owner approval for beta S1.

**Gap analysis (code at `d08bda1`).** The four items of the [beta row S1](../../../work-plan/beta-chat-setup.md) are already bound to audited writes; no new command or step is missing. `setup_command.rs` gives every unrecorded step a `policy_change` `started` and `allowed` entry around its write. `deployment_mode` is a record only. `owner_authentication` issues the token with the same functions as `enrollment issue`. `vault` runs `vault init` itself, with its `intent` entry. The unlock mode (Q299, Q41) is a value of the `vault` step: only `manual` exists, and a taken-over or resumed vault must unlock with the passphrase file and have that mode. `setup` leaves nothing unlocked and no unlock state is persisted, so there is no unlock state a separate step could commit; `serve` with a provider route unlocks in memory at each start (`broker.unlock_vault`, `VaultUnlocked` audit row); vault lock and unlock controls are beta row U3. Missing is evidence: the tests interrupt only before `projects`, assert no setup step audit entry and do not cover a missing token, a wrong passphrase file or another stored unlock mode on resume.

**Objective.** Prove the row's exit test with the real CLI: interrupt the record write of `deployment_mode`, `owner_authentication`, `vault`, `agent_profiles` and `projects` in turn (each after that step's own write), then the activation write, resume, and show that the token and vault are not written again, recorded values are kept, nothing activates early and each step has its audit entries. One exception: after an interrupted `deployment_mode` record write there is no setup record, so the installation is not yet restricted (the open deviation in the [setup contracts](../../../contracts/setup-contracts.md)); the test asserts `not_started` there and checks no refusal.

**Non-goals.** Production code, new commands or steps, unlock modes other than `manual`, deployment mode behaviour, auditing the standalone `enrollment issue`, UI and product API, skippable steps, schema or version changes.

**Contracts.** [Setup contracts](../../../contracts/setup-contracts.md#steps), unchanged in behaviour; one sentence states that unlock is part of the `vault` step.

**Allowed files.** `crates/impkeeper-cli/tests/setup_cli.rs`, `docs/contracts/setup-contracts.md` and this brief. A defect that the tests find is reported before production code changes.

**Acceptance checks.** `setup_cli`: the five step interruptions and the activation interruption on one installation, with status `partial` and `profile new` refused once a record exists (not after the first interruption), unchanged token and vault bytes and earlier step records, one `vault init` entry, exact `started`/`allowed` counts per step and activation, and no token or passphrase in output or audit rows; on resume a missing token, a wrong passphrase file and a stored non-`manual` unlock mode are refused without recreating anything. Existing setup tests, fmt and CLI clippy `-D warnings`.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

Local evidence (fixtures only): `setup_cli` 12, `setup_wizard` 4, `setup_interactive` 10 and `setup_activation` 1 passed; `cargo clippy --locked -p impkeeper-cli -p impkeeper-storage -p impkeeper-security --all-targets -- -D warnings` clean; `scripts/pre-push.sh --base origin/master` passed with 484 tests. Its first run had 483 passed and one failure in `live_evidence_controls` (429 retry-after case), outside this slice's changes; the unchanged rerun passed. Independent review required changes (a false unlock-state sentence and wording gaps, including the untested activation interruption); all were fixed in `bd8d20b` and the focused re-review approved.

Accepted 2026-12-28 under the standing owner approval: [PR #22](https://github.com/Andre1Becker/ImpKeeper/pull/22), [CI run 52368562401](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52368562401) on `bd8d20b98b530bf8d3a9f250381a866e3f6b0298`, all four jobs green. Fixture evidence only; no production code changed. The early-activation exception after an interrupted `deployment_mode` record write remains open. This closes neither the Round 25 remainder nor a gate.


## S1 activation boundary — prior blocked investigation

Historical result: blocked, no production change in that investigation. Reviewed at `a8c7954` with the docs-only phase 1 exit review `117bd14` (`aeaa07c`) carried on branch `beta-s1-activation`. Local fixtures only; no provider call, paid spend or external write.

**Required boundary.** A fresh installation with no setup record and an interrupted first `deployment_mode` record write must refuse task execution and `project new`/`profile new` before activation (Round 25 Q297/Q300/Q303; [setup contracts](../../../contracts/setup-contracts.md#activation-enforcement)).

**Current behavior (real CLI / existing fixtures).**

- Fresh state database, no setup record: `profile new --db state.db --audit-db audit.db --name Helper` exits 0 and creates `helper`; `project new ...` exits 0 and creates the project directory. Both should be refused with `setup.incomplete`.
- Interrupted first `deployment_mode` write (real CLI, `CREATE TRIGGER ... BEFORE INSERT ON setup_steps WHEN NEW.step = 'deployment_mode'`): `setup` exits 1 with `setup_record_unavailable`; `setup status` reports `state: not_started`, `record: null`; only `state.db.setup-lock` and the `started` audit row remain; a following `profile new ... --name Early` exits 0 and writes `early`. The existing `setup_cli` interruption test asserts `not_started` at this point and only calls `refuses_new_profile` once a record exists (`crates/impkeeper-cli/tests/setup_cli.rs:465-472`).
- Missing setup record still runs tasks: the existing fixture `cli_run_completes_task_persists_evidence_and_second_run_finds_no_task` runs `impkeeper run` on a fresh schema-50 database with no setup record and completes a task (`crates/impkeeper-cli/tests/headless_runner.rs`, passes 1/1).
- Existing `setup_activation` proves only a started, unactivated record: `a_partial_setup_holds_tasks_and_creation_until_it_is_activated` passes 1/1 and never exercises a missing record.

**Why no narrow production change.** `require_activated` treats a missing record as unrestricted (`crates/impkeeper-storage/src/setup.rs:177-194`), and the registry wrapper also returns early when the state database does not exist (`crates/impkeeper-cli/src/registry_command.rs:397-402`). Migrating any database to schema 50 creates the empty `setup_record`/`setup_steps` tables, so a fresh installation, an interrupted first `deployment_mode` write and an existing pre-setup installation have the same durable state: an empty setup record table. There is no stored legacy marker or documented non-setup flag. The setup contract explicitly states the missing-record deviation is open.

An experimental change to `require_activated` requiring an activated row (no table or no activated row is `setup.incomplete`), built and tested locally then reverted, confirms the broad breakage:

| Target | Result under the experimental guard |
|---|---|
| `setup_activation::a_partial_setup_holds_tasks_and_creation_until_it_is_activated` | passed 1/1 |
| `registry_cli::flags_create_list_and_audit` (fresh DB profile and project creation) | failed 1/1 (`setup.incomplete`) |
| `headless_runner::cli_run_completes_task_persists_evidence_and_second_run_finds_no_task` (fresh DB task execution) | failed 1/1 (`setup.incomplete`) |
| `impkeeper-storage --test claim_peek` | 5 of 8 failed |
| `impkeeper-orchestrator --test service_loop` | 39 of 43 failed |

The same no-record route is used by the other registry/provider/conversation/service CLI fixtures and by the documented manual host flows: `scripts/mvp/live-*.sh` and the `docs/runbooks/mvp-demo.md` procedures start `impkeeper run`/`serve` on a fresh database without `setup`. A library-only bypass would be a silent production bypass; updating every fixture and runbook to seed or activate setup is a broad cross-package change outside this slice's allowed files. `doctor` is also inconsistent with Q300 for this case: `doctor.setup` reports `not_started` as `info` (`crates/impkeeper-cli/src/doctor.rs:853-858`, [doctor contracts](../../../contracts/doctor-contracts.md)) rather than `warn` with `setup.incomplete`.

**Decision needed.** Either (a) add an explicit durable legacy/upgrade marker or documented non-setup route and migrate fixtures/runbooks deliberately, or (b) require setup activation for all non-setup routes and update the affected CLI/orchestrator/storage fixtures, runbook scripts and `doctor.setup` in a separately scoped slice with an ADR. Until one is chosen, forcing a no-record refusal would break documented manual service/runner behavior and dozens of unrelated tests, so the deviation stays open and this evidence does not claim the S1 boundary or the phase exit.

## S1 implementation — explicit activation

**Scope and budget (before implementation).** WP01 S1 only, under standing owner approval. Require the existing durable activation record for install-facing task execution and project/profile creation. Evaluate operator-led adoption using the same manifest and exact existing configuration; no legacy allowlist, schema/contract version allocation, provider calls, paid spend, H4 rerun or work on S6/H2.

**Allowed files.** Setup/doctor/registry and run/serve entry-point code in `impkeeper-cli`, activation/claim code in `impkeeper-storage`, runner/service gate code in `impkeeper-orchestrator`, product API registry and task submission admission in `impkeeper-security` (no chat/budget changes); affected local fixtures in those crates, including CLI scenario fixtures that own disposable databases (never a caller-supplied path). Setup/doctor and affected product API contracts, a standalone ADR, setup-related runbooks and their bootstrap scripts, and this evidence record. Shared index edits are reserved until ownership is clear (D6 PR #45 and the Phase 1 review touch shared documentation). No changes in the primary checkout.

**Acceptance and tools.** Use disposable state/audit stores and local fixture routes only. Prove missing-state and pre-record interruption refusal (CLI and service/runner), inspect stored work and registry state, check doctor, preserve initialized token/vault across resume, prove post-activation operations, matching legacy adoption and mismatch/dry-run refusal, and unattended manifest bootstrap. Rust focused tests, independent review, repository pre-push gates and PR CI; reuse the earlier H4 evidence without executing it.

**Verification scope addition.** Regenerate the Rust-produced UI API response golden for the activated setup-progress fixture only; no UI behavior changes. Review the generated field delta, verify Rust parity and run the repository UI/data fixture gates.

**Local verification.** `scripts/pre-push.sh --base origin/master` passed on `a40a5be` in 657 s (exit 0), including format, lint, docs links, secret scan, shell syntax, UI checks, and affected Rust tests; no H4 rerun. **Result (accepted under standing approval).** The existing activated setup record is now required; there is no implicit grandfathering or schema change. CLI, service/runner, storage claim and product API refusals leave task and registry state unchanged. A missing database can still be created/migrated by run/serve startup; this does not create a task. Doctor reports `setup.incomplete` before the first record, including first-step rollback. The same validated manifest can adopt matching legacy registry entries, token and vault without changing retained task/event state. The [compatibility decision](../../../adr/0207-wp01-explicit-setup-activation.md) and [bootstrap runbook](../../../runbooks/setup-bootstrap.md) cover the operator path. The historical owner-local restart script was not edited; the repository-owned replacement is covered by loopback fixtures.

**Review and coordination.** Two independent reviews found no activation bypass and identified stale doctor fixtures, a dry-run that persisted bootstrap files, an isolation precheck ordering issue and missing API task-refusal coverage. The fixes preserve strict doctor behavior, use an anonymous preview manifest, reject replacing a different manifest, check disposable paths before opening scenario databases and exercise authenticated refusal before setup. D6 PR #45 merged before the branch was rebased; its shared index entries and analytics changes were retained. Only the Phase 1 row was updated in the beta index; the primary checkout's unrelated changes were not staged or edited. No live provider calls, spend, H4 rerun, S6/H2 implementation or phase exit.


Accepted 2026-12-30 under the standing owner approval: [PR #47](https://github.com/Andre1Becker/ImpKeeper/pull/47), [CI run 52755466311](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52755466311) on `a40a5be83ba0a4923eba71482966a82bda2d9120`, all four jobs green. Local repository gate on `a40a5be`: 1,714 passed, 0 failed, 0 ignored across 133 suites, exit 0. Fixture evidence only; no live provider call, paid spend or H4 rerun. This makes S1 implemented, independently reviewed and CI-recorded; it does not close Phase 1, S6/H2 remain open and no phase exit is recorded.
