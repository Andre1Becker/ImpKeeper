# WP04 — Runtime and tools

- Status: Complete (fixture scope). Open remainder: Real toolchain execution beyond fixtures; WP05 integration for dispatch paths other than the runner and service loop, including steering invalidation checks (runner path ADR 0140/0141, task-bound extension, MCP and shell calls ADR 0198, both fixture-backed; the three task-bound gate methods have a headless CLI production caller, [records-05](evidence/WP04/records-05.md), while no runner tool loop, product API or UI caller uses them yet); live smoke evidence. The full status history and per-slice evidence are in the [slice evidence](evidence/WP04/evidence-01.md#status-history).
- Dependencies: WP01 [foundation contracts](../contracts/foundation-contracts.md), WP02 [security contracts](../contracts/security-contracts.md), WP03 [provider contracts](../contracts/provider-contracts.md) (all complete)
- Reviewer: owner for scope and close-out; independent review of the tool dispatch and data-flow boundary before close-out

## Package files

- [Objective, scope and budget](details/WP04-scope.md)
- [Acceptance tests](details/WP04-checks.md)
- [Slice history; Result](evidence/WP04/records-01.md)
- [Task-bound tool dispatch (beta B3, partial)](evidence/WP04/records-02.md)
- [Pinned extension isolation and bounded MCP output (beta D3, accepted with fixture evidence)](evidence/WP09/records-04.md)
- [Slice — U2 bounded redacted file-change diffs in the service (beta U2; partial accepted with fixture/loopback evidence, live-view replay open)](evidence/WP04/records-03.md)
- [Slice — U2 continued: file-change task event and bounded live-view diff replay (beta U2; partial accepted with fixture/loopback evidence, metadata-only event plus on-demand diff preview; event truncation flag, automatic preview, reverted-change preview, e2e coverage and live evidence open)](evidence/WP04/records-04.md)
- [Task-bound tool dispatch production caller (beta B3 continued; contract 57)](evidence/WP04/records-05.md)
- [Steering invalidation and impact budget on remaining task-scoped dispatch paths (beta B3 continued; contract 58)](evidence/WP04/records-06.md)
- [Worker resource limits on the remaining paths and mid-run lease expiry (beta B3 remainder; contract 59)](evidence/WP04/records-07.md)
- [Isolated real host toolchain path (beta B3 remainder, accepted partial with fixture evidence; shell contract 3)](evidence/WP04/records-08.md)
- [Real external stdio MCP server path (beta B3 remainder, accepted partial with fixture evidence; orchestrator contract 60)](evidence/WP04/records-09.md)
- [Resident-memory accounting and the OS kill bound (beta B3 remainder, accepted partial with fixture evidence; orchestrator contract 61)](evidence/WP04/records-10.md)
- [Task scope and dispatch gate for browser, dry-run and unbound callers (beta B3 remainder, accepted partial with fixture evidence; orchestrator contract 62)](evidence/WP04/records-11.md)
- [FT-01 bounded runtime repository read tool loop for the runner (accepted partial with fixture/loopback evidence; runner contract 41; implementation `7851717e`, CI run 53265516557)](evidence/WP05/records-06.md)
- [FT-01b multi-read runtime tool loop, bounded ranges and loop budget (accepted partial with fixture/loopback evidence; runner contract 42; implementation `a53ee9f5`, CI run 53277478123)](evidence/WP05/records-07.md)
- [FT-04a isolated Git worktree, reversible multi-file patch and bounded Git diff (accepted partial with fixture/loopback evidence; runner contract 43; implementation `ef1eec1b`, CI run 53293536225)](evidence/WP04/records-12.md)
- [FT-04b offline multi-file Cargo build/test in the sandbox (accepted partial with fixture/loopback evidence; shell contract 5, runner contract 44; implementation `5f535bc3`, CI run 53310299047)](evidence/WP04/records-13.md)
- [Evidence by topic](evidence/WP04-runtime-tools-slices.md)
