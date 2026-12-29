# WP12 — Interface concepts and shared shell

- Status: In progress. Open remainder: Live Workbench binding remainder (diffs in the live view);  live management-view binding and controls; live vault unlock/lock; manual accessibility, keyboard and zoom checks; packaged installers; interface levels and contextual surfacing (Round 28); closure and Gate D. Status history and per-slice evidence are in the [slice evidence](evidence/WP12-interface-slices.md#status-history).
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

- [Accepted slice — brand kit adoption (neon kit)](evidence/WP12-interface-slices.md#accepted-slice--brand-kit-adoption-neon-kit)
Accepted slice proposals and their results are recorded verbatim in the [WP12 slice evidence](evidence/WP12-interface-slices.md). New accepted slices add one line here and their detail there.

- [Accepted slice — optimization management view (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--optimization-management-view-fixture-backed)
- [Accepted slice — scheduler management view (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--scheduler-management-view-fixture-backed)
- [Accepted slice — analytics management view (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--analytics-management-view-fixture-backed)
- [Accepted slice — security dashboard management view (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--security-dashboard-management-view-fixture-backed)
- [Accepted slice — extension registry and provenance management view (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--extension-registry-and-provenance-management-view-fixture-backed)
- [Accepted slice — vault and credential metadata management view (fixture-backed)](evidence/WP12-interface-slices.md#accepted-slice--vault-and-credential-metadata-management-view-fixture-backed)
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
- [Accepted slice — Achievement notice motion, Settings window and compact Vault view](evidence/WP12-interface-slices.md#accepted-slice--achievement-notice-motion-settings-window-and-compact-vault-view)

- Beta S6, first-run setup views in the live view: accepted with fixture evidence, CI run 52439117583, recorded in [WP13](WP13-live-ui-dashboards.md#slice-proposal--first-run-setup-views-in-the-live-view-beta-s6).

## Result

- [Interface contract documentation restructure result](evidence/WP12-interface-slices.md#interface-contract-documentation-restructure-result)

Per-slice results are in the [slice evidence](evidence/WP12-interface-slices.md#result):

- [Brand kit adoption result (neon kit, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#brand-kit-adoption-result-neon-kit-accepted-under-the-standing-owner-approval)
- [Optimization management view result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#optimization-management-view-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Scheduler management view result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#scheduler-management-view-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Analytics management view result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#analytics-management-view-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Security dashboard management view result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#security-dashboard-management-view-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Extension registry and provenance management view result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#extension-registry-and-provenance-management-view-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
- [Vault and credential metadata management view result (fixture-backed, independently reviewed, accepted under the standing owner approval)](evidence/WP12-interface-slices.md#vault-and-credential-metadata-management-view-result-fixture-backed-independently-reviewed-accepted-under-the-standing-owner-approval)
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
