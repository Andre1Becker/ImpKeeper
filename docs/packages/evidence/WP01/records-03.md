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
