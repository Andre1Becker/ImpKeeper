# ADR 0178: automatic impact-budget admission in the runner tool path

- Status: accepted (standing owner approval)
- Date: 2026-12-27

## Context

[ADR 0151](0151-wp05-impact-budget.md) added `Orchestrator::admit_impact_action`, but only a host that calls it explicitly is bounded. The headless runner, which the service loop also uses, dispatches its tool without admission. It can dispatch one tool, `read_test_report` (R0, read-only); extension, delegation and fixture paths are separate dispatch paths and stay out of scope.

## Decision

- The host hands its trusted `PolicyEngine` to the orchestrator (`set_host_policy`). A task has a budget when that policy configures `impact_budget` for its project. Without one the runner behaves as before; the ADR 0151 defaults are not applied automatically.
- The declaration comes from the host tool definition and the trusted request only: no changed files, no external effect, one target `read_test_report:<report>`. The action id is `read_test_report:attempt<n>`, so a restart re-admits the same action without counting it twice.
- Admission runs before the provider turn, not in the dispatch gate: the gate runs after the one-time read approval is consumed, so parking there would strand the resumed task. With a budget and a still pending read approval, the runner parks in the approval wait without a provider turn, so no grant arriving mid-turn can skip admission.
- Over budget, the task parks `waiting` / `budget` with resume policy `manual` and one pending approval. After the grant and an explicit owner resume, the runner presents the approval whose canonical scope hash matches the current evaluation. A changed budget or declaration does not match and parks again; a denied approval fails the task.

## Consequences

- An admitted read counts even if the model then never calls the tool (conservative over-count).
- Only `distinct_targets` is exercised by a real tool. Changed-file and external-effect bounds still have no dispatching tool in this path.
- No CLI, UI or API configures a budget yet, so only a library host can set one.
