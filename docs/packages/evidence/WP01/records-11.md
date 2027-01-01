# WP01 · Records 11

[Previous](records-10.md) · [Index](../../WP01-foundation.md)

## Slice proposal — task-bound shell dispatch applies the effective project/profile autonomy (beta S4 continued)

Recorded under the standing owner approval for beta S4 continued, before implementation (slice 1 of batch 22). Scope: the [beta S4 row](../../../work-plan/beta-chat-setup.md) ("Apply effective project/profile autonomy and persistent overrides to new work. Audit changes; never bypass isolation, secret, stop or spend limits."). Lead brief [WP01](../../WP01-foundation.md); owning briefs [WP02](../../WP02-security-vault.md) and [WP05](../../WP05-orchestrator.md). Predecessor: [records-05](records-05.md#slice-14--effective-projectprofile-autonomy-and-persistent-overrides-beta-s4) (Slice 14, beta S4 partial: effective resolution, schema-48 overrides, audited `impkeeper autonomy show|set|clear`, file-change boundary at orchestrator contract 49). The product API route pair is the accepted U4 continuation ([WP13 records-10](../WP13/records-10.md)). This slice moves the boundary named by records-05: "No production effect yet: an override changes nothing under `run`, `serve` or chat. Only the library file-change calls consult the level, and they have no production caller." It resolves the stored effective autonomy level for the task-bound shell dispatch (`Orchestrator::run_task_shell`); the end-to-end production effect under `run`, `serve` or chat stays open until the B3 production caller (slice 2 of batch 22), so beta S4 stays partial/continued. The next slice of this batch (B3 production caller) is not part of this slice.

### Gap analysis (at `4532545a`)

| Item | State before | Evidence (`file:line`) | Gap and what this slice builds |
|---|---|---|---|
| 1. Effective level resolution and its current readers | **present** (resolution, overrides, audit, CLI and product API route); consumed by file changes only | `Database::effective_autonomy` (`crates/impkeeper-storage/src/autonomy.rs:88`: project override, then profile override, then profile level, then `autonomous` for an id without a project record; unreadable/unknown errors), `read_override` (`:51`), `set_autonomy_override` (`:134`); tier test `crates/impkeeper-storage/tests/autonomy.rs:17`; CLI `impkeeper autonomy show\|set\|clear` (`crates/impkeeper-cli/src/registry_command.rs:195`, show effective `:207`, write `:255`, audit targets `:249`/`:251`); file-change boundary `require_file_change_policy` (`crates/impkeeper-orchestrator/src/file_changes.rs:152`–`:181`, calls at `:240`, `:370`, `:484`); product API route pair (`crates/impkeeper-security/src/remote.rs:4295`, `:4533`; `crates/impkeeper-security/src/product_api.rs:1107`). | Resolution and storage are reused unchanged. Add the task-bound shell dispatch as the next reader; no migration (schema stays 51). |
| 2. Task-bound shell dispatch `ShellConfig.profile` | **partial** (production boundary still takes a caller-declared `Profile`) | `Orchestrator::run_task_shell` (`crates/impkeeper-orchestrator/src/dispatch.rs:120`), `config: &ShellConfig` (`:125`), `run_shell_gated` call (`:136`); `ShellConfig` (`crates/impkeeper-runtime/src/shell.rs:47`), `profile: Profile` (`:48`), `run_shell_gated` policy evaluation (`:286`–`:296`) uses `config.profile` unchanged; the only caller is the CLI test fixture (`crates/impkeeper-cli/tests/task_dispatch.rs:549`–`:567`, passes `Profile::Developer`). | **Proven gap built here:** `run_task_shell` resolves `effective_autonomy(config.project)` inside the boundary on each call and evaluates WP02 policy with that level instead of `config.profile`; a caller-declared profile cannot widen it. A level that cannot be read or is outside the five refuses `autonomy_unavailable` with no policy evaluation, no admission and no spawn. |
| 3. Extension worker and extension MCP task dispatch | **no profile/policy decision today** | `run_task_extension_worker` (`crates/impkeeper-orchestrator/src/extensions.rs:468`), `call_task_extension_mcp_tool` (`:782`); no `PolicyEngine`, `PolicyRequest` or `Profile` use in `extensions.rs`; both use the task-dispatch gate stop/lease/steering/impact (`crates/impkeeper-orchestrator/src/dispatch.rs:32`, `:80`). | No autonomy evaluation exists at these boundaries; inventing one would create new risk-tier semantics. Left unchanged and recorded open (B3 remainder, slice 2 of this batch). |
| 4. Impact admission profile | **present** (deliberate widest-profile check) | `policy_denial` (`crates/impkeeper-orchestrator/src/impact.rs:83`–`:105`) evaluates only explicit project-policy, cross-project, isolation and budget denials with `Profile::Autonomous`/`R2Modify` (`:89`); profile narrowing stays with the policy boundary. | Unchanged; documented in the contract as not an autonomy boundary. |
| 5. New-work admission (`run`, `serve`, chat) | **no autonomy decision today** | Runner `run_next_task` (`crates/impkeeper-orchestrator/src/runner.rs:1625`), `run_next_task_with_approvals` (`:1642`), `run_invocation` (`:1671`), claim `claim_next_if_queued` (`:1795`), `run_fresh` (`:2059`); linked-task route gate `revalidate_linked_task_route` (`:2014`–`:2056`, `project_with_profile` at `:2027`); service `discover` (`crates/impkeeper-orchestrator/src/service.rs:301`), `tick_once` (`:628`), runner call (`:773`), `serve_tick` (`:799`), `serve_loop` (`:826`); the runner report read evaluates `Profile::Observer` at `R0Observe` (`crates/impkeeper-runtime/src/lib.rs:903`), which all five levels allow (`crates/impkeeper-security/src/policy.rs:155`, `:167`). | Claim, task creation and the runner read have no autonomy decision; wiring the level there would change no decision today and would invent new risk-tier semantics. Recorded honestly; no change there. The smallest boundary that evaluates a profile for task work is `run_task_shell` (item 2). |
| 6. Headless `impkeeper file-change` production caller | **present** (existing production caller of the file-change boundary) | `crates/impkeeper-cli/src/file_change.rs:280` `run`, `:222` `preview_on`, `:245` `apply_on`, `:268` `revert_on`; consults the effective level through `file_changes.rs:152`. | Unchanged; it is not a task-bound dispatch gate. |
| 7. Audit and Q310 invariants | **present** | CLI override audit (`crates/impkeeper-cli/src/registry_command.rs:235`–`:255`, `policy_change` `started`/`allowed`/`failed`; contract `docs/contracts/registry-contracts.md:73`; test `crates/impkeeper-cli/tests/registry_cli.rs:247` asserts actor `operator-host`, time, previous and new value); product API route audit (`crates/impkeeper-security/src/remote.rs:4527`–`:4703`, tested at `:13202`); policy precedences cross-project, isolation and budget-exhausted precede the profile (`crates/impkeeper-security/src/policy.rs:119`–`:133`); file-change secret refusal (`crates/impkeeper-storage/src/file_changes.rs:228`, `:417`); emergency stop (`crates/impkeeper-storage/src/emergency_stop.rs:379`); file-change autonomous-override invariants (`crates/impkeeper-orchestrator/tests/reversible_file_changes.rs:877`). | Unchanged; extend the invariant tests to the dispatch gate at an `autonomous` override (isolation, emergency stop, over-budget admission) and cite the existing file-change secret/redaction proof. Provider spend gates take no autonomy input by code structure. |
| 8. Scope the honest slice | **partial** | Items 1–7 | Wire item 2 only: an override flip changes the next `run_task_shell` in both directions, a caller-declared profile cannot widen the stored level, unreadable/unknown levels refuse, and invariants hold at `autonomous` by override. No production caller invokes `run_task_shell` yet (only `crates/impkeeper-cli/tests/task_dispatch.rs:559`); the task-bound production caller remains slice 2 (B3). No new risk-tier semantics are invented. |

### Objective

Make the task-bound shell dispatch boundary resolve the stored effective project/profile autonomy level on each call instead of the caller-declared `ShellConfig.profile`, refuse an unreadable or unknown level with `autonomy_unavailable`, and prove with fixture tests that a persistent override changes the next dispatch in both directions while a caller cannot widen it and all Q310 invariants still refuse at `autonomous`.

### Non-goals

Live provider calls, credentials or paid services; new autonomy levels or presets; profile-record edits; Q309 passkey/high-assurance confirmation or a security-dashboard UI; B3 production callers for extension worker, extension MCP or shell beyond this dispatch boundary (slice 2 of this batch); new policy decisions in extension dispatch, the runner, the service loop or chat; a schema migration, product API or interface change; live LAN/TLS evidence; packaged installers; WP01/WP02/WP05 closure and Gate C.

### Contracts

- [Orchestrator contracts](../../../contracts/orchestrator-contracts.md) 55 to 56 under [ADR 0223](../../../adr/0223-wp01-task-dispatch-effective-autonomy.md): `run_task_shell` resolves the project's effective autonomy level from the state database at each call, ignores `ShellConfig.profile`, and refuses an unreadable or unknown level `autonomy_unavailable` (no policy evaluation, no admission, no spawn); the task-bound check order, `TaskDispatch` shape, schema 51 and event set stay unchanged. Changelog row 56.
- [Security contracts](../../../contracts/security-contracts.md): the effective-profile rule names the task-bound shell dispatch alongside file changes; the runner read stays `Observer`; other dispatchers stay library-host supplied with no production caller.
- [Registry contracts](../../../contracts/registry-contracts.md): the autonomy overrides section states that the task-bound shell dispatch reads the effective level at each call; precedence, schema 51 and the storage API are unchanged (no migration).
- Product API 35, interface 71, runner 40 and SQLite schema 51 stay unchanged. No new crate or dependency.

### Allowed files

`crates/impkeeper-core/src/lib.rs`; `crates/impkeeper-orchestrator/src/{dispatch.rs,lib.rs}` and `crates/impkeeper-orchestrator/tests/` (including the four contract-literal tests); `crates/impkeeper-runtime/src/shell.rs` only if the resolved profile needs a runtime parameter; `crates/impkeeper-cli/tests/{task_dispatch.rs,registry_cli.rs}` and contract-version literals; `crates/impkeeper-security/src/policy.rs` tests only; `docs/contracts/{orchestrator-contracts.md,security-contracts.md,registry-contracts.md,runner-contracts.md,telemetry-contracts.md,changelog/orchestrator-contracts.md}`; `docs/adr/{0223-wp01-task-dispatch-effective-autonomy.md,README.md}`; `docs/packages/{WP01-foundation.md,WP02-security-vault.md,WP05-orchestrator.md}`; this evidence file; `docs/work-plan/{beta-chat-setup.md,beta-release-ready.md}` and `docs/mvp-task-list.md` if it names this gap.

### Acceptance checks

- Per-item gap analysis table in this proposal and in the result with honest accepted/partial status.
- Non-vacuous fixture tests: resolution order for each tier through the dispatch gate (project override > profile override > profile level > default `autonomous`); a project override tightening to `observer` refuses the next dispatch while the previous level allowed it, and loosening applies to the next dispatch in the other direction; a caller-declared `ShellConfig.profile` of `autonomous` cannot widen a stored `observer` level; an unreadable or unknown level refuses `autonomy_unavailable` with no spawn; the override change audit row records actor, time, previous and new value (existing CLI test, still green); at `autonomous` by override isolation, emergency stop and over-budget admission still refuse (dispatch) and the existing secret/redaction refusal stays green (file change); existing file-change, policy, dispatch and runner tests stay green.
- Rust gates: `cargo fmt --all --check`, focused tests, strict clippy on touched crates, `docs_links`, `cargo test --locked --workspace --no-fail-fast` once because the orchestrator contract version bumps, `scripts/check-commits.sh origin/master..HEAD`, `scripts/pre-push.sh --base origin/master` (background and check) and remote CI recorded.

### Budget

One implementation session (cap 4 agent-hours); fixtures only; no live provider calls, no paid services, €0 external spend; one independent review.

### Open / carried forward (per item)

- Effective resolution, overrides and audit: present before ([records-05](records-05.md), [WP13 records-10](../WP13/records-10.md)); unchanged here; dispatch now a second reader.
- Task-bound shell dispatch profile: implemented here (fixture evidence); no production caller invokes it yet (slice 2, B3 production caller).
- Extension worker and extension MCP dispatch: no profile/policy decision today; unchanged and open with `file:line` evidence; B3 remainder (slice 2 of this batch).
- Runner, service loop and chat: no autonomy decision today; the runner read is `Observer` at `R0Observe`, allowed by every level; unchanged and recorded open; no new risk-tier semantics invented.
- Q309 passkey/high-assurance confirmation and security-dashboard UI: open, owner WP02.
- Q311: an override counts from the next `run_task_shell` call; a dispatch already past the check is not stopped; other boundaries unaffected as recorded above.
- Unregistered project ids resolve to `autonomous` and cannot be overridden ([ADR 0193](../../../adr/0193-wp01-effective-autonomy.md)).
- Still open: B3 remainder (slices 2–4 of this batch), live evidence, WP01/WP02/WP05 closure and Gate C, Phase 1 exit.

## Result

Accepted as a partial slice under the standing owner approval (fixture evidence) for beta S4 continued: implementation `62e12633` (`feat(wp01): apply effective autonomy to task-bound shell dispatch`), review-fix commit `7e73f841` (`fix(wp01): harden task-dispatch autonomy tests and contract wording`), implementation CI run [53120543899](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53120543899) on `62e12633` (checks, commit-policy, desktop, ui all success), fix CI run [53123565693](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53123565693) on `7e73f841` (checks, commit-policy, desktop, ui all success), proposal `6e76d8eb`, PR #67. This slice moves the boundary: the task-bound shell dispatch resolves the stored effective project/profile autonomy level at each call. It does not close the open remainder; beta S4 stays partial/continued until the B3 production caller (slice 2 of batch 22) wires the three task-bound dispatch calls into a production path, so the end-to-end production effect under `run`, `serve` or chat stays open.

Per-item result:

| Item | Result | Delivered / evidence |
|---|---|---|
| 1. Effective level resolution and readers | accepted (existing plus new reader) | Resolution, overrides and audit unchanged; `Orchestrator::run_task_shell` added as a reader alongside the file-change calls and the headless `impkeeper file-change` caller (contracts `docs/contracts/registry-contracts.md#autonomy-overrides`, orchestrator contract 56); schema 51 unchanged, no migration. |
| 2. Task-bound shell dispatch profile | accepted (fixture evidence; no production caller) | `run_task_shell` resolves `Database::effective_autonomy(config.project)` at each call, ignores `ShellConfig.profile`, and returns `autonomy_unavailable` (`tool_denied`, `command_denied`, `dispatched: false`, no policy evaluation, no admission, no spawn) on an unreadable state, a project whose agent profile record is missing, or a level outside the five. The refusal is the first decision, before cancellation, deadline, command validation, policy evaluation, approval, emergency stop/lease/steering checks, admission or spawn; the read order is kept and pinned by a test. Only the CLI fixture calls it today. |
| 3. Extension worker and extension MCP dispatch | open (unchanged) | No policy profile decision exists at these boundaries; left unchanged, B3 remainder (slice 2). |
| 4. Impact admission profile | present, unchanged | `policy_denial` keeps its deliberate widest-profile denial check; not an autonomy boundary. |
| 5. New-work admission (`run`, `serve`, chat) | open (unchanged) | No autonomy decision at claim/start/runner/service; the runner report read stays `Observer` at `R0Observe`. Production effect remains open. |
| 6. Headless `impkeeper file-change` caller | present, unchanged | Existing production caller of the file-change boundary; not a task-bound dispatch gate. |
| 7. Audit and Q310 invariants | accepted (fixture) | CLI override audit test still green; dispatch tests prove isolation, emergency stop and over-budget admission still refuse at an `autonomous` project override with a completed positive control. Secret/redaction refusal at an `autonomous` override is inherited from the file-change proof (`crates/impkeeper-orchestrator/tests/reversible_file_changes.rs`); no dispatch-level secret assertion is added, and the dispatch passes the caller's redactor to `run_shell_gated` unchanged. Provider spend gates take no autonomy input by code structure. |
| 8. Honest slice scope | partial/continued | One boundary wired with fixture evidence; B3 production caller slice 2 and the remaining B3 slices stay open. |

Delivered changes:

- `crates/impkeeper-orchestrator/src/dispatch.rs`: `run_task_shell` resolves the stored effective autonomy level per call, maps it to the WP02 profile, ignores `ShellConfig.profile`, and returns the `autonomy_unavailable` report on an unreadable/unknown/missing-profile state.
- Contracts and ADR: orchestrator contract 55 to 56 and changelog row 56, security contract effective-profile rule, registry contract autonomy section (stale no-effect sentence rewritten to name `Orchestrator::run_task_shell` with no production caller yet, plus the Q310/inheritance wording), ADR 0223, runner/telemetry contract version literals; no migration, product API, interface or schema change.
- Independent review fixes: positive control and narrowed-caller-profile denials in the autonomous-override test; missing-profile, cancellation and active-stop precedence assertions; precise refusal-order wording; evidence overclaim corrected to partial/continued.

Tests added or changed:

- `shell_dispatch_resolves_the_effective_autonomy_and_cannot_be_widened` (`crates/impkeeper-cli/tests/task_dispatch.rs`, from `62e12633`): project override > profile override > profile level > default `autonomous`; tightening refuses the next dispatch and loosening applies in the other direction; a caller `Profile::Autonomous` cannot widen a stored `observer` level.
- `unreadable_or_unknown_autonomy_refuses_the_shell_dispatch`: unknown override level; missing `autonomy_overrides` table together with an active emergency stop and a requested cancellation still answers `autonomy_unavailable` (precedence pin); a project whose `agent_profiles` record is missing answers `autonomy_unavailable`; zero spawns and no dispatch.
- `an_autonomous_override_keeps_isolation_emergency_and_budget_refusals`: positive control with stored `autonomous` project override and caller `Profile::Observer` completes and spawns once (non-vacuous); isolation denial, emergency-stop denial and over-budget impact wait then refuse with the same stored override and caller profile, without another spawn.
- Tests 1 and 2 remain non-vacuous: they pass caller `Profile::Autonomous` while the stored state resolves to `assistant`/`observer`/unknown/unreadable/missing-profile, so the decision never equals the caller-declared profile.

Gates actually run (local, on `7e73f841`):

- `cargo test --locked -p impkeeper-cli --test task_dispatch` → 12 passed, 0 failed.
- `cargo fmt --all --check` → clean.
- `cargo clippy --locked -p impkeeper-cli --all-targets -- -D warnings` → clean.
- `cargo test --locked -p impkeeper-core --test docs_links` → 1 passed, 0 failed.
- `scripts/check-commits.sh origin/master..HEAD` → 3 commits checked, policy ok.

Remote CI (fixtures only, no live calls): implementation run [53120543899](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53120543899) on `62e12633`, fix run [53123565693](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53123565693) on `7e73f841` and acceptance commit `fe8e2f1e` (`docs(wp01): accept task-dispatch autonomy slice as partial`) CI run [53125317780](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53125317780) on `fe8e2f1e`, all four jobs (`checks`, `commit-policy`, `desktop` and `ui`) success.

Open / carried forward:

- B3 remainder: slice 2 production caller for the three task-bound dispatch calls (extension worker, extension MCP, task-bound shell), then the remaining B3 slices; no production effect under `run`, `serve` or chat yet.
- Extension worker/MCP dispatch, runner/service/chat have no autonomy decision; the runner read stays `Observer` at `R0Observe`.
- Q309 passkey/high-assurance confirmation and security-dashboard UI: open, owner WP02.
- Q311: an override counts from the next `run_task_shell` call; a dispatch already past the check is not stopped.
- Unregistered project ids resolve to `autonomous` and cannot be overridden (ADR 0193).
- Secret/redaction refusal at an `autonomous` override is inherited from the file-change proof only.
- Still open: live evidence, WP01/WP02/WP05 closure and Gate C, Phase 1 exit.
