# WP12 — Interface concepts and shared shell

- Status: In progress. The [live cursor retention across reload (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-cursor-retention-across-reload-fixture-backed) slice (product API contract 12, interface contract 30, ADR 0133) is accepted 2026-12-24 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51461430036](https://github.com/Andre1Becker/SynapBench/actions/runs/51461430036) on `ffe55ba`; the acceptance-commit CI run is recorded in the record commit. The [live emergency-stop UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-emergency-stop-ui-fixture-backed) slice (product API contract 11, interface contract 29, ADR 0128) is accepted 2026-12-23 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51386224553](https://github.com/Andre1Becker/SynapBench/actions/runs/51386224553) on `fd68f5d`; acceptance-commit CI run [51388231229](https://github.com/Andre1Becker/SynapBench/actions/runs/51388231229) on `cac56a2` passed. The [live steering invalidation selection UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-steering-invalidation-selection-ui-fixture-backed) slice (product API contract 11, interface contract 28, ADR 0127) is accepted 2026-12-23 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51377983755](https://github.com/Andre1Becker/SynapBench/actions/runs/51377983755) on `fed4371`; acceptance-commit CI run [51380555536](https://github.com/Andre1Becker/SynapBench/actions/runs/51380555536) on `533c254` passed. The [live route-scope (model/effort scope) UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-route-scope-modeleffort-scope-ui-fixture-backed) slice (product API contract 11, interface contract 27, ADR 0125) is accepted 2026-12-23 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51351476458](https://github.com/Andre1Becker/SynapBench/actions/runs/51351476458) on `c704735`; acceptance-commit CI run [51355589184](https://github.com/Andre1Becker/SynapBench/actions/runs/51355589184) on `c58ed40` passed. The [live approval inbox and decision UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-approval-inbox-and-decision-ui-fixture-backed) slice (product API contract 11, interface contract 26, ADR 0124) is accepted 2026-12-23 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51332408054](https://github.com/Andre1Becker/SynapBench/actions/runs/51332408054) on `1fa8790`; acceptance-commit CI run [51335825788](https://github.com/Andre1Becker/SynapBench/actions/runs/51335825788) on `36cd82f` passed. The [live steering UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-steering-ui-fixture-backed) slice (product API contract 11, interface contract 25, ADR 0123) is accepted 2026-12-23 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51318054104](https://github.com/Andre1Becker/SynapBench/actions/runs/51318054104) on `3592fae` and acceptance-commit CI run [51321379688](https://github.com/Andre1Becker/SynapBench/actions/runs/51321379688) on `4fbd38f`. The [live task controls UI (stop, cancel and resume) (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-task-controls-ui-stop-cancel-and-resume-fixture-backed) slice (product API contract 11, interface contract 24, ADR 0122) is accepted 2026-12-23 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51298631977](https://github.com/Andre1Becker/SynapBench/actions/runs/51298631977) on `a82066d` and acceptance-commit CI run [51302974977](https://github.com/Andre1Becker/SynapBench/actions/runs/51302974977) on `9814534`. The [required task goal and composer free-text goal submission (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--required-task-goal-and-composer-free-text-goal-submission-fixture-backed) slice (product API contract 11, interface contract 23, ADR 0121) is accepted 2026-12-23 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51274212062](https://github.com/Andre1Becker/SynapBench/actions/runs/51274212062) on `54ff9d3` and acceptance-commit CI run [51278334823](https://github.com/Andre1Becker/SynapBench/actions/runs/51278334823) on `c4e6b41`. The [subscription plan quota usage display (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--subscription-plan-quota-usage-display-fixture-backed) slice (interface contract 22, ADR 0120) is accepted 2026-12-23 under the standing owner approval with local fixture/gate evidence and passing implementation CI run [51255158488](https://github.com/Andre1Becker/SynapBench/actions/runs/51255158488) on `2705eb4` and acceptance-commit CI run [51259985745](https://github.com/Andre1Becker/SynapBench/actions/runs/51259985745) on `ead5f53`. Open remainder: pause and emergency-stop UI; write-route wiring for `synapbench serve`; live browser evidence against a real write-capable service; full Workbench shell live binding over fixture scenarios/views and management surfaces; second-device view; manual assistive-technology/OS-keyboard/native-zoom checks; packaged installers; Round 28 interface levels, contextual surfacing and habit adaptation (decided, not implemented); WP12 closure and Gate D. The full status history and per-slice evidence are in the [slice evidence](evidence/WP12-interface-slices.md#status-history).
- Dependencies: WP00 accepted for concepts; WP01 contracts for the shell. The [work plan](../work-plan.md#delivery-sequence) allows design alongside WP05.
- Reviewer: project owner for scope and visual choice; independent accessibility and authorization review before shell acceptance.

## Objective and non-goals

Compare three ways to work on the same task before choosing a default. [Round 9, Q165](../round-9-decisions.md) names the concepts. Focus keeps the conversation central and reveals details on demand. Workbench puts the file diff beside the conversation at the cost of reading width. Control Center makes dependencies and blockers visible at the cost of more competing information. The owner selected Workbench after the comparison.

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

Approved cap for the concept slice: 6 agent-hours, €0 external spend, local fixtures only. Stop for review at the cap or if external access is needed. Record elapsed time, token use if available, costs and untested checks with results.

## Slice history

Accepted slice proposals and their results are recorded verbatim in the [WP12 slice evidence](evidence/WP12-interface-slices.md). New accepted slices add one line here and their detail there.

- [Accepted slice — live cursor retention across reload (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-cursor-retention-across-reload-fixture-backed)
- [Accepted slice — live steering invalidation selection UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-steering-invalidation-selection-ui-fixture-backed)
- [Accepted slice — live emergency-stop UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-emergency-stop-ui-fixture-backed)
- [Accepted slice — live route-scope (model/effort scope) UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-route-scope-modeleffort-scope-ui-fixture-backed)
- [Accepted slice — live approval inbox and decision UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-approval-inbox-and-decision-ui-fixture-backed)
- [Accepted slice — live steering UI (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-steering-ui-fixture-backed)
- [Accepted slice — live task controls UI (stop, cancel and resume) (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--live-task-controls-ui-stop-cancel-and-resume-fixture-backed)
- [Accepted slice — required task goal and composer free-text goal submission (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--required-task-goal-and-composer-free-text-goal-submission-fixture-backed)
- [Accepted slice — subscription plan quota usage display (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--subscription-plan-quota-usage-display-fixture-backed)
- [Interface contract documentation restructure](evidence/WP12-interface-slices.md#interface-contract-documentation-restructure)

- [Accepted slice — live write-enabled composer (task submission with fresh owner reauthentication)](evidence/WP12-interface-slices.md#accepted-slice--live-write-enabled-composer-task-submission-with-fresh-owner-reauthentication)
- [Accepted slice — live product API connection (read-only task list and event stream)](evidence/WP12-interface-slices.md#accepted-slice--live-product-api-connection-read-only-task-list-and-event-stream)
- [Shell slice — Workbench shell over WP01 contracts](evidence/WP12-interface-slices.md#shell-slice--workbench-shell-over-wp01-contracts)
- [Accepted slice — ETA presentation in shared task components](evidence/WP12-interface-slices.md#accepted-slice--eta-presentation-in-shared-task-components)
- [Accepted slice — Shared task views over the fixture task graph](evidence/WP12-interface-slices.md#accepted-slice--shared-task-views-over-the-fixture-task-graph)
- [Accepted slice — Knowledge management read-only view](evidence/WP12-interface-slices.md#accepted-slice--knowledge-management-read-only-view)
- [Accepted slice — Graph, Agents and Goals views](evidence/WP12-interface-slices.md#accepted-slice--graph-agents-and-goals-views)
- [Accepted slice — Shared-element morphing between views (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--shared-element-morphing-between-views-fixture-backed)
- [Accepted slice — Full scenario end states (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--full-scenario-end-states-fixture-backed)

## Result

- [Interface contract documentation restructure result](evidence/WP12-interface-slices.md#interface-contract-documentation-restructure-result)

Per-slice results are in the [slice evidence](evidence/WP12-interface-slices.md#result):

- [Live cursor retention across reload result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#live-cursor-retention-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Live steering invalidation selection UI result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#live-steering-invalidation-selection-ui-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Live emergency-stop UI result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#live-emergency-stop-ui-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Live route-scope (model/effort scope) UI result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#live-route-scope-modeleffort-scope-ui-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Live approval inbox and decision UI result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#live-approval-inbox-and-decision-ui-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Live steering UI result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#live-steering-ui-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Live task controls UI (stop, cancel and resume) result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#live-task-controls-ui-stop-cancel-and-resume-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Required task goal and composer free-text goal submission result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#required-task-goal-and-composer-free-text-goal-submission-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Subscription plan quota usage display result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#subscription-plan-quota-usage-display-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Local concept comparison, 2026-12-17](evidence/WP12-interface-slices.md#local-concept-comparison-2026-12-17)
- [Owner decision, 2026-12-17](evidence/WP12-interface-slices.md#owner-decision-2026-12-17)
- [Design interview, Round 11 (2026-12-17)](evidence/WP12-interface-slices.md#design-interview-round-11-2026-12-17)
- [High-fidelity prototype, 2026-12-17](evidence/WP12-interface-slices.md#high-fidelity-prototype-2026-12-17)
- [Prototype completion and shell note (2026-12-17)](evidence/WP12-interface-slices.md#prototype-completion-and-shell-note-2026-12-17)
- [Shell scope proposal, 2026-12-17](evidence/WP12-interface-slices.md#shell-scope-proposal-2026-12-17)
- [Owner decision — shell slice approved, 2026-12-17](evidence/WP12-interface-slices.md#owner-decision--shell-slice-approved-2026-12-17)
- [Shell sub-slice 1 — stack and editor validation, 2026-12-17, owner accepted](evidence/WP12-interface-slices.md#shell-sub-slice-1--stack-and-editor-validation-2026-12-17-owner-accepted)
- [Shell sub-slice 2 — shared design system and shell structure, 2026-12-18, owner accepted](evidence/WP12-interface-slices.md#shell-sub-slice-2--shared-design-system-and-shell-structure-2026-12-18-owner-accepted)
- [Shell sub-slice 3 — WP01-backed read-only fixture binding, 2026-12-18, owner accepted](evidence/WP12-interface-slices.md#shell-sub-slice-3--wp01-backed-read-only-fixture-binding-2026-12-18-owner-accepted)
- [Shell sub-slice 4 — desktop and web parity, 2026-12-19, owner accepted](evidence/WP12-interface-slices.md#shell-sub-slice-4--desktop-and-web-parity-2026-12-19-owner-accepted)
- [Shell sub-slice 5 — accessibility and CI hardening, 2026-12-19, owner accepted](evidence/WP12-interface-slices.md#shell-sub-slice-5--accessibility-and-ci-hardening-2026-12-19-owner-accepted)
- [Owner decision — ETA slice approved, 2026-12-17](evidence/WP12-interface-slices.md#owner-decision--eta-slice-approved-2026-12-17)
- [ETA presentation slice status, 2026-12-17](evidence/WP12-interface-slices.md#eta-presentation-slice-status-2026-12-17)
- [Shared task views slice — 2026-12-19, local fixture/build and remote CI evidence, owner accepted](evidence/WP12-interface-slices.md#shared-task-views-slice--2026-12-19-local-fixturebuild-and-remote-ci-evidence-owner-accepted)
- [ETA presentation slice — 2026-12-19, local fixture/build and remote CI evidence, owner accepted](evidence/WP12-interface-slices.md#eta-presentation-slice--2026-12-19-local-fixturebuild-and-remote-ci-evidence-owner-accepted)
- [Brand assets refresh — 2026-12-19, accepted under standing owner approval](evidence/WP12-interface-slices.md#brand-assets-refresh--2026-12-19-accepted-under-standing-owner-approval)
- [Knowledge management read-only view slice — 2026-12-19, local fixture/build and remote CI evidence, owner accepted](evidence/WP12-interface-slices.md#knowledge-management-read-only-view-slice--2026-12-19-local-fixturebuild-and-remote-ci-evidence-owner-accepted)
- [Graph, Agents and Goals views slice — 2026-12-19, local fixture/build and remote CI evidence, owner accepted](evidence/WP12-interface-slices.md#graph-agents-and-goals-views-slice--2026-12-19-local-fixturebuild-and-remote-ci-evidence-owner-accepted)
- [Shared-element morphing between views slice — 2026-12-20, local fixture/build and remote CI evidence, owner accepted](evidence/WP12-interface-slices.md#shared-element-morphing-between-views-slice--2026-12-20-local-fixturebuild-and-remote-ci-evidence-owner-accepted)
- [Full scenario end states slice — 2026-12-20, local fixture/build and remote CI evidence, owner accepted](evidence/WP12-interface-slices.md#full-scenario-end-states-slice--2026-12-20-local-fixturebuild-and-remote-ci-evidence-owner-accepted)
