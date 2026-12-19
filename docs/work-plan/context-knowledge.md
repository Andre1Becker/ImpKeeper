# Context and knowledge acceptance checks

Part of the [SynapBench work plan](../work-plan.md).

Use the [Round 6 policy and benchmark matrix](../round-6-decisions.md), [Round 12](../round-12-decisions.md) and [Round 19](../round-19-decisions.md) for provider-neutral context storage. Gate D stays open. The following are planned tests, not measured savings.

- WP00/WP07: Evaluate reuse and licenses for filters and compression. Feed unknown formats, a late failure after repetitive successes and a warning inside a long log. Preserve exact diagnostic evidence and recover the redacted source range without rerunning the command. Report expired references honestly.
- WP05/WP06/WP07: Trigger a fourth semantic compression request after three passes. Verify rotation, not another compression. Preserve task identity, pending approvals, failed checks and uncertain effects. Revoke a grant between sessions and verify that the handover cannot restore it. Test a replacement model too small for protected context.
- WP07/WP08: With a local-only project, verify no external compression, embedding or ranking requests. Test stale cache invalidation after changed instructions. Confirm a repeated project preference remains scoped unless explicitly promoted.
- WP03/WP06/WP07 (Round 12): Persist context for a task, switch to a different authorized provider and model mid-task, and continue from the stored provider-neutral context with no dependence on provider session IDs, caches or reasoning handles. Verify a missing provider cache still permits continuation and that lossy provider-specific content is recorded, not fabricated.
- WP08: Change branches and worktrees, rename and delete sources, then rebuild the index. Check exact symbols, current citations, exclusions and negative cross-project probes with semantic search disabled and enabled.
- WP10/WP13: Compare the inspector with redacted request evidence, including cache and rotation events. Distinguish estimated tokens from provider reports. Verify hidden data stays out of UI and exports.
- WP07/WP08/WP11: Run the five configurations against matching fixtures as features become available. Start with deterministic and compression baselines in WP07; finish retrieval and adaptive comparisons later. Report total resources per validated success and quality regressions. Reject savings claims based solely on token reduction.
