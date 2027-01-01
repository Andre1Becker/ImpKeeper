# ImpKeeper work plan

[Self-hosting fast track](work-plan/self-hosting.md) takes priority over unrelated beta work.

**Plan purpose:** this plan holds the scope sequence, acceptance checks, MVP scenario and delivery gates. Current package status, phases and gates are tracked in the [roadmap](roadmap.md); detailed slice history, test counts and CI runs are in the [roadmap history archive](archive/roadmap-history.md), the [work plan history archive](archive/work-plan-history.md) and the [package briefs](packages/README.md). Topic acceptance checks live in the files under [`work-plan/`](work-plan/) linked below. See [Round 1](round-1-decisions.md) for scope and [Round 2](round-2-decisions.md) for the architecture direction and Apache-2.0 license. This plan sequences the [project brief](agent-harness-project-brief.md); its full acceptance criteria still apply as amended by the round decisions. Nothing here authorizes implementation, live account use or spending.

For provider scope and consent, follow [Round 3](round-3-decisions.md). Experimental routes are in scope for investigation even without official support. The MVP scenario requires two authorized generative routes. Interface behavior follows [Round 9](round-9-decisions.md) as amended by [Round 34](round-34-decisions.md) (Signature default and layout).

[Gate exits](#delivery-sequence) · [Slice selection](#slice-selection-and-parallel-work) · [Package status](roadmap.md#package-status)

## Plan sections

| Topic | Document |
|---|---|
| Beta Release Ready — status, next action, phases and Go/No-Go checks | [beta-release-ready.md](work-plan/beta-release-ready.md) |
| Code review findings and planned fixes and refactoring | [code-quality.md](work-plan/code-quality.md) |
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

- [Round decisions](work-plan/rounds.md)
- [MVP acceptance scenario](work-plan/mvp.md)
- [Open decisions and reporting](work-plan/decisions.md)

## Delivery sequence

[MVP work, full gate exits and UI track](work-plan/delivery.md)

### Slice selection and parallel work

Optimize for time to the next accepted outcome, not WP number or the number of busy agents. Within the authorized scope:

1. **Finish the active slice** through required review, checks and CI before switching, unless blocked. At each boundary, use the [beta next action](work-plan/beta-release-ready.md) for implementation and the [roadmap](roadmap.md#open-work-ordered) for full closures. Pick the smallest testable slice that advances the first unfinished outcome. For equally useful choices, prefer finishing work already started in the same WP.
2. **Resolve dependencies first.** If another WP supplies a missing prerequisite, take only the slice needed to unblock the outcome, then return. If waiting for live evidence, an external decision or another session, take the next ready slice in priority order. Record the blocker, interim choice and return condition in the active package brief or handoff. Recheck at the next slice boundary; resume the higher priority as soon as ready.
3. **Parallelize only for a specific time saving.** Keep one primary slice. Start an independent slice only if it shortens the path to acceptance or uses otherwise idle time without delaying the primary slice. Agree interfaces and record owners, separate worktrees and the expected saving before starting. Serialize changes to shared files, migrations, version counters or mutable test state. If coordination or review would slow the primary slice, stay sequential.

A switch does not close the deferred work. Package and gate exits still require their own evidence.
