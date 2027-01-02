# Self-hosting fast track

Owner decision: prioritize one real Linux coding task over unrelated beta expansion. This changes sequencing, not release gates. The [beta index](beta-release-ready.md) owns the next action. Resume deferred B3 work after the track; pull in mandatory safety prerequisites immediately. No runtime configuration changed by this plan.

## FT-00 audit brief (complete)

Result: [audit](self-hosting-audit.md). Kept as the audit contract; continue with the [delivery sequence](#delivery-sequence-after-audit).

New session: owner selects DeepSeek flash 4 in the host. This is not a product model ID or proof of ImpKeeper connectivity. Follow [project rules](../../AGENTS.md), [roadmap](../roadmap.md) and [delivery gates](../work-plan.md#delivery-sequence). Check branch, HEAD and outstanding edits; preserve unrelated files. Use graphify before source search, including in reviewer prompts. Do not repeat this planning pass.

**Objective:** identify the shortest safe path from a real chat request to a tested repository diff that survives a provider limit. Audit only; stop before FT-01.

- Trace `serve` chat and headless runner separately: route selection, model response, tool dispatch, scoped read/write, command result returned to model, next turn, checkpoint, quota handover, restart. Find the first disconnected production edge on each path. Distinguish CLI-only features from integrated callers.
- Start with [chat](beta-chat-setup.md), [dispatch](beta-dispatch.md) B3/C1/C3–C5, [provider checks](provider.md), [WP03](../packages/WP03-provider-adapters.md) and [WP06](../packages/WP06-quota-failover.md). Follow only relevant WP04/WP05/WP18 evidence. Check actual route support, tool capability, consent and quota classification for each provider below.
- Budget: one session, one focused offline test per path at most, one independent read-only review. Local Git, graphify, source inspection and locked offline Cargo tests with disposable state only. No credentials, account changes, live provider requests, spending or production edits. Report blockers rather than widening scope.
- Write `docs/work-plan/self-hosting-audit.md` and update the beta next action only. Record audited SHA, caller symbols and paths, evidence per edge (live / fixture / source only / missing), commands and outcomes, safety blockers and the smallest next slice with allowed files, budget and acceptance test. Check links and index size. Follow project delivery rules; do not claim remote CI without a run. Stop and hand off.

## Routing acceptance

**DeepSeek → Claude (Anthropic) → Codex (OpenAI) → Mistral**. Default order for this project, not authority to use an account. This is a deliberate project exception to the subscription-first preference in [Round 3](../round-3-decisions.md) Q26; other projects keep Q26. Prefer the approved DeepSeek API route; use permitted subscription routes for Claude and Codex. Validate Mistral route and billing separately. Never silently substitute paid APIs. Require explicit budget for paid use and separate paid fallback consent. Respect pins, project disclosure limits, model capabilities, current grants, stop and revocation on every dispatch.

On confirmed session exhaustion, persist task, plan, pending work, diff references, tool receipts, test results and remaining budget. Automatically continue at the next eligible route without user re-prompting. Keep authorization local. Reconcile uncertain effects before proceeding; never replay a confirmed write or command. Distinguish transient throttling, authentication failure and context overflow from quota exhaustion. If all eligible routes are exhausted, release the lease and wait. Recheck eligibility at a known reset or explicit resume; unknown reset is not availability. Policy denial is not a quota timer.

## Delivery sequence after audit

Work in table order, not numeric order. IDs are stable. FT-01 delivers one read and one continuation turn, so FT-01b comes before any edit or extra provider route. If the beta index still names FT-02 as the next action after FT-01 merges, change it to FT-01b. Work already started on FT-02 may finish its current slice.

| Slice | Needs | Minimum proof |
|---|---|---|
| FT-01 | FT-00 | A scoped tool result drives another model turn; denial stops effects. |
| FT-01b | FT-01 | Several reads in one attempt under a fixed turn cap and a token/cost budget. Exhaustion refuses before any read or dispatch. Each call has a stable durable ID that survives restart and handover; two calls to the same tool do not collide and a replay adds no effect. Define handling of parallel calls, source files over 4 KiB (bounded ranges), goal and model-text limits, and source text that redaction would change. Never bypass redaction. |
| FT-04a | FT-01b | Allocate an isolated Git worktree. The model applies a reversible multi-file patch through the gated file-change path; existing edits stay untouched and the Git diff is inspectable. |
| FT-04b | FT-04a | Offline multi-file Cargo build/test in the sandbox. Bounded diagnostics are large enough for the model to correct a failing build. Set compile limits, writable target directory and read-only dependency cache. The sandbox denies sockets: name the tests that can run, and never lift the denial to make loopback tests pass. |
| FT-07a | FT-04b | First self-hosting milestone: one small open ImpKeeper task on DeepSeek only, started headless, with tests, diff and manual review. Owner-run with an explicit budget. |
| FT-03 | FT-04b | Inject successive limits after a confirmed edit, including more than one handover per task and a limit on the first turn. Use the compatible routes, DeepSeek → Mistral plus fixture routes. Assert exact dispatch order, preserved context, one edit, no denied paid calls and durable all-exhausted wait. |
| FT-05 | FT-03 | Restart while waiting, resume after reset, test revoked authority and ambiguous effects. |
| FT-02a | FT-03 | Claude completes a tool task through the same runner: replayed tool history, route selection, opt-in consent and quota classification. Keep the experimental label ([ADR 0009](../adr/0009-experimental-harness-oauth.md)). |
| FT-02b | FT-03 | The same proof for Codex. After both, rerun the FT-03 fixture in the full four-route order. |
| FT-06 | FT-05 | A chat request starts the coding task; the chat shows progress, provider changes, wait reason, diff, stop and resume. |
| FT-07b | FT-02a FT-02b FT-06 | Complete a real open ImpKeeper task from chat with tests and review. Record separately owner-run live tool evidence per route. Live limit handover is recorded when it occurs naturally; until then it stays open and does not block FT-08. Never burn quota to force a limit. |
| FT-08 | FT-07a | Independently review and manually promote a tested build. Keep the stable executable and its database separate from development state. Back up before migration and prove rollback of both binary and database. |

A blocked experimental subscription route (FT-02a/b) is recorded as unavailable and does not block FT-06 or FT-08; FT-07b then covers the available routes and the four-route acceptance stays open. Until FT-08, never let a development build open the stable database.

Use separate small sessions. Parallelize only disjoint worktrees after agreeing interfaces; serialize shared indexes and versions. FT-02a/b and FT-03 share the runner and run serially. Reuse accepted evidence. Simulated limits prove mechanics, not live failover. No automatic updates or beta exit implied.
