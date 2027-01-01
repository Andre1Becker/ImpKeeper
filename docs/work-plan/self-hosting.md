# Self-hosting fast track

Owner decision: prioritize one real Linux coding task over unrelated beta expansion. This changes sequencing, not release gates. The [beta index](beta-release-ready.md) owns the next action. Resume deferred B3 work after the track; pull in mandatory safety prerequisites immediately. No runtime configuration changed by this plan.

## Start here: FT-00 only

New session: owner selects DeepSeek flash 4 in the host. This is not a product model ID or proof of ImpKeeper connectivity. Follow [project rules](../../AGENTS.md), [roadmap](../roadmap.md) and [delivery gates](../work-plan.md#delivery-sequence). Check branch, HEAD and outstanding edits; preserve unrelated files. Use graphify before source search, including in reviewer prompts. Do not repeat this planning pass.

**Objective:** identify the shortest safe path from a real chat request to a tested repository diff that survives a provider limit. Audit only; stop before FT-01.

- Trace `serve` chat and headless runner separately: route selection, model response, tool dispatch, scoped read/write, command result returned to model, next turn, checkpoint, quota handover, restart. Find the first disconnected production edge on each path. Distinguish CLI-only features from integrated callers.
- Start with [chat](beta-chat-setup.md), [dispatch](beta-dispatch.md) B3/C1/C3–C5, [provider checks](provider.md), [WP03](../packages/WP03-provider-adapters.md) and [WP06](../packages/WP06-quota-failover.md). Follow only relevant WP04/WP05/WP18 evidence. Check actual route support, tool capability, consent and quota classification for each provider below.
- Budget: one session, one focused offline test per path at most, one independent read-only review. Local Git, graphify, source inspection and locked offline Cargo tests with disposable state only. No credentials, account changes, live provider requests, spending or production edits. Report blockers rather than widening scope.
- Write `docs/work-plan/self-hosting-audit.md` and update the beta next action only. Record audited SHA, caller symbols and paths, evidence per edge (live / fixture / source only / missing), commands and outcomes, safety blockers and the smallest next slice with allowed files, budget and acceptance test. Check links and index size. Follow project delivery rules; do not claim remote CI without a run. Stop and hand off.

## Routing acceptance

**DeepSeek → Claude (Anthropic) → Codex (OpenAI) → Mistral**. Default order for this project, not authority to use an account. Prefer the approved DeepSeek API route; use permitted subscription routes for Claude and Codex. Validate Mistral route and billing separately. Never silently substitute paid APIs. Require explicit budget for paid use and separate paid fallback consent. Respect pins, project disclosure limits, model capabilities, current grants, stop and revocation on every dispatch.

On confirmed session exhaustion, persist task, plan, pending work, diff references, tool receipts, test results and remaining budget. Automatically continue at the next eligible route without user re-prompting. Keep authorization local. Reconcile uncertain effects before proceeding; never replay a confirmed write or command. Distinguish transient throttling, authentication failure and context overflow from quota exhaustion. If all eligible routes are exhausted, release the lease and wait. Recheck eligibility at a known reset or explicit resume; unknown reset is not availability. Policy denial is not a quota timer.

## Delivery sequence after audit

| Slice | Minimum proof |
|---|---|
| FT-01 | A scoped tool result drives another model turn; denial stops effects. |
| FT-02 | Each of the four routes completes a tool task through the same runner. |
| FT-03 | Inject successive limits after a confirmed edit. Assert exact dispatch order, preserved context, one edit, no denied paid calls and durable all-exhausted wait. |
| FT-04 | Isolated worktree, reversible patch, offline multi-file Cargo build/test, correction and inspectable Git diff; protect existing edits. |
| FT-05 | Restart while waiting, resume after reset, test revoked authority and ambiguous effects. |
| FT-06 | Existing chat shows progress, provider changes, wait reason, diff, stop and resume. |
| FT-07 | Complete a real open ImpKeeper task with tests and review. Record separately owner-run live tool evidence per route and real limit handover; never burn quota to force a limit. |
| FT-08 | Independently review and manually promote a tested build with rollback; keep stable executable separate. |

Use separate small sessions. Parallelize only disjoint worktrees after agreeing interfaces; serialize shared indexes and versions. Reuse accepted evidence. Simulated limits prove mechanics, not live failover. No automatic updates or beta exit implied.
