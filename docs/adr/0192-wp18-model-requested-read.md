# 0192 — A model-requested bound read is dispatched as a normal linked task

- Status: accepted
- Date: 2026-12-28
- Work package: WP18 (beta H2)

## Context

Beta H2 lets a chat reply request one read, `read_test_report`. Denial, emergency stop, exhausted budget or a stale approval must yield zero effects. The policy, approval, lease, journal and receipt checks for that read live in the task runner. `serve` configures no impact budget and the quota is not re-checked before the run, so an exhausted budget is refused at task creation only (quota stage).

## Decision

An accepted call creates an ordinary goal task linked to the conversation, in the same transaction that completes the reply turn. The service loop runs it like any other task. The task id is derived from the conversation and turn, the goal is written by the service, and the model supplies nothing but the choice to call.

## Alternatives

- Read the report in the reply thread: a second dispatch path that would have to repeat approval, budget, lease and journal handling.
- Store a proposal for the owner to start: that is `propose_task` and no direct read.
- Create the task after the turn is committed: a stop or cancel between the two writes could leave a task behind.

## Consequences

- No schema or API change: the existing link row and task entry show the task.
- The read costs the task's own provider turns, and happens only if the model of the task run asks for the tool; a task without a verified citation fails.
- Without `serve --ask-read` the routine read is approved automatically, so a model call reads the bound report with no owner action. `--ask-read` restores the decision.
- No tool result returns to the requesting reply; a later reply sees the confirmed result through the history block ([ADR 0191](0191-wp18-results-in-history.md)).
