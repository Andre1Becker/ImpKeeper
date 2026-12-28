# ImpKeeper work plan

**Plan purpose:** this plan holds the scope sequence, acceptance checks, MVP scenario and delivery gates. Current package status, phases and gates are tracked in the [roadmap](roadmap.md); detailed slice history, test counts and CI runs are in the [roadmap history archive](archive/roadmap-history.md), the [work plan history archive](archive/work-plan-history.md) and the [package briefs](packages/README.md). Topic acceptance checks live in the files under [`work-plan/`](work-plan/) linked below. See [Round 1](round-1-decisions.md) for scope and [Round 2](round-2-decisions.md) for the architecture direction and Apache-2.0 license. This plan sequences the [project brief](agent-harness-project-brief.md); its full acceptance criteria still apply as amended by the round decisions. Nothing here authorizes implementation, live account use or spending.

For provider scope and consent, follow [Round 3](round-3-decisions.md). Experimental routes are in scope for investigation even without official support. The MVP still needs two authorized generative routes. Interface behavior follows [Round 9](round-9-decisions.md).

## Plan sections

| Topic | Document |
|---|---|
| Beta Release Ready — proposed scope, slice order and Go/No-Go checks | [beta-release-ready.md](work-plan/beta-release-ready.md) |
| Security acceptance checks | [security.md](work-plan/security.md) |
| Provider acceptance checks | [provider.md](work-plan/provider.md) |
| Orchestration and recovery acceptance checks | [orchestration-recovery.md](work-plan/orchestration-recovery.md) |
| Context and knowledge acceptance checks | [context-knowledge.md](work-plan/context-knowledge.md) |
| Adaptive routing and optimization acceptance checks | [adaptive-routing.md](work-plan/adaptive-routing.md) |
| Extension and migration acceptance checks | [extensions-migration.md](work-plan/extensions-migration.md) |
| Interface acceptance checks | [interface.md](work-plan/interface.md) |
| Mobile companion acceptance checks (Rounds 13–16) | [mobile-companion.md](work-plan/mobile-companion.md) |
| Activity office and app-wide achievements (Round 17) | [activity-office-achievements.md](work-plan/activity-office-achievements.md) |
| ETA display (Round 18) | [eta-display.md](work-plan/eta-display.md) |
| Telemetry measurement requirements | [telemetry.md](work-plan/telemetry.md) |
| Development and release acceptance checks | [development-release.md](work-plan/development-release.md) |

## Round decisions after the original plan

Planned checks are not results. Package state and open work are in the [roadmap](roadmap.md).

| Round | Subject | State and checks |
|---|---|---|
| [22](round-22-decisions.md) | Architecture extensions ([gap analysis](architecture-extensions-gap-analysis.md)) | Partly implemented; open items are listed per package in the roadmap. Checks are in the topic files. |
| [23](round-23-decisions.md) | Read-only installation doctor `impkeeper doctor` | Core checks accepted, fixture-backed ([WP01 brief](packages/WP01-foundation.md)); remaining checks planned, in the topic files. |
| [24](round-24-decisions.md) | Advisory per-task model recommendation | Not implemented; check in [adaptive routing](work-plan/adaptive-routing.md). |
| [25](round-25-decisions.md) | First-run wizard, `impkeeper setup`, project and profile wizards, autonomy defaults (template catalogue deferred) | Not implemented; checks are in the topic files. |
| [26](round-26-decisions.md) | Compression-compatibility detection and per-action opt-out | Fixture-backed library gate and inspector display implemented ([ADR 0181](adr/0181-wp07-compression-compatibility.md)); runner wiring, telemetry display and live evidence open; checks in [context and knowledge](work-plan/context-knowledge.md). |
| [27](round-27-decisions.md) | Source-code integrity between concurrent sessions | Parked: no implementation, scope or budget authorized; proposed checks remain in the round record. |
| [28](round-28-decisions.md) | Interface levels, contextual surfacing, habit adaptation | Not implemented; checks in [interface](work-plan/interface.md). |
| [29](round-29-decisions.md) | Subscription plan quota usage display | Fixture-backed data/API and display slices accepted; live probe planned. |
| [30](round-30-decisions.md) | Mistral API-key route as MVP provider B | Decided; check in the round record. |
| [31](round-31-decisions.md) | Pairing phones and worker nodes (identity only) | Fixture-backed slices accepted; two-machine check and phone revocation not exercised; checks in [security](work-plan/security.md#pairing-acceptance-checks-round-31-planned--not-results). |
| [32](round-32-decisions.md) | No re-authentication, durable device pairing | Implemented ([ADR 0172](adr/0172-remove-reauth-durable-device-sessions.md)); checks in the round record. |
| [33](round-33-decisions.md) | Chat as the central surface | Slice 1 (projects and agent profiles) implemented; slice 2 (conversation core) accepted with fixture evidence; slice 3 (chat window) accepted with fixture evidence; slice 4a (tasks from chat, backend) accepted with fixture evidence; slice 4b (tasks and approvals in chat) accepted with fixture evidence, model-initiated tools still open; slice 5a task proposals accepted with fixture evidence, slice 5b (proposals in the chat window) accepted with fixture evidence, slice 5c (confirmed task results in chat) accepted with fixture evidence ([WP18](packages/WP18-conversations.md)). |

## MVP acceptance scenario — recover a coding task remotely

The demonstration was [accepted on 2026-12-27 with stated limits](packages/evidence/WP15-integration-release-slices.md#mvp-demonstration-acceptance-2026-12-27); the [MVP task list](mvp-task-list.md) has no open MVP item. This closes no package or gate. The scenario stays as the reference for reruns.

Demonstration: ask the runtime to identify a failing test in a fixture project and cite the relevant line. Allow one read-only tool to inspect a saved test report. This exercises the full recovery path without granting shell access or modifying a real project.

1. Submit the task in project A. Show its ID and progress in the live UI. Deny a request for project B's report and keep its canary out of model input, events and exports.
2. Use an officially supported route to provider A. Record the approved tool result and checkpoint. Close the UI and restart the service after the checkpoint.
3. Inject a documented quota error at the adapter boundary on continuation. Resume the same task through authorized provider B without repeating the completed call. Separately deny fallback and verify the task waits without spending.
4. From a second device, authenticate over TLS to the headless service, reconnect to the same task and replay events. Verify one completed tool call, one final answer citing the correct line and no lost progress. Compare the trace with an uninterrupted run. Label the injected failure separately from live provider evidence.
5. Deny anonymous and revoked clients access to tasks, controls and event streams. Disconnect the remote browser during a running task and verify progress continues. Record the setup procedure and results. A localhost-only demonstration cannot pass the MVP gate.

**Pass condition:** retain a reproducible fixture, expected answer, redacted trace, restart procedure, denial results and usage report. Both providers need authorized live smoke evidence; offline fixtures alone demonstrate only the control flow. If either account is unavailable, report the gap rather than lowering the gate.

## Delivery sequence

The original gates describe **full package completion**. The MVP used only the required parts of those packages, in dependency order. Track remaining work separately. A partial dependency permits only a reviewed integration against its agreed contract, not full package sign-off.

| Gate | MVP work | Full gate exit |
|---|---|---|
| A | WP00 discovery, then WP01 contracts, migrations, event replay and CI. Start WP12 mockups after discovery and WP10 trace design with WP01. | Approve discovery findings and reproduce build, migration and replay in CI. |
| B | WP02 authenticated remote access, TLS, project policy, broker and approvals → WP03 two adapters → WP04 one read-only tool. | Complete vault, sandbox and restore tests, six adapter contracts, authorized smoke tests and coding and smart home dry runs. |
| C | WP05 persistent task and restart → WP06 controlled failover. Agree on the handover contract before parallel WP07 work. | Verify subagents, scheduler, task controls, quota exhaustion, recovery, compression benchmark and session rotation. |
| D | Validate WP08 project isolation before the WP09 local management slice. Integrate WP10 trace and WP13 live task view with the selected WP12 shell. The MVP demonstration precedes expanding provider and feature coverage (accepted 2026-12-27). | WP08 isolated retrieval → WP09 extensions. Finish WP10 instrumentation across WP03–09. Benchmark WP11 routing after WP03, WP06, WP07 and WP10. |
| E | No self-optimization or release packaging required for the demonstration. | WP14 after WP08–11: prove regression detection and rollback. WP15 after all other packages: independent security and architecture reviews, end-to-end scenarios, install, upgrade, restore and release documentation. |

**UI track:** the owner [selected Workbench](packages/evidence/WP12-interface-slices.md#owner-decision-2026-12-17) as the default. Keep Focus and Control Center as optional presets. Slice status is in the [roadmap](roadmap.md) and [WP12 brief](packages/WP12-interface.md).

### Slice selection and parallel work

Optimize for time to the next accepted outcome, not WP number or the number of busy agents. Within the authorized scope:

1. **Finish the active slice** through required review, checks and CI before switching, unless blocked. At each boundary, use the [roadmap priority](roadmap.md#open-work-ordered). Pick the smallest testable slice that advances the first unfinished outcome. For equally useful choices, prefer finishing work already started in the same WP.
2. **Resolve dependencies first.** If another WP supplies a missing prerequisite, take only the slice needed to unblock the outcome, then return. If waiting for live evidence, an external decision or another session, take the next ready slice in priority order. Record the blocker, interim choice and return condition in the active package brief or handoff. Recheck at the next slice boundary; resume the higher priority as soon as ready.
3. **Parallelize only for a specific time saving.** Keep one primary slice. Start an independent slice only if it shortens the path to acceptance or uses otherwise idle time without delaying the primary slice. Agree interfaces and record owners, separate worktrees and the expected saving before starting. Serialize changes to shared files, migrations, version counters or mutable test state. If coordination or review would slow the primary slice, stay sequential.

A switch does not close the deferred work. Package and gate exits still require their own evidence.

## Decisions to resolve

- Before optimization: agree on benchmark tasks, quality thresholds and baseline measurements.

Settled: project name ImpKeeper ([ADR 0152](adr/0152-project-rename-impkeeper.md); Dungeon Keeper 2 names are EA IP, so only generic and subsystem names are used), MVP provider B ([Round 30](round-30-decisions.md)) and live-test accounts and ceilings ([Round 20](round-20-decisions.md)).

For each package, record scope, dependencies, permitted tools and files, budget, acceptance checks, actual results, unresolved risks and reviewer. Compare quality, duration, tokens and cost per successful task against the baseline. Do not claim savings from fewer calls alone.
