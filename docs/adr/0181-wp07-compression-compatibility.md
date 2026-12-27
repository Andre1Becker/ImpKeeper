# ADR 0181 — Suppress compression per model and action after a typed incompatibility report

- Status: accepted (standing owner approval); the choices below are recommended defaults the owner may override
- Decision scope: WP07, context-engine contract 7, orchestrator contract 45, SQLite schema 40

## Context

[Round 26](../round-26-decisions.md) Q312/Q313 require that a model report of an unusable compressed result is recorded as a signal, distinct from task failure, and that later executions of that action for that model apply no compression. It leaves the report form, scope, clearing and display open.

## Decision

- **Report:** a typed call naming project, task, model and action. No free text is parsed or stored.
- **Scope:** persisted per project, model and action, across tasks. It covers deterministic output filtering and semantic compression, input and output alike. Another model or action is unaffected; the model token is compared exactly.
- **Bounds:** at most 8 signal records per task, counting cleared ones, and at most 64 active signals per project. A repeated report of an active signal changes nothing.
- **Clearing:** only by an explicit owner call that records the actor. No expiry and no automatic clearing. Cleared records are kept.
- **Effect:** the deterministic path returns the content unchanged; the semantic path answers `suppressed` without counting a request or rotating. Content above the byte bound is reported as not fitting, so the host takes the Q76 path (rotate, change model, restructure or ask). It is never compressed instead.
- **Authority:** a signal is evidence only. It changes no grant, approval, budget, task status, local-only or protected-context rule.
- **Display:** the context inspector lists the project's active signals. Telemetry is carried forward.

## Consequences

- A false report costs tokens until the owner clears it; the bounds limit how many a task can create.
- The host declares the model and action tokens and that the caller of the clear operation is the owner; the library cannot prove either.
- No production execution path compresses content today, and none produces reports. The gate sits on the only library entry points; a future runner path must use them.

## Alternatives rejected

- Parsing model text for the signal: manipulable by tool output.
- Per-task or per-route scope: the incompatibility would be rediscovered on every task.
- Expiry or clearing after a successful uncompressed run: success without compression says nothing about compressed content.
