# Round 5 — Orchestration, persistence and recovery

The owner accepted all Round 5 recommendations together. These are requirements for the runtime, not authorization to start tasks, schedules or monitoring. See [ADR 0004](adr/0004-task-recovery.md) and the [work plan](work-plan.md).

| Question | Source | Decision |
|---|---|---|
| Q55 | Accepted recommendation | Tasks belong to projects and survive conversation archival, replacement sessions, workers, models, providers, disconnects and restarts. A conversation is not an execution lease. |
| Q56 | Accepted recommendation | Support project → goal → milestone → task → subtask → step. Omit unnecessary levels for small requests. |
| Q57 | Accepted recommendation | Persist validated, transactional, auditable transitions with explicit wait reasons and resume policies. See lifecycle below. |
| Q58 | Accepted recommendation | Use an acyclic dependency graph with required and optional edges, conditions, result-based branches, fan-out and joins. Reject cycles. Propagate failure and cancellation according to edge semantics. |
| Q59 | Accepted recommendation | Scale planning from direct execution to checklists, graphs and milestones based on risk, complexity, scope, duration, context, dependencies, tools, resources and verification. Revise on new evidence. System 1 classification may assist. |
| Q60 | Accepted recommendation | Rust handles scheduling, dependencies, limits, authorization, persistence, retry, availability, workers and timeouts. Invoke models for substantive classification, planning or judgment, not idle heartbeats. |
| Q61 | Accepted recommendation | Use reusable specialist templates, not permanently running agents. Specify objective, scope, inputs, output, model and tool policy, token, cost and time budgets, dependencies, acceptance and evidence for each assignment. |
| Q62 | Accepted recommendation | Delegate only for expected quality, time or context benefits. Start with four concurrent children per parent, depth two and two concurrent expensive reasoning agents. Restrict recursion; never allow unlimited spawning. Lower limits for hardware, quota and budget. |
| Q63 | Accepted recommendation | Pass only relevant goals, instructions, references, decisions, tools, constraints and acceptance criteria. Return structured results and evidence references, not full transcripts or secrets. |
| Q64 | Accepted recommendation | Isolate conflicting writers in Git worktrees or equivalent non-Git workspaces. Track ownership, intended scope, base revision, changes, artifacts, dependencies, conflicts, verification and merge readiness. Authorized readers may share. |
| Q65 | Accepted recommendation | Treat subagent reports as claims. Prefer the least expensive reliable evidence: artifacts, assertions, tests, integration checks, independent semantic review or human acceptance. Independently review critical work. |
| Q66 | Accepted recommendation | Checkpoint at task creation, significant step or child completion, before and after significant effects, before rotation, failover, waits, pause and controlled shutdown, plus configurable intervals for long operations. |
| Q67 | Accepted recommendation | Journal external actions durably. Use idempotency and authoritative read-back when available. Resolve uncertain outcomes before replay; never promise universal exactly-once execution. |
| Q68 | Accepted recommendation | Recover eligible work after restart. Validate storage and migrations, reclaim expired leases, check checkpoints and effects, reconstruct dependencies and revalidate current authority, deadlines, budget, credentials and provider availability. Report resumed and blocked tasks. |
| Q69 | Accepted recommendation | Distinguish pause, resume, stop, cancel, steer, retry, restart and global emergency stop. Version steering, invalidate only affected work and approvals, update children and preserve unaffected evidence. |
| Q70 | Accepted recommendation | Support explicit one-time, recurring, interval, filesystem, Git, authenticated webhook, MQTT, completion, capacity, resource and manual triggers. Handle time zones, daylight saving, missed runs, deduplication, concurrency, retries, deadlines, windows, budgets, permissions, history and dry runs. No implicit activation or required LLM call. |
| Q71 | Accepted recommendation | Persist goals with success criteria, non-goals, budgets, deadlines, permissions, escalation, progress requirements and stop conditions. Replan within scope; do not invent follow-up work. |
| Q72 | Accepted recommendation | Detect repeated calls, errors, rewrites, oscillation, unchanged reads, excess compression, unproductive spending, repeated delegation and narration without action. Change strategy after two identical failures by default. Reassess, escalate or seek review, then pause with evidence. Distinguish slow healthy jobs. |
| Q73 | Accepted recommendation | Require evidence for each nontrivial completion criterion. Report objective, work, files, artifacts, verification, limitations, unresolved issues, usage, actual versus estimated cost, provider, model, duration and useful next steps. Model output ending is not success. |
| Q74 | Accepted recommendation | Persist emergency stop across service and machine restarts. Block recovery, triggers and model calls, invalidate temporary grants and show interrupted work and uncertain effects. Explicit owner release permits selective recovery only, never automatic mass resumption. |

## Lifecycle and controls

Track `draft`, `queued`, `planning`, `running`, `waiting`, `retrying`, `verifying`, `paused`, `reconciling`, `completed`, `failed` and `cancelled`. For `waiting`, persist the reason (input, approval, credential, quota, budget, dependency or resource), resume policy and optional next eligible time. Preserve descriptive labels such as `waitingForQuota` and `waitingForApproval` at the user boundary. A timer triggers revalidation, not permission.

Pause checkpoints at a safe point. Stop interrupts active execution and retains recoverable progress without automatic continuation. Resume validates retained state. Cancel ends the task and prevents automatic continuation. Retry creates a new attempt using retained evidence; restart creates a fresh attempt under explicit settings. A new attempt never erases prior effects. Emergency stop is independent of task state and takes precedence over all resume policies.

## Recovery evidence

A versioned checkpoint records the goal, progress, remaining work, decisions, dependencies, artifact references and integrity, verification, usage, pending approvals, external effects and next step. Exclude credentials and private model reasoning. References to old grants are not authority.

Journal outcomes include `prepared`, `dispatched`, `confirmed`, `rejected`, `uncertain`, `reconciled` and `compensated`. Persist intent before dispatch. If a crash leaves dispatch or success ambiguous, reconcile first. If the effect exists, record it; if absent, reassess safe retry; if unknown, request an owner decision. Compensation requires separate authorization. Never restart paused, stopped, cancelled or otherwise ineligible work merely because a lease expired. A revoked grant, expired approval, missing credential, exceeded deadline or exhausted budget blocks automatic continuation.
