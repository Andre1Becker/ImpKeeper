# Work package briefs

Create `WPxx-<slug>.md` here when a package starts and keep it updated at completion. This page is the template; [WP00](WP00-discovery.md), [WP01](WP01-foundation.md), [WP02](WP02-security-vault.md), [WP03](WP03-provider-adapters.md) and [WP04](WP04-runtime-tools.md) are complete (owner accepted 2026-12-16 and 2026-12-17; WP02 recorded 86 tests and remote CI run 49887301812; WP03 recorded 115 tests and remote CI runs 49893055787 and 49893578241; WP04 recorded 232 tests and remote CI runs 50003147221 and 50003574437 on its approved fixture-only scope).

The next package is [WP05 — Orchestrator](WP05-orchestrator.md) (persistent tasks, recovery, delegation, scheduler and emergency stop); its brief was created 2026-12-17 and is in progress. Host dispatch denial blocking and nested durable slots have local and remote CI evidence; owner review is pending. The [durable receipt and checkpoint slice](WP05-orchestrator.md#accepted-slice--durable-verified-receipts-and-checkpoint-links) has local fixture evidence and passing remote CI under ADR 0034; owner accepted it on 2026-12-17. The [competing-write conflict records and explicit promotion slice](WP05-orchestrator.md#accepted-slice--competing-write-conflict-records-and-explicit-promotion) has local fixture evidence and passing remote CI run 50081936318 on `4a32f02` under ADR 0036; owner accepted it on 2026-12-17. The [loop detection with bounded stops slice](WP05-orchestrator.md#accepted-slice--loop-detection-with-bounded-stops) has local fixture evidence and passing remote CI run 50091588254 on `bff4f37` under ADR 0037; owner accepted it on 2026-12-17. The [explicit triggers and scheduling slice](WP05-orchestrator.md#current-slice--explicit-triggers-and-scheduling) is owner-approved with local fixture evidence recorded below; remote CI run 50105994645 passed, owner review pending. The [persistent emergency stop and selective owner release slice](WP05-orchestrator.md#accepted-slice--persistent-emergency-stop-with-selective-owner-release) has local fixture evidence and passing remote CI run 50122907043 on `3509978` under ADR 0041; owner accepted it on 2026-12-17. The [session rotation and provider-change handover slice](WP05-orchestrator.md#accepted-slice--session-rotation-and-provider-change-handover) has local fixture evidence and passing remote CI run 50142834406 on `24b497a` under ADR 0042; owner accepted it on 2026-12-17. The [source-labelled ETA values slice](WP05-orchestrator.md#accepted-slice--source-labelled-eta-values-with-wp12) has local fixture evidence and passing remote CI run 50158801298 on `1100ac9` under ADR 0043 (contract 14, schema 14); owner accepted the WP05 part on 2026-12-17, and the WP12 presentation part remains not started. WP05 remains in progress. The [WP06 — Quota and failover](WP06-quota-failover.md) and [WP07 — Context engine](WP07-context-engine.md) briefs were approved by the owner on 2026-12-17; implementation is authorized from each first slice (contract and fixture-backed engine). The [WP06 first slice](WP06-quota-failover.md#accepted-slice--fixture-backed-contract-quota-ledger-and-failover-engine) was accepted by the owner on 2026-12-17 under [ADR 0044](../adr/0044-wp06-quota-failover-engine.md) (contract 15, schema 15; 415 workspace tests across 44 suites, 20 CLI fixtures) based on local fixture evidence and passing remote CI run [50175517251](https://github.com/Andre1Becker/SynapBench/actions/runs/50175517251) on `f265546`; the [WP06 next slice](WP06-quota-failover.md#proposed-slice--wp05wp03-integration-and-failover-handover) (WP05/WP03 integration and failover handover) was approved by the owner on 2026-12-18 ("Freigabe") and is owner accepted on 2026-12-18 ("Owner freigabe") based on local fixture and gate evidence recorded in the brief under [ADR 0045](../adr/0045-wp06-failover-integration.md) (contract 16, quota/failover contract 2, schema 15 unchanged; 429 workspace tests across 45 suites, 21 CLI fixtures) and passing remote CI runs [50185696304](https://github.com/Andre1Becker/SynapBench/actions/runs/50185696304) on `1dd1ba1`, [50186336354](https://github.com/Andre1Becker/SynapBench/actions/runs/50186336354) on `b207d92` and [50186971954](https://github.com/Andre1Becker/SynapBench/actions/runs/50186971954) on `1ad1a9d`; the [WP06 next slice](WP06-quota-failover.md#proposed-slice--policy-route-mode-and-consent-enforcement-across-scopes) (policy, route-mode and consent enforcement across scopes) is proposed and awaits owner approval; no implementation is authorized for it; WP07 remains not started.

Parallel UI track: [WP12 — Interface concepts and shared shell](WP12-interface.md) is in progress. The owner selected Workbench as the default from the [three local layouts](../../prototypes/wp12/index.html). The owner approved the [shell slice scope and acceptance tests](WP12-interface.md#shell-slice--workbench-shell-over-wp01-contracts) on 2026-12-17; sub-slice 1 (stack and editor validation, [ADR 0035](../adr/0035-wp12-shell-stack-and-editor-validation.md)) is complete and awaits owner review; next sub-slice is the design system and shell structure.

Mobile companion track: Rounds 13–16 decided the Android-only React Native/Expo pure client ([ADR 0038](../adr/0038-mobile-companion-react-native.md), [ADR 0039](../adr/0039-mobile-passkey-reauth.md)) and selected Quiet compact (Round 16 Q227); the [WP16 — Mobile companion](WP16-mobile-companion.md) brief is proposed and awaits owner approval. No implementation is authorized.

Activity office and achievements track: Round 17 ([decisions](../round-17-decisions.md)) decided the pixel-art activity office as a project-scoped Workbench view driven by a deterministic projection of recorded WP01 events and verified receipts, and the app-wide profile achievements system with the 17-goal catalogue; the [WP17 — Activity office and app-wide achievements](WP17-activity-office-achievements.md) brief is proposed and awaits owner approval. No implementation is authorized.

ETA display track: Round 18 ([decisions](../round-18-decisions.md)) decided a source-labelled ETA for Task, Attempt/delegation slot and Goal; the first slice is approved by the owner on 2026-12-17 in the [WP05 brief](WP05-orchestrator.md#accepted-slice--source-labelled-eta-values-with-wp12) (derived value, event, persistence, contract) and the [WP12 brief](WP12-interface.md#next-slice--eta-presentation-in-shared-task-components) (shared task-component presentation). The WP05 read-model part has local fixture evidence and passing remote CI run 50158801298 on `1100ac9` under ADR 0043 (contract 14, schema 14); owner accepted the WP05 part on 2026-12-17; the WP12 presentation part remains not started pending the WP12 shell task views.

## Template

```markdown
# WPxx — <title>

- Status: planned | in progress | blocked | complete
- Dependencies: WPxx, ...
- Reviewer: <name or role>

## Objective and non-goals
What this package must achieve and what it deliberately excludes.

## Scope
Allowed files, directories and tools. Public contracts that must be agreed before parallel work.

## Acceptance tests
Observable checks mapped to the work plan and the relevant decision rounds.

## Budget
Time, token or cost limits agreed before execution.

## Result
Changes, tests actually run, measurements, unresolved risks and next steps. Separate fixtures from live evidence and estimates from measurements.
```
