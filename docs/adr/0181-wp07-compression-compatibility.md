# ADR 0181 — Suppress compression per model and action after a typed incompatibility report

- Status: accepted (standing owner approval); the choices below are recommended defaults the owner may override
- Decision scope: WP07, context-engine contract 7, orchestrator contract 45, SQLite schema 40

## Context

[Round 26](../round-26-decisions.md) Q312/Q313 require that a model report of an unusable compressed result is recorded as a signal, distinct from task failure, and that later executions of that action for that model apply no compression. It leaves the report form, scope, clearing and display open.

## Decision

- **Report:** a typed call naming project, task, model and action. No free text is parsed or stored.
- **Scope:** persisted per project, model and action, across tasks. It covers deterministic output filtering and semantic compression, input and output alike. Another model or action is unaffected; the model and action tokens are compared exactly and are limited to `[A-Za-z0-9_.:-]`, so a model token with `/` (for example `vendor/model`) is rejected and the host must map it to a stable token.
- **Bounds:** at most 8 active signals per task and 64 per project. Cleared records do not count, so a cleared pair can be reported again. A repeated report of an active signal changes nothing.
- **Saturation fails closed:** a report over a bound commits a saturation marker and then returns `context_compression_signal_limit`. The marker suppresses all compression for that task (task bound) or project (project bound), is listed by the inspector and is cleared only by an explicit owner call. Refusing without a marker would compress a pair already reported as incompatible.
- **Clearing:** only by an explicit owner call that records the actor. No expiry and no automatic clearing. Cleared records are kept.
- **Effect:** the deterministic path returns the content unchanged; the semantic path answers `suppressed` without counting a request or rotating. Content above the byte bound is reported as not fitting, so the host takes the Q76 path (rotate, change model, restructure or ask). It is never compressed instead.
- **Authority:** a signal is evidence only. It changes no grant, approval, budget, task status, local-only or protected-context rule.
- **Display:** the context inspector lists the project's active signals and the markers that apply to the inspected task. Telemetry is carried forward.

## Consequences

- A false report costs tokens until the owner clears it. Saturation widens that cost to a whole task or project until the owner clears the marker.
- A task marker does not cover other tasks: the refused pair stays compressible there until reported from them.
- Signal records grow only with owner clears, since each new record beyond a bound needs one.
- The host declares the model and action tokens and that the caller of the clear operation is the owner; the library cannot prove either.
- No production execution path compresses content today, and none produces reports. The gate sits on the only library entry points; a future runner path must use them.

## Alternatives rejected

- Parsing model text for the signal: manipulable by tool output.
- Per-task or per-route scope: the incompatibility would be rediscovered on every task.
- Expiry or clearing after a successful uncompressed run: success without compression says nothing about compressed content.
