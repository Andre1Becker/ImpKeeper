# Interface contract changelog

Version history of the [interface contract](../interface-contracts.md). See [WP12 slice evidence](../../packages/evidence/WP12-interface-slices.md) and [WP13 slice evidence](../../packages/evidence/WP13-live-ui-dashboards-slices.md) for acceptance and CI records. The interface version is a client compatibility marker, not a SQLite schema version.

[Pre-restructure text](https://github.com/Andre1Becker/SynapBench/blob/1bd13a13a34ac90e3295cfa407adfc61a948998f/docs/contracts/interface-contracts.md).

| Version | Date | ADR | Change | Implementing commit |
|---|---|---|---|---|
| 1 | 2026-12-18 | [0059](../../adr/0059-wp12-design-system-shell.md) | Add shared design system and shell structure | `9e27068` |
| 2 | 2026-12-18 | [0060](../../adr/0060-wp12-fixture-replay-binding.md) | Add signed replay cursor verification and fixture binding | `2f35210` |
| 3 | 2026-12-19 | [0061](../../adr/0061-wp12-desktop-web-parity.md) | Add desktop wrapper and shared WebKitGTK smoke parity | `bfb0e4a` |
| 4 | 2026-12-19 | [0062](../../adr/0062-wp12-accessibility-ci-hardening.md) | Add accessibility hardening, contrast token and flake policy | `564a64e` |
| 5 | 2026-12-19 | [0063](../../adr/0063-wp12-shared-task-views.md) | Add shared task views over the fixture task graph | `182fd34` |
| 6 | 2026-12-19 | [0064](../../adr/0064-wp12-eta-presentation.md) | Add ETA presentation over recorded eta values | `4cf0b16` |
| 7 | 2026-12-19 | [0071](../../adr/0071-wp12-knowledge-management-view.md) | Add knowledge management read-only view over a fail-closed read model | `a711e36` |
| 8 | 2026-12-19 | [0072](../../adr/0072-wp12-orchestrator-graph-agents-goals-views.md) | Add Graph, Agents and Goals views over the fixture task graph | `b013dbb` |
| 9 | 2026-12-20 | [0074](../../adr/0074-wp17-workbench-office-view.md) | Add fixture-backed Workbench Office view | `0adef82` |
| 10 | 2026-12-20 | [0075](../../adr/0075-wp17-office-controls-worker-inspector.md) | Add Office view controls and worker inspector | `e000d85` |
| 11 | 2026-12-20 | [0076](../../adr/0076-wp17-achievements-page-notices.md) | Add app-wide achievements page and unlock notices | `ea1853b` |
| 12 | 2026-12-20 | [0077](../../adr/0077-wp12-shared-element-morphing.md) | Add shared-element morphing between views | `59ddcc2` |
| 13 | 2026-12-20 | [0078](../../adr/0078-wp12-full-scenario-end-states.md) | Add full scenario end states | `429bfa4` |
| 14 | 2026-12-22 | [0105](../../adr/0105-wp12-live-product-api-workspace.md), [0106](../../adr/0106-wp02-same-origin-browser-streams.md) | Connect workbench web entry to the live product API | `b5e35cb` |
| 15 | 2026-12-22 | [0107](../../adr/0107-wp12-live-write-composer.md) | Add live write-enabled task submission composer | `f14352c` |
| 16 | 2026-12-22 | [0109](../../adr/0109-wp13-product-api-goal-binding.md) | Mirror `LIVE_PRODUCT_API_CONTRACT_VERSION = 5` (the client does not send `goal`) | `40e5bf9` |
| 17 | 2026-12-22 | [0113](../../adr/0113-wp13-product-api-pause-route.md) | Mirror `LIVE_PRODUCT_API_CONTRACT_VERSION = 6` (pause route not called) | `cce306b` |
| 18 | 2026-12-22 | [0114](../../adr/0114-wp13-product-api-emergency-stop-report.md) | Mirror `LIVE_PRODUCT_API_CONTRACT_VERSION = 7` (report route not called) | `35257e9` |
| 19 | 2026-12-22 | [0115](../../adr/0115-wp13-product-api-route-scope-routes.md) | Mirror `LIVE_PRODUCT_API_CONTRACT_VERSION = 8` (the client does not call the route-scope routes) | `fc9db3b` |
| 20 | 2026-12-23 | [0117](../../adr/0117-wp13-product-api-pin-approval.md) | Mirror `LIVE_PRODUCT_API_CONTRACT_VERSION = 9` (the client does not call the pin-approval or route-scope set/clear routes) | `e1705d2` |
| 21 | 2026-12-23 | [0119](../../adr/0119-wp13-subscription-plan-quota-usage.md) | Mirror `LIVE_PRODUCT_API_CONTRACT_VERSION = 10` (the client does not call the quota-usage read route) | `f8d2306` |
| 22 | 2026-12-23 | [0120](../../adr/0120-wp12-subscription-quota-usage-display.md) | Add subscription plan quota usage display over the fixture model display | `a96fd38` |
| 23 | 2026-12-23 | [0121](../../adr/0121-wp12-required-task-goal-and-composer-goal.md) | Require a bounded task goal on submission and mirror `LIVE_PRODUCT_API_CONTRACT_VERSION = 11` | `54ff9d3` |
| 24 | 2026-12-23 | [0122](../../adr/0122-wp12-live-task-controls.md) | Add live task controls (stop, cancel and resume) over the product API control route | `a82066d` |

The WP17 achievements change (version 11) passed [CI run 50599273171](https://github.com/Andre1Becker/SynapBench/actions/runs/50599273171).

Version 24 regenerated `ui/packages/design-system/tests/fixtures/live-api-rust-golden.json` at contract version 11 with the control-route goldens (`write.control_stop`, `write.control_resume`, `write.control_cancel`, `write.control_version_conflict`, `write.control_invalid_transition`, `write.control_missing_checkpoint`, `write.control_invalid_body`, `write.control_not_found`, `write.control_before_reauth` and `write.control_blocked`), adds `controlLiveTask` and `parseLiveControlResponse` with `LIVE_CONTROL_ACTIONS = ['stop', 'cancel', 'resume']`, `LIVE_EXPECTED_VERSION_MAX = 1_000_000` and the four control refusal labels, and adds the live workspace `Task controls` section behind an explicit confirmation gate naming the project, task id, action and expected version (`pause` is never sent). No product API contract, schema, route or response key set changed. The slice is accepted 2026-12-23 under the standing owner approval with passing implementation CI run [51298631977](https://github.com/Andre1Becker/SynapBench/actions/runs/51298631977) on `a82066d` (commit-policy, ui, desktop and checks jobs all succeeded) and acceptance-commit CI run [51302974977](https://github.com/Andre1Becker/SynapBench/actions/runs/51302974977) on `9814534` passed.

Version 23 also regenerated `ui/packages/design-system/tests/fixtures/live-api-rust-golden.json` at contract version 11 with the required-goal submission goldens (`write.submit_created` at version 2, `write.submit_missing_goal`, `write.submit_invalid_goal`, plus every read, event, resync and error body at contract version 11). `submitLiveTask` requires a `goal` string validated as `isLiveGoal` (1..=`LIVE_GOAL_MAX_CHARS` = 512 Unicode code points whose Unicode-trimmed text is non-empty, with no Unicode Cc control characters (C0, DEL and C1) and no U+2028/U+2029 line/paragraph separators, Unicode Cf format characters accepted, mirroring `valid_product_goal` and `PRODUCT_MAX_GOAL_CHARS` in `remote.rs`/`product_api.rs`; the stored goal text is never trimmed) and sends the exact two-key body `{"task_id": ..., "goal": ...}`; the goal draft keeps per project in local storage (`LIVE_GOAL_DRAFT_KEY_PREFIX`, `liveGoalDraftKey`, `readLiveGoalDraft`, `writeLiveGoalDraft`, `{version: 1, goal}`) and fails closed with `interface_live_goal_draft` on malformed or invalid stored values. No schema, control route, response key set or server contract other than the required task goal changed. Version 22 mirrored `LIVE_PRODUCT_API_CONTRACT_VERSION = 10` with the quota-usage read route not called; the fixture-backed WP12 subscription plan-quota usage display followed in interface version 22. Version 21 mirrored `LIVE_PRODUCT_API_CONTRACT_VERSION = 10` and version 20 mirrored `LIVE_PRODUCT_API_CONTRACT_VERSION = 9`; neither added a client control, parser key or composer behaviour.
