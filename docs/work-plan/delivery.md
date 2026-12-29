# Delivery sequence

[work-plan](../work-plan.md)

The original gates describe **full package completion**. The MVP used only the required parts of those packages, in dependency order. Track remaining work separately. A partial dependency permits only a reviewed integration against its agreed contract, not full package sign-off.

| Gate | MVP work | Full gate exit |
|---|---|---|
| A | WP00 discovery, then WP01 contracts, migrations, event replay and CI. Start WP12 mockups after discovery and WP10 trace design with WP01. | Approve discovery findings and reproduce build, migration and replay in CI. |
| B | WP02 authenticated remote access, TLS, project policy, broker and approvals → WP03 two adapters → WP04 one read-only tool. | Complete vault, sandbox and restore tests, six adapter contracts, authorized smoke tests and coding and smart home dry runs. |
| C | WP05 persistent task and restart → WP06 controlled failover. Agree on the handover contract before parallel WP07 work. | Verify subagents, scheduler, task controls, quota exhaustion, recovery, compression benchmark and session rotation. |
| D | Validate WP08 project isolation before the WP09 local management slice. Integrate WP10 trace and WP13 live task view with the selected WP12 shell. The MVP demonstration precedes expanding provider and feature coverage (accepted 2026-12-27). | WP08 isolated retrieval → WP09 extensions. Finish WP10 instrumentation across WP03–09. Benchmark WP11 routing after WP03, WP06, WP07 and WP10. |
| E | No self-optimization or release packaging required for the demonstration. | WP14 after WP08–11: prove regression detection and rollback. WP15 after all other packages: independent security and architecture reviews, end-to-end scenarios, install, upgrade, restore and release documentation. |

**UI track:** the owner [selected Workbench](../packages/evidence/WP12/evidence-29.md#owner-decision-2026-12-17) as the default. Keep Focus and Control Center as optional presets. Slice status is in the [roadmap](../roadmap.md) and [WP12 brief](../packages/WP12-interface.md).
