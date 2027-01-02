# ADR 0231 — FT-01 bounded runner tool-turn loop with one repository-confined read tool

## Status

Accepted partial 2027-01-02 under the standing owner approval for the self-hosting fast track (FT-01, batch 24 slice 1 of 6), fixture/loopback evidence only: implementation `7851717e`, implementation CI run 53265516557 green on all four jobs (commit-policy, checks, ui, desktop); first review `approve with fixes` (four findings), all fixed in `7851717e`, focused re-review approved with all four closed. Evidence: WP05 [records-06](../packages/evidence/WP05/records-06.md).

## Context

The FT-00 audit ([self-hosting-audit](../work-plan/self-hosting-audit.md)) found the headless runner's first disconnected edge: the model loop offers only the fixed `read_test_report` tool, so no scoped repository result can drive another model turn. The effect journal is marked `dispatched` before the job runs (blocker 9), so a repository read tool needs its confinement check before the dispatch gate; `finish_continuation` also passed a literal `confirmed = true` to `finish_waiting` (blocker 10).

## Decision

- The fresh runner exchange offers `read_test_report` (unchanged, first) beside one additive tool `read_repository_file` with `{"path": string}` inside the same bounded runtime loop (`run_tool_turn_loop`); `run_report` (no repository hook) keeps its signature, tool list, event order and behavior.
- `read_repository_file` is an in-process runtime read bounded to the canonical project root the runner already knows: fixed relative path grammar (no absolute path, `.`, `..`, backslash or control bytes; at most 160 characters), canonical containment after symlink resolution, regular file only, metadata size at most `MAX_REPOSITORY_READ_BYTES = 4096`. The path, containment and metadata check runs immediately before the dispatch gate, so a refusal returns a fixed label (`read_path_invalid`, `read_path_outside_root`, `read_file_missing`, `read_file_unavailable`, `read_not_a_file`, `read_file_too_large`) with no journal row and no bytes read.
- The loop allows at most one tool dispatch and at most one continuation provider turn. The assistant tool call and its matching `tool_call_id` `Role::Tool` result (`{"path","content"}`, bounded) are replayed with no tools and plain-text output; a further tool call refuses fixed `tool_turn_limit` before any path check or dispatch. The binary/NUL content refusal (`read_file_binary`) is detected after the gate and ends as a fixed refusal with the effect unconfirmed (`reconciling`) and no content returned.
- The attempt keeps the single journal key/payload `{project}:{task}:attempt{n}:read_test_report` and `{"project","report"}`; the repository receipt is `{"repository_read": {"path","content"}}`, with step-2/step-3 progress `repository_read`/`path_confined`, verification `path_confined` and external effect `read_repository_file`. A confirmed or reconciled receipt resolves to `ContinueRepository`, which replays the retained read with fixed tool-call id `synread01` and performs no new dispatch or read, so a restart does not repeat a confirmed dispatch.
- The fresh attempt keeps its existing one-time read approval scope and `read_test_report` impact admission; the runtime still evaluates policy with the actual tool operation and runs approval, credential and dispatch gates in the existing order. A real `confirmed` state read from the durable journal is passed to `finish_continuation`/`finish_waiting` (blocker 10).
- The owning [runner contract](../contracts/runner-contracts.md) moves from 40 to 41 with one changelog row; the [runtime contract](../contracts/runtime-contracts.md) gains a current-state paragraph (no version constant exists). `ORCHESTRATOR_CONTRACT_VERSION` stays 62; no schema, event type, route, crate or dependency change.

## Alternatives

- A sandboxed process worker for the repository read: stronger kernel confinement but would delay the path check until after the dispatch gate or need a pre-dispatch worker; the in-process bounded read keeps the pre-gate check and uses the existing project-root canonicalization, with kernel sandboxing left to the later worktree/edit/build slices (FT-04a/FT-04b).
- Reusing the report worker: it reads only the bound report and verifies a citation; it cannot serve arbitrary confined repository reads.
- A multi-tool turn loop with several dispatches: would need per-dispatch journal keys and budget plumbing; kept open for FT-01b and FT-04a/FT-04b.

## Consequences and limits

Fixture/loopback evidence only. The read is one regular UTF-8 file at most 4096 bytes inside the project root; symlinks inside the root are followed, hard-link provenance is not checked, binary content is refused only after the gate (effect unconfirmed, no content returned), and no file edit, command, worktree or Git diff is added. Per-tool approval scope, per-tool impact declaration, budget-overrun plumbing, multi-provider routes and failover generalization remain open (FT-01b onward).
