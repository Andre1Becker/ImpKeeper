# WP01 · Records 05

[Previous](records-04.md) · [Index](../../WP01-foundation.md) · [Next](records-06.md)

## Slice 14 — effective project/profile autonomy and persistent overrides (beta S4)

Status: accepted 2026-12-29 under the standing owner approval with fixture evidence, [CI run 52414363485](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52414363485) on `7b71664`, all four jobs green ([PR #25](https://github.com/Andre1Becker/ImpKeeper/pull/25)); no live provider call. The proposal was recorded under the same approval before implementation. This closes neither the Round 25 remainder nor a gate.

**Gap analysis (code at `af1cb79`).** The items of the [beta row S4](../../../work-plan/beta-chat-setup.md):

| Item | State | Evidence |
|---|---|---|
| Stored level | present, unread | `agent_profiles.autonomy_level` (`migrations/0042_project_registry.sql`, `crates/impkeeper-storage/src/registry.rs:276`, default `autonomous`, `:28`). Its only readers are the record, list and audit paths (`registry.rs:730`, `:751`, `registry_command.rs:394`). |
| Effective level | missing | No resolution exists. The one policy decision that can write takes a `Profile` declared by the caller (`crates/impkeeper-orchestrator/src/file_changes.rs:132`, `:171`, `:296`; [ADR 0183](../../../adr/0183-wp05-file-change-authority.md): "the library cannot prove it"), so a project with an `observer` profile can be written with `Profile::Developer`. |
| Persistent override (Q306, Q309) | missing | No table, record, command or route. `ProjectPolicy` and `PolicyEngine::set_project_policy` (`crates/impkeeper-security/src/policy.rs:62`, `:101`) are in-memory, set by library hosts and fixtures only, and hold no profile. |
| Audit of a change | missing | Creation writes `policy_change` (`registry_command.rs:466`); nothing can change a level. |
| Report read of the runner and service | no gap in decisions | The dispatch evaluates `Profile::Observer` at `R0Observe` (`crates/impkeeper-runtime/src/lib.rs:836`). Every storable level allows `R0Observe` (`policy.rs:155`, `:167`), so wiring the level there changes no decision and no test could prove it. The impact admission uses `Autonomous` only to find denials (`orchestrator/src/impact.rs:87`). |
| Other policy evaluations | no production caller | Shell, browser, dry-run and handoff dispatch take their profile from the caller and are called only by fixtures and tests (`run_dry_run` from `cli/src/dry_run.rs`, `run_shell` from `shell_fixture.rs`, `run_browser` from `browser_fixture.rs`). |
| Invariants (Q310) | present | Cross-project, isolation and budget denials precede the profile (`policy.rs:119`–`:133`); file changes refuse secrets, emergency stop and over-budget admission independently of the profile. Provider spend and redaction take no profile input. |

**Objective.** Resolve the effective level deterministically (project override, else the agent profile's override, else the agent profile's level, else `autonomous` for an id without a project record); make the file-change boundary use it instead of a caller-declared profile; store, audit and clear overrides through one CLI command ([ADR 0193](../../../adr/0193-wp01-effective-autonomy.md)).

**Non-goals.** Wiring the level into the read-only report read (above) or into the fixture-only dispatchers; a product API route or UI (no autonomy write route exists to copy); the Q50 owner-session or passkey proof for the change; grants and security-level or preset overrides; editing profile records; provider calls.

**Contracts.** [Registry](../../../contracts/registry-contracts.md#autonomy-overrides) (version 3, SQLite schema 48, additive migration `0048_autonomy_overrides.sql`), [orchestrator](../../../contracts/orchestrator-contracts.md#reversible-file-changes) (version 49: the file-change calls lose their `profile` argument), [security](../../../contracts/security-contracts.md#policy-and-approval-contract). Product API and interface contract unchanged.

**Allowed files.** `migrations/0048_autonomy_overrides.sql`; `impkeeper-storage` `autonomy.rs`, `lib.rs`, migrations and tests; `impkeeper-core` version constants; `impkeeper-orchestrator` `file_changes.rs` and tests; a `policy.rs` test in `impkeeper-security`; `impkeeper-cli` `main.rs`, `registry_command.rs` and tests; version and schema literals in existing tests and the CLI orchestrator fixture; the contracts above, the foundation contract's schema row, their changelogs, the ADR index, this brief and the WP02/WP05 cross-references.

**Acceptance checks.** Resolution order for each tier; `observer` (profile or override) cannot modify while `autonomous` writes; a changed override changes the next write in both directions; set and clear audit actor, time, previous and new value; without `--confirm` nothing is written; unknown level, project or profile is refused; an unreadable record refuses the write; at `autonomous` by override another project, the emergency stop, a secret, a project-policy denial and an over-budget admission still refuse.

**Budget.** One implementation session; fixtures only, no live provider calls, no paid services.

**Result (local, 2026-12-29).** `cargo test --locked --workspace --no-fail-fast` 1798 passed, 0 failed; focused: storage `autonomy` 1, orchestrator `reversible_file_changes` 12, CLI `registry_cli` 6, `cli` 10, `doctor` 26, security `policy` 10, `docs_links` 1 passed; pre-push 1799 passed; `cargo fmt --all --check`, workspace clippy `-D warnings` and `gitleaks` over the changed files clean. Independent review approved with no blocking finding; its findings are applied (no separate re-review). [CI run 52414363485](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52414363485): `checks`, `commit-policy`, `desktop` and `ui` succeeded.

**Open remainder and limits.**

- No production effect yet: an override changes nothing under `run`, `serve` or chat. Only the library file-change calls consult the level, and they have no production caller. Report reads, chat replies and the other dispatchers are unaffected, although `autonomy show` prints an `effective` level. Owner: WP05, with the first production file-change caller and any further dispatcher or chat wiring. (Beta C1 added the headless `impkeeper file-change` CLI caller: [records-04](../WP05/records-04.md#slice--reversible-file-change-caller-and-checkpoint-fork-through-serve-beta-c1).)
- Q309's high-assurance confirmation for R4 and its dashboard or product API change route are not met; `--confirm` is a host confirmation only. Owner: WP02.
- Q311 reaches running tasks only at their next file-change call; a write already past the check is not stopped.
- Unregistered project ids now resolve to `autonomous`, also where a library host could previously pass `Observer`; they cannot be overridden ([ADR 0193](../../../adr/0193-wp01-effective-autonomy.md)).
- `autonomy show` and unconfirmed plans refuse `autonomy_unavailable` on a database older than schema 48; a confirmed change migrates it.
- No override test covers provider spend gates. That they take no autonomy input rests on code structure; an exhausted budget at `Autonomous` is covered by policy unit tests only.
- `--confirm` is a host flag, not the Q50 owner-session or passkey proof. A write refused after the `started` audit entry adds a `failed` entry (best effort).
