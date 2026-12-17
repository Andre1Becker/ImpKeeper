# WP12 — Interface concepts and shared shell

- Status: planned — awaiting owner approval of the concept slice and budget.
- Dependencies: WP00 accepted for concepts; WP01 contracts for the shell. The [work plan](../work-plan.md#delivery-sequence) allows design alongside WP05.
- Reviewer: project owner for scope and visual choice; independent accessibility and authorization review before shell acceptance.

## Objective and non-goals

Compare three ways to work on the same task before choosing a default. [Round 9, Q165](../round-9-decisions.md) names the concepts. Focus keeps the conversation central and reveals details on demand. Workbench puts the file diff beside the conversation at the cost of reading width. Control Center makes dependencies and blockers visible at the cost of more competing information. Workbench is a preliminary preference, not the selection.

This slice ends with a comparison and owner decision. No product shell, live integrations, real approvals, remote terminal, telemetry or WP13 implementation.

## Scope

Use `prototypes/wp12/` for local interactive mockups, shared sample data and tests. Limit documentation edits to this brief, the package index, roadmap and work plan. Use local HTML, CSS and JavaScript, a loopback server, browser developer tools, local accessibility checks and Git. No external resources or credentials.

Before splitting work, agree on one fixture model: active project, conversation, task, visible events, changed files, approval state and agent dependencies. Keep layout state separate. Switching views must preserve the scenario and its authority; reset explicitly restores the starting fixture. Label simulation throughout. Use one component set, not three applications ([ADR 0008](../adr/0008-workspace-presets.md)).

## Acceptance tests

Run every row in each concept, starting from the same fixture ([work plan, WP12](../work-plan.md), Round 9 Q136–Q153, Q160–Q165).

| Scenario | Observable check |
|---|---|
| Simple question | Ask a sample question, read the streamed answer and inspect grouped activity without losing the active project. |
| Multi-file coding task | Review two file diffs and open a pending request. Reading or dismissing it leaves it pending. Simulate denial and approval on separate runs; only approval advances the simulated edit. |
| Multi-agent goal | Identify a blocked agent and its prerequisite. Inspect the prerequisite and advance the fixture; the dependent cannot proceed before it is satisfied. |

Record actions to reach each outcome, errors and trade-offs by concept. Check keyboard-only navigation, visible focus, dismissal with Esc without task cancellation, zoom, reduced motion, non-color status cues and contrast in both themes. Check grouped announcements rather than per-token chatter and verify no hidden reasoning is rendered. Distinguish automated checks from manual assistive-technology evidence. Record the owner's choice before any shell work.

**Later gates, not concept evidence:** agree a separate shell budget and scope. Verify one shared design system against WP01 contracts, desktop/web parity including Linux WebKit, permission-neutral presets and WCAG 2.2 AA. Carry full streaming, reconnect, mobile controls and management checks into WP13; test flaky-test quarantine and critical release blocking with the release gates. Mockups do not prove production authorization or parity.

## Budget

Proposed cap for the concept slice: 6 agent-hours, €0 external spend, local fixtures only. Stop for review at the cap or if external access is needed. Record elapsed time, token use if available, costs and untested checks with results.

## Result
