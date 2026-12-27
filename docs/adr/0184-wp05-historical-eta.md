# ADR 0184 — Historical ETA from completed work

- Status: accepted (standing owner approval)
- Decision scope: WP05, Round 18 Q252; ETA contract 2, orchestrator contract 48; SQLite schema 41 unchanged

## Context

ETA contract 1 reserved the `historical` source. Q252 asks for a statistical estimate from the active work time of verified completed attempts, grouped by project and comparable work type, with at least five samples. The recorded status events already carry that time.

## Decision

- **Source order.** A configured task bound, or a bound on an open delegation slot, keeps priority, also when the result is `unknown`. Only a task without any such bound gets a historical value, and only at task scope.
- **Sample.** One per task in status `completed`, reached from an active status by the `completed` finish. Duration is the time in `planning`, `running` and `verifying` of the completing attempt segment; `retry_scheduled` and `restart_scheduled` start a new segment. A segment that was paused, stopped or handed over gives no sample. Waits and queued gaps add nothing.
- **Unreliable timelines** give no sample: missing `task_created` (for example pruned), a broken status chain, a timestamp before its predecessor, a reclaimed stale lease or a reconciliation.
- **Group.** Always one project. A task with a workflow run compares with completed tasks of the same workflow template (`extension_id`, across versions); any other task compares with all completed tasks of its project.
- **Bound.** The 50 most recently completed tasks of the group (by task `updated_at`) are examined; unusable ones are not replaced. At least five must yield a sample.
- **Statistic.** Median, with the lower and upper quartile as `earliest_at` and `latest_at`, all by nearest rank, so every number is an observed duration. `sample_size` is the number of usable samples.
- **Elapsed time.** The current task's active time of its latest segment is subtracted. When it reaches the median the value is `unknown`, never zero. A current task with an unreliable timeline is `unknown`. Quartiles already passed are clamped to `computed_at`.
- **Triggers** are unchanged; there is no timer. Events stay limited to source or rounded-value changes.

No migration: samples are derived at recomputation from existing events and workflow runs.

## Consequences

- Pruning task events (ADR 0163 retention path) removes samples; the value falls back to `unknown`.
- A change of only the window or sample size stores a new row without an event, so the UI shows the values of the last event.
- A past estimate stays stored until the next trigger.
- Recomputing an unbounded task reads up to 50 task timelines inside the lifecycle transaction. Not measured.
- Attempt and slot history, the Goal ETA (Q253) and the activity-office inspector stay open. Evidence is fixture-only.
