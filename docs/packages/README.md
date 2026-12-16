# Work package briefs

Create `WPxx-<slug>.md` here when a package starts and keep it updated at completion. This page is the template; [WP00](WP00-discovery.md) is complete, [WP01](WP01-foundation.md) is in progress with local acceptance checks and the first remote CI run passed, awaiting owner review, and [WP02](WP02-security-vault.md) is planned with its brief awaiting owner acceptance of scope and budget.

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

## Result
Changes, tests actually run, measurements, unresolved risks and next steps. Separate fixtures from live evidence and estimates from measurements.
```
