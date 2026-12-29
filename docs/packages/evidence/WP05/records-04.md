# WP05 · Records 04

[Previous](records-03.md) · [Index](../../WP05-orchestrator.md)

## Slice — reversible file-change caller and checkpoint fork through serve (beta C1)

Status: proposed. Recorded under the standing owner approval for beta C1.

### Gap analysis (master `443189d`; `orc` = `crates/impkeeper-orchestrator/src`, `cli` = `crates/impkeeper-cli/src`)

| Item of the row | State before | Evidence | Gap |
|---|---|---|---|
| Production caller for Q275 reversible writes | missing | [ADR 0182](../../../adr/0182-wp05-reversible-file-changes.md) and [ADR 0183](../../../adr/0183-wp05-file-change-authority.md) keep the operations library-host only; the contract says no runner, service, CLI or UI calls them (`docs/contracts/orchestrator-contracts.md:87`). The methods exist at `orc/file_changes.rs:175` (`apply_file_change`) and `:301` (`revert_file_change`), and their only callers are the orchestrator tests (`crates/impkeeper-orchestrator/tests/reversible_file_changes.rs:86`, `:324`, `:407`, `:436`, `:449`, `:733`). The CLI command enum has `replay-view` and `fork-task` but no file-change command (`cli/main.rs:82`, `:162`); the runner tool path is the single read-only report tool (`orc/runner.rs:86`, `:2218`). | No non-test caller; no CLI surface. |
| Preview (read-only) | missing | `orc/file_changes.rs` has only `apply_file_change` and `revert_file_change`; no preview method exists. The storage precheck `Database::check_file_change_intent` is read-only (`crates/impkeeper-storage/src/file_changes.rs:286`, scope/lease fence at `:129-168`), the policy check is private (`orc/file_changes.rs:134-163`) and prospective budget evaluation is read-only (`orc/impact.rs:160`, storage `crates/impkeeper-storage/src/impact.rs:703`). | No caller-visible preview that runs the same checks without a write, intent, ledger row, event or version change. |
| Fenced apply | present in library, no caller | `apply_file_change` (`orc/file_changes.rs:175-295`) records intent before the write; `require_scope` enforces emergency stop, project, task version, lease owner/epoch and expiry (`crates/impkeeper-storage/src/file_changes.rs:129-168`); budget admission at `orc/file_changes.rs:245-261`. Fixtures cover round trips, stale lease/version and emergency stop (`crates/impkeeper-orchestrator/tests/reversible_file_changes.rs:139`, `:276-336`, `:356-365`). | No production caller path; refusal labels are not mapped by `OrchestratorError::label()` (`orc/lib.rs:242-281` falls through `Storage(_) => "storage_error"`). |
| Undo | present in library, no caller | `revert_file_change` restores the preimage by digest (`orc/file_changes.rs:301-356`); fixtures `tests/reversible_file_changes.rs:167-184`, `:188-217`. | No production caller path. |
| Conflict refusal | present in library, no caller | Divergence (`file_change_diverged`) at `orc/file_changes.rs:320-329`, superseded changes at `:317-319`, precondition at `:220-222`; fixtures `tests/reversible_file_changes.rs:188-217`, `:385-425`. | No production caller path. |
| Authority and impact-budget refusals | present in library, labels partial | Policy allow only (`file_change_approval_required`, `file_change_policy_denied`, `file_change_autonomy_unavailable`) at `orc/file_changes.rs:134-163`, applied to apply at `:223` and revert at `:333`; budget wait at `:245-261`; fixtures `tests/reversible_file_changes.rs:663-718`, `:721-771`, `:774-806`. `OrchestratorError::label()` does not expose `StorageError::FileChange` reasons (`orc/lib.rs:242-281`). | Caller path and fixed labels. |
| Checkpoint fork API | present | `Orchestrator::fork_task` (`orc/fork.rs:16-41`), storage `Database::fork_task` (`crates/impkeeper-storage/src/fork.rs:199-309`), family receipt `:320-342`, headless `impkeeper fork-task` (`cli/fork_task.rs:33-52`, `cli/main.rs:162`), CLI happy-path test (`crates/impkeeper-cli/tests/cli.rs:839-868`). | None. |
| Fork through `serve` without replaying effects | partial | The runner continues a fork from the family's confirmed receipt without the read tool (`orc/runner.rs:1600-1629`, `fork_phase`; Finalize path `:2060-2074`, `:2853-2939`), and the service loop claims queued tasks (`orc/service.rs:301-394`, `:628`). No test runs a forked task through `impkeeper serve`; the gap is recorded in [evidence-03](evidence-03.md#accepted-slice--checkpoint-fork-fixture-backed) and the [MVP task list](../../../mvp-task-list.md). | No `serve` fixture proving zero provider/tool/effect calls for the fork. |
| Uncertain effect blocks the fork | present, CLI path untested | Storage refuses any `dispatched` or `uncertain` family effect (`crates/impkeeper-storage/src/fork.rs:186-198`, `fork_effect_uncertain`), covered by `tests/checkpoint_fork.rs:127-172`; the CLI test covers only the happy path. | No production-command proof that reconciliation unblocks the fork. |
| Git worktree allocation | not in scope | `worktree_ref` is a host-supplied relative reference (`crates/impkeeper-storage/src/fork.rs:179-184`, [ADR 0179](../../../adr/0179-wp05-checkpoint-fork.md)). | Kept open; not part of C1. |

### Objective

Wire the Q275 reversible file operations to the smallest real production caller, the headless CLI command `impkeeper file-change preview|apply|revert`, with a read-only preview and fixed refusal labels; prove preview writes nothing, apply is fenced, undo restores, conflicts refuse, and policy/impact-budget refusals still apply through the caller. Exercise the existing checkpoint fork through `impkeeper serve` and prove the fork replays no provider, tool or journal effect, with an uncertain family effect blocking the fork until reconciliation.

**Choice of caller.** `crates/impkeeper-cli/src/file_change.rs` (new) wired from `cli/main.rs`. The trusted host supplies the task scope (`--project`, `--task`, `--task-version`) and, while the task is active, the lease proof it holds (`--owner`, `--lease-epoch`); a stale value is refused by the library fence before any write. The CLI configures no host policy or budget (that remains library-host only); the existing library path still enforces both, proven through the caller's apply entry with a configured policy. No runner tool-loop, product API or UI surface is added.

### Non-goals

A model-driven file-change tool in the runner tool loop, a product API or UI for file changes, budget configuration in the CLI, Git worktree allocation, generic undo for external systems, live provider calls, closing WP05 or Gate C.

### Contracts

[Orchestrator](../../../contracts/orchestrator-contracts.md#reversible-file-changes) 50 to 51: new read-only `Orchestrator::preview_file_change` returning `FileChangePreview`; `OrchestratorError::label()` returns the fixed `file_change_*` reasons, including `file_change_schema`; the headless `impkeeper file-change preview|apply|revert` caller is documented. SQLite schema stays 49; no migration; no runtime, runner, product API or interface contract change. The wording-only [registry contract](../../../contracts/registry-contracts.md#autonomy-overrides) edit that names the caller needs no registry version bump (precedent `8dbcf2e`).

### Allowed files

`crates/impkeeper-orchestrator/src/{file_changes.rs,lib.rs}` and `tests/reversible_file_changes.rs`; `crates/impkeeper-storage/src/file_changes.rs` (read-only scope helper); `crates/impkeeper-cli/src/{main.rs,file_change.rs}` and `crates/impkeeper-cli/tests/{file_change.rs,checkpoint_fork_serve.rs}`; `crates/impkeeper-core/src/lib.rs` contract constant and its current-state test literals; the contracts above and their changelogs, the ADRs touched by the sweep, the WP05/WP04 briefs and evidence, the roadmap/work-plan rows and the MVP task list.

### Acceptance checks

- Through `impkeeper file-change`: preview writes no file, no `task_file_changes` row, no impact ledger row, no journal row, no event and no task version, and reports `would_write`/`impact_wait`; apply writes the change with its stored preimage; a stale lease or task version and a changed/diverged file refuse with zero write; revert restores the preimage and refuses a diverged file; policy denials through the stored effective autonomy and an over-budget wait through the caller's apply entry keep their fixed labels.
- Through `impkeeper fork-task` and `impkeeper serve`: a fork from the origin's completed step-3 checkpoint creates a linked queued task with its own worktree reference and completes through `serve` with zero loopback provider requests, zero tool dispatches and no second journal row; a `dispatched` family effect refuses the fork with `fork_effect_uncertain` and succeeds after reconciliation.
- Existing reversible file-change, checkpoint-fork, runner and service tests stay green; focused targets and the workspace test once (contract literal moved); `cargo fmt --all --check`, clippy `-D warnings`, `docs_links` and `scripts/pre-push.sh --base origin/master`.

### Result (implementation, fixtures only)

Implementation in this worktree (uncommitted; acceptance pending): orchestrator contract 50 to 51, SQLite schema 49 unchanged, no migration.

| Item | Result | Still open |
|---|---|---|
| Production caller | Implemented: headless `impkeeper file-change preview`/`apply`/`revert` (`crates/impkeeper-cli/src/file_change.rs`, wired in `cli/main.rs`); the trusted host supplies the task scope and the lease proof it holds. | Model-driven runner tool-loop caller, product API, UI. |
| Preview | Implemented: `Orchestrator::preview_file_change` returns `FileChangePreview` and writes no file, `task_file_changes` row, impact ledger row, event or task version; `impact_wait` mirrors a configured budget without parking. | A decided but denied or expired approval can still refuse apply after preview reports `impact_wait: false`; preview is not a reservation. |
| Fenced apply, undo, conflict refusal | Implemented through the CLI caller: stale lease/version, precondition, divergence and root mismatch refuse with zero write and fixed labels; revert restores the preimage. | Race, retention and unresolved-change limits from ADR 0182 remain. |
| Authority and impact budget | Implemented: the stored effective autonomy applies through the CLI (`file_change_policy_denied`, `file_change_approval_required`); the caller's apply entry keeps `file_change_impact_wait` and host-policy denial labels with a configured policy (unit test); `OrchestratorError::label()` maps the `file_change_*` reasons, including `file_change_schema`. | The CLI still configures no host policy or budget (library-host only). The CLI passes `Redactor::empty()`, like its other commands, so `file_change_secret` cannot trigger through the production caller; the library refusal stays covered by the orchestrator fixtures (ADR 0182 limit). |
| Checkpoint fork through serve | Implemented fixture: a fork from the origin's completed step-3 checkpoint completes through `impkeeper serve` with zero loopback provider requests, zero tool dispatch and one journal row in total; `fork-task` refuses `fork_effect_uncertain` until reconciliation. Authority re-check is covered in the new fixture by an emergency-stop refusal test (`emergency_stop_active`) and in `crates/impkeeper-orchestrator/tests/checkpoint_fork.rs:119-123`. | No Git worktree is created; `worktree_ref` stays a host-supplied reference. |
| Steering invalidation on file changes | not wired | The CLI caller has no task step binding; file changes still do not consult steering records (WP04 remainder). |

Tests (local, all passed): `cargo test --locked -p impkeeper-orchestrator --test reversible_file_changes` 13 passed; `cargo test --locked -p impkeeper-cli --bin impkeeper` 37 passed (includes the two caller budget/policy unit tests); `cargo test --locked -p impkeeper-cli --test file_change` 5 passed; `cargo test --locked -p impkeeper-cli --test checkpoint_fork_serve` 3 passed; `cargo test --locked --workspace --no-fail-fast` 1855 passed, 0 failed (151 test targets); `cargo clippy --locked --workspace --all-targets -- -D warnings` clean; `cargo fmt --all --check` clean; `docs_links` 1 passed.

### Budget

One implementation session (cap 4 agent-hours); fixtures only, no live provider calls, no paid services.
