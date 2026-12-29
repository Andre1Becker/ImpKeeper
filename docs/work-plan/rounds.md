# Round decisions

[work-plan](../work-plan.md)

## Round decisions after the original plan

Planned checks are not results. Package state and open work are in the [roadmap](../roadmap.md).

| Round | Subject | State and checks |
|---|---|---|
| [22](../round-22-decisions.md) | Architecture extensions ([gap analysis](../architecture-extensions-gap-analysis.md)) | Partly implemented; open items are listed per package in the roadmap. Checks are in the topic files. |
| [23](../round-23-decisions.md) | Read-only installation doctor `impkeeper doctor` | Core checks accepted, fixture-backed ([WP01 brief](../packages/WP01-foundation.md)); remaining checks planned, in the topic files. |
| [24](../round-24-decisions.md) | Advisory per-task model recommendation | Not implemented; check in [adaptive routing](adaptive-routing.md). |
| [25](../round-25-decisions.md) | First-run wizard, `impkeeper setup`, project and profile wizards, autonomy defaults (template catalogue deferred) | Not implemented; checks are in the topic files. |
| [26](../round-26-decisions.md) | Compression-compatibility detection and per-action opt-out | Fixture-backed library gate and inspector display implemented ([ADR 0181](../adr/0181-wp07-compression-compatibility.md)); runner wiring, telemetry display and live evidence open; checks in [context and knowledge](context-knowledge.md). |
| [27](../round-27-decisions.md) | Source-code integrity between concurrent sessions | Parked: no implementation, scope or budget authorized; proposed checks remain in the round record. |
| [28](../round-28-decisions.md) | Interface levels, contextual surfacing, habit adaptation | Not implemented; checks in [interface](interface.md). |
| [29](../round-29-decisions.md) | Subscription plan quota usage display | Fixture-backed data/API and display slices accepted; live probe planned. |
| [30](../round-30-decisions.md) | Mistral API-key route as MVP provider B | Decided; check in the round record. |
| [31](../round-31-decisions.md) | Pairing phones and worker nodes (identity only) | Fixture-backed slices accepted; two-machine check and phone revocation not exercised; checks in [security](security.md#pairing-acceptance-checks-round-31-planned--not-results). |
| [32](../round-32-decisions.md) | No re-authentication, durable device pairing | Implemented ([ADR 0172](../adr/0172-remove-reauth-durable-device-sessions.md)); checks in the round record. |
| [33](../round-33-decisions.md) | Chat as the central surface | Slice 1 (projects and agent profiles) implemented; slice 2 (conversation core) accepted with fixture evidence; slice 3 (chat window) accepted with fixture evidence; slice 4a (tasks from chat, backend) accepted with fixture evidence; slice 4b (tasks and approvals in chat) accepted with fixture evidence, model-initiated tools still open; slice 5a task proposals accepted with fixture evidence, slice 5b (proposals in the chat window) accepted with fixture evidence, slice 5c (confirmed task results in chat) accepted with fixture evidence ([WP18](../packages/WP18-conversations.md)). |
