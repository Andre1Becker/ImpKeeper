# ADR 0223 — Task-bound shell dispatch resolves the effective autonomy level

- Status: accepted partial (standing owner approval for beta S4 continued; fixture evidence only; implementation `62e12633`, review-fix commit `7e73f841`, CI run [53120543899](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53120543899) on `62e12633`, [53123565693](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53123565693) on `7e73f841` and [53125317780](https://github.com/Andre1Becker/ImpKeeper/actions/runs/53125317780) on acceptance commit `fe8e2f1e`, all four jobs success; beta S4 stays partial/continued until the B3 production caller)
- Decision scope: WP01 lead with WP02/WP05; beta S4 continuation; orchestrator contract 56; SQLite schema 51, product API 35 and interface contract 71 unchanged; no migration, route, event type or new crate

## Context

[ADR 0193](0193-wp01-effective-autonomy.md) made the reversible file-change boundary resolve the stored effective autonomy level instead of a caller-declared profile. [ADR 0198](0198-wp04-task-bound-tool-dispatch.md) added the task-bound tool dispatch gate (`run_task_shell`, extension worker and extension MCP calls), which checks emergency stop, lease, steering and impact budget. `run_task_shell` still evaluates the WP02 policy with `ShellConfig.profile` supplied by the calling host, so a caller could dispatch a shell action at `autonomous` for a project whose stored effective level is `observer`. That is the remaining beta S4 gap: a persistent override changed nothing for new task work.

## Decision

- `Orchestrator::run_task_shell` resolves `Database::effective_autonomy(config.project)` from the state database at each call and evaluates the WP02 policy with that level. `ShellConfig.profile` is ignored for the task-bound call and no caller profile argument is added.
- The precedence stays the registry contract's: project override, then agent profile override, then the profile's level, then `autonomous` for an id without a project record. An unreadable state (including a project whose agent profile record is missing) or a level outside the five refuses `autonomy_unavailable` as the first decision, before cancellation, deadline, command validation, policy evaluation, approval, emergency stop, lease, steering, admission or spawn.
- The task-bound check order (emergency stop, lease, steering, impact budget), the refusal labels and the Q310 invariants are unchanged; the stored level never widens isolation, secret/redaction, emergency-stop or budget denials. The dispatch-level tests prove isolation, emergency stop and over-budget admission at an `autonomous` override with a completed positive control; the secret/redaction refusal at that override is inherited from the file-change proof and no dispatch-level secret assertion is added.
- Extension worker and extension MCP task dispatch have no policy profile decision today and are left unchanged; the runner report read keeps `Observer` at `R0Observe`, which every level allows. The fixture-only `run_shell` and the shell-fixture CLI keep their configured profile because they are unbound calls.

## Consequences

- A tightened or loosened override counts from the next `run_task_shell` call of any task, including running tasks; a dispatch already past the check is not stopped. This implements Q311 for this boundary.
- A caller cannot widen the stored level; only a lower level narrows the allowed actions.
- No production caller invokes `run_task_shell` yet (the task-bound production caller is the next B3 slice), so this slice proves the boundary with fixture tests only.
- Orphaned profile ids and unregistered project ids keep the ADR 0193 behavior (`autonomous`, not overridable for unregistered ids). A registered project whose agent profile record is missing resolves as `autonomy_unavailable`, never a default.
- The refusal precedence is pinned by tests: an unreadable level refuses `autonomy_unavailable` while a cancellation is requested and an emergency stop is active.

## Alternatives rejected

- Keeping `ShellConfig.profile` and taking the narrower of caller and stored profiles: the stored level could not loosen and two sources of authority remain, the same trade-off rejected in ADR 0193.
- Also adding a policy decision to extension worker/MCP dispatch or to claim/start in this slice: those boundaries have no profile policy today, and inventing risk-tier semantics there needs its own decision and the B3 production caller.
- Refusing only when the caller profile is wider than the stored level: a caller-declared profile would still influence the decision and a stored level could never be the single authority.
