# SynapBench work plan

**Plan purpose:** this plan holds the scope sequence, acceptance checks, MVP scenario and delivery gates. Current package status, phases and gates are tracked in the [roadmap](roadmap.md); detailed slice history, test counts and CI runs are in the [roadmap history archive](archive/roadmap-history.md), the [work plan history archive](archive/work-plan-history.md) and the [package briefs](packages/README.md). Topic acceptance checks live in the files under [`work-plan/`](work-plan/) linked below. See [Round 1](round-1-decisions.md) for scope and [Round 2](round-2-decisions.md) for the architecture direction and Apache-2.0 license. This plan sequences the [project brief](agent-harness-project-brief.md); its full acceptance criteria still apply as amended by the round decisions. Nothing here authorizes implementation, live account use or spending.

For provider scope and consent, follow [Round 3](round-3-decisions.md). Experimental routes are in scope for investigation even without official support. The MVP still needs two authorized generative routes. Interface behavior follows [Round 9](round-9-decisions.md).

## Plan sections

| Topic | Document |
|---|---|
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

Architecture extensions supplied 2026-12-21 are decided in [Round 22](round-22-decisions.md) (all recommendations accepted) and analysed in the [gap analysis](architecture-extensions-gap-analysis.md); their planned checks are appended to the listed sections and are not results.
Round 23 (2026-12-21) decides the read-only installation doctor `synapbench doctor` (all recommendations accepted); its planned checks are appended to the listed sections and are not results; the WP01 core slice is accepted fixture-backed ([WP01 brief](packages/WP01-foundation.md)), the remaining checks stay planned.
Round 24 (2026-12-21) decides the advisory per-task model recommendation (Q291–Q295, all recommendations accepted); its planned check is appended to the adaptive routing acceptance section and is not a result.
Round 25 (2026-12-21) decides the first-run wizard, the non-interactive `synapbench setup --manifest` path, the agent profile concept, the `project new`/`profile new` wizards and the autonomy/override defaults (template catalogue deferred) (all recommendations accepted); its planned checks are appended to the listed sections and are not results.
Round 26 (2026-12-22) records the owner amendment for compression-compatibility detection and a per-action compression opt-out when a model reports compressed input or output as unusable; its planned checks are appended to the context acceptance section and are not results.
Round 27 (2026-12-22) is parked: the owner amendment narrows it to source-code integrity between concurrent sessions and no implementation, slice scope or budget is authorized; its proposed acceptance checks remain in the round record and are not results.
Round 28 (2026-12-22) decides interface levels (Chat, Focus, Workbench, Control Center, Custom), contextual surfacing with the "plop" appearance motion and records the owner amendment that the interface adapts to user habits (remaining recommendations accepted); its planned checks are appended to the interface acceptance section and are not results.
Round 29 (2026-12-22) decides subscription plan quota usage display (Q332–Q337, all recommendations accepted); the fixture-backed data/API and WP12 display slices are accepted 2026-12-23 under the standing owner approval (implementation CI runs 51238264002 on `f8d23066` and 51255158488 on `2705eb4`); the remaining live probe stays planned and is not a result.

## MVP acceptance scenario — recover a coding task remotely

The current ordered task list toward this gate is the [MVP task list](mvp-task-list.md).

Proposed demonstration: ask the runtime to identify a failing test in a fixture project and cite the relevant line. Allow one read-only tool to inspect a saved test report. This exercises the full recovery path without granting shell access or modifying a real project.

1. Submit the task in project A. Show its ID and progress in the live UI. Deny a request for project B's report and keep its canary out of model input, events and exports.
2. Use an officially supported route to provider A. Record the approved tool result and checkpoint. Close the UI and restart the service after the checkpoint.
3. Inject a documented quota error at the adapter boundary on continuation. Resume the same task through authorized provider B without repeating the completed call. Separately deny fallback and verify the task waits without spending.
4. From a second device, authenticate over TLS to the headless service, reconnect to the same task and replay events. Verify one completed tool call, one final answer citing the correct line and no lost progress. Compare the trace with an uninterrupted run. Label the injected failure separately from live provider evidence.
5. Deny anonymous and revoked clients access to tasks, controls and event streams. Disconnect the remote browser during a running task and verify progress continues. Record the setup procedure and results. A localhost-only demonstration cannot pass the MVP gate.

**Pass condition:** retain a reproducible fixture, expected answer, redacted trace, restart procedure, denial results and usage report. Both providers need authorized live smoke evidence; offline fixtures alone demonstrate only the control flow. If either account is unavailable, report the gap rather than lowering the gate.

## Delivery sequence

The original gates describe **full package completion**. The proposed MVP uses only the required parts of those packages, in dependency order. Track remaining work separately. A partial dependency permits only a reviewed integration against its agreed contract, not full package sign-off.

| Gate | MVP work | Full gate exit |
|---|---|---|
| A | WP00 discovery, then WP01 contracts, migrations, event replay and CI. Start WP12 mockups after discovery and WP10 trace design with WP01. | Approve discovery findings and reproduce build, migration and replay in CI. |
| B | WP02 authenticated remote access, TLS, project policy, broker and approvals → WP03 two adapters → WP04 one read-only tool. | Complete vault, sandbox and restore tests, six adapter contracts, authorized smoke tests and coding and smart home dry runs. |
| C | WP05 persistent task and restart → WP06 controlled failover. Agree on the handover contract before parallel WP07 work. | Verify subagents, scheduler, task controls, quota exhaustion, recovery, compression benchmark and session rotation. |
| D | Validate WP08 project isolation before the WP09 local management slice. Integrate WP10 trace and WP13 live task view with the selected WP12 shell. Run the MVP demonstration before expanding provider and feature coverage. | WP08 isolated retrieval → WP09 extensions. Finish WP10 instrumentation across WP03–09. Benchmark WP11 routing after WP03, WP06, WP07 and WP10. |
| E | No self-optimization or release packaging required for the demonstration. | WP14 after WP08–11: prove regression detection and rollback. WP15 after all other packages: independent security and architecture reviews, end-to-end scenarios, install, upgrade, restore and release documentation. |

**UI track:** the owner [selected Workbench](packages/evidence/WP12-interface-slices.md#owner-decision-2026-12-17) as the default. Keep Focus and Control Center as optional presets. Slice status is in the [roadmap](roadmap.md) and [WP12 brief](packages/WP12-interface.md).

## Decisions to resolve

- Project name: the owner raised renaming SynapBench to **ImpKeeper** (Dungeon Keeper 2 allusion; `impkeeper` was free on crates.io and as a GitHub repository name under the owner account on 2026-12-24). The rename is not scheduled; a full rename is estimated at 5–8.5 working days across three to four slices, and the DK2 reference stays limited to generic and subsystem names because the distinctive Dungeon Keeper 2 names are EA IP. Decision open: whether and when to rename.
- MVP provider B is the Mistral API-key route ([Round 30](round-30-decisions.md) Q338, 2026-12-24, Round 20 ceilings); its planned check is in the round record.
- Live-test accounts and ceilings are recorded in [Round 20](round-20-decisions.md) (2026-12-20): mixed, currency-neutral API-key/subscription ceilings, OpenAI/Anthropic subscription routes under ADR 0009 and a DeepSeek API key. The authorized live smoke runs are executed and recorded in the [WP03 brief](packages/WP03-provider-adapters.md); the MVP demonstration and its live route evidence remain open. Before optimization: agree on benchmark tasks, quality thresholds and baseline measurements.

For each package, record scope, dependencies, permitted tools and files, budget, acceptance checks, actual results, unresolved risks and reviewer. Compare quality, duration, tokens and cost per successful task against the baseline. Do not claim savings from fewer calls alone.
