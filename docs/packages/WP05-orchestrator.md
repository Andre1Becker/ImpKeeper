# WP05 — Orchestrator

- Status: In progress. Open remainder: Q275 product API and UI callers for reversible changes and the runner command tool loop (beta C1 accepted the headless `impkeeper file-change` CLI caller and preview as fixtures); Goal ETA (Q253; beta C2 accepted attempt and slot ETA history, wait separation and restart suppression as fixtures, partial); closure and Gate C. Status history and per-slice evidence are in the [slice evidence](evidence/WP05/evidence-01.md#status-history).
- Cross-package slice: [effective autonomy and persistent overrides](evidence/WP01/records-05.md#slice-14--effective-projectprofile-autonomy-and-persistent-overrides-beta-s4) (beta S4) is recorded in the WP01 brief.
- Cross-package slice: [task-bound shell dispatch applies the effective project/profile autonomy](evidence/WP01/records-11.md) (beta S4 continued, orchestrator contract 56) is recorded in the WP01 brief.
- Cross-package slice: [task-bound tool dispatch](evidence/WP04/records-02.md) (beta B3) is recorded in the WP04 brief.
- Cross-package slice: [task-bound tool dispatch production caller](evidence/WP04/records-05.md) (beta B3 continued, orchestrator contract 57) is recorded in the WP04 brief.
- Cross-package slice: [steering invalidation and impact budget on remaining task-scoped dispatch paths](evidence/WP04/records-06.md) (beta B3 continued, orchestrator contract 58) is recorded in the WP04 brief.
- Cross-package slice: [worker resource limits on the remaining paths and mid-run lease expiry](evidence/WP04/records-07.md) (beta B3 remainder, orchestrator contract 59) is recorded in the WP04 brief.
- Cross-package slice: [real external stdio MCP server path](evidence/WP04/records-09.md) (beta B3 remainder, orchestrator contract 60) is recorded in the WP04 brief.
- Cross-package slice: [resident-memory accounting and the OS kill bound](evidence/WP04/records-10.md) (beta B3 remainder, orchestrator contract 61) is recorded in the WP04 brief.
- Cross-package slice: [task scope and dispatch gate for browser, dry-run and unbound callers](evidence/WP04/records-11.md) (beta B3 remainder, orchestrator contract 62, accepted partial with fixture evidence) is recorded in the WP04 brief.
- Dependencies: WP01 [foundation contracts](../contracts/foundation-contracts.md), WP02 [security contracts](../contracts/security-contracts.md), WP03 [provider contracts](../contracts/provider-contracts.md) and WP04 [runtime contract](../contracts/runtime-contracts.md) plus [handoff contract](../contracts/handover-contracts.md) (all complete)
- Reviewer: owner for scope and close-out; independent review of the queue/lease boundary, recovery eligibility and control transitions before close-out

## Package files

- [Objective, scope and budget](details/WP05-scope.md)
- [Acceptance tests](details/WP05-checks.md)
- [Slice history; reversible worktree file changes; policy and impact-budget gate for file changes](evidence/WP05/records-01.md)
- [historical ETA from completed work; ETA in the Activity office inspector; Investigation slice — failover target quota wait](evidence/WP05/records-02.md)
- [Result](evidence/WP05/records-03.md)
- [Reversible file-change caller and checkpoint fork through serve (beta C1)](evidence/WP05/records-04.md)
- [ETA history, wait separation and restart suppression (beta C2)](evidence/WP05/records-05.md)
- [FT-01 bounded runner tool-turn loop with one repository-confined read tool (accepted partial with fixture/loopback evidence; runner contract 41; implementation `7851717e`, CI run 53265516557)](evidence/WP05/records-06.md)
- [FT-01b multi-read runner tool loop with a fixed turn cap and token/cost budget (accepted partial with fixture/loopback evidence; runner contract 42; implementation `a53ee9f5`, CI run 53277478123)](evidence/WP05/records-07.md)
- [FT-04a isolated Git worktree, reversible multi-file patch and bounded Git diff (accepted partial, fixture evidence; runner contract 43; implementation `ef1eec1b`, CI run 53293536225)](evidence/WP04/records-12.md)
- [Evidence by topic](evidence/WP05-orchestrator-slices.md)
