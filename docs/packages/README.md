# Work package briefs

Per-package briefs with scope, acceptance tests and the current slice. Create `WPxx-<slug>.md` here when a package starts and keep it updated at completion. Accepted slice proposals and per-slice results live in [`evidence/`](evidence/) (see the brief size rule below). Current package state and open work are tracked in the [roadmap](../roadmap.md); removed index narrative is in the [package index history archive](../archive/packages-index-history.md); acceptance checks are in the [work plan](../work-plan.md).

[All packages and states](../roadmap.md#package-status) · [Earlier summaries](../archive/package-index-snapshot-178cccd.md)

## Template

```markdown
# WPxx — <title>

- Status: planned | in progress | blocked | complete
- Dependencies: WPxx, ...
- Reviewer: <name or role>

## Objective and non-goals
What this package must achieve and what it deliberately excludes.

## Scope
Allowed files, directories and tools. Public contracts that must be agreed before parallel work.

## Acceptance tests
Observable checks mapped to the work plan and the relevant decision rounds.

## Budget
Time, token or cost limits agreed before execution.

## Slice history
Link to the package evidence index.

## Result
Link to the relevant result or open findings.
```

### Brief size rule

Keep status, dependencies, reviewer and navigation in the brief (target 4 KiB). Link scope, checks and budget by topic. Keep the active slice visible. Move completed proposals and results together into `evidence/`, preserving headings and updating links. Split at section boundaries before 24 KiB; never split a test or code block. Index by topic, not CI run. Record changes, actual tests, measurements, risks and next steps once; distinguish fixtures, live evidence and estimates.

Prepared working briefs for slices that are not yet proposed live in [batch 2 slices 3–5 planned briefs](../planned-slices/batch-2-slices-3-5.md); they are not accepted proposals or commitments until their own proposal commits land.
