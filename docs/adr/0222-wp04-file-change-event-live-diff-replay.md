# ADR 0222 — File-change replay uses a metadata-only task event and an on-demand redacted diff fetch

- Status: accepted partial (standing owner approval; fixture/loopback evidence; implementation `459aad42`, merge `5d1dc8b1`, CI run 53108670083; beta U2 stays partial)
- Decision scope: WP04/WP13/WP12 beta U2 continuation; orchestrator contract 55, interface contract 71; product API contract 35 and schema 51 unchanged

## Context

The contract-29 diff route ([ADR 0212](0212-wp04-bounded-file-change-diff-route.md)) already produces the bounded redacted diff of an applied file change on demand, but `apply_file_change` emits no task event, so the live view has no discovery path and cannot replay the diff. The stored-event stream replays task events verbatim with a signed cursor; the live view groups a fixed event vocabulary and loads `results/{seq}` on demand for `effect_confirmed`.

Carrying diff lines or file content in a task event would put file content into the append-only event table, the FTS5 mirror and the stream, contradicting the redaction boundary of ADR 0212 and ADR 0182. Leaving preview entirely to an external client keeps the U2 row unmet: the live view has no file-change entry.

## Decision

- Core `EventType` gains `file_change_applied` (`file_change_applied` in `as_str`/`FromStr`), a project task-stream event. Its payload has exactly the four metadata keys `change_id`, `rel_path`, `kind` (`create`, `replace` or `delete`) and `state` (`applied`): never diff lines, file content, digests or secrets.
- `Orchestrator::apply_file_change` records one `file_change_applied` event in the same immediate SQLite transaction as the `Intent` to `Applied` transition of the `task_file_changes` row. A redactor that would change the payload fails closed with `file_change_secret` and rolls the transaction back; the payload values were already validated against the same redactor before the intent. A policy-denied, path-denied, precondition or unwritten (reverted) apply, a repeated apply of an applied change and a revert transition emit no event.
- The stored-event stream and its envelope, keys, cursor and replay rules are unchanged; the new event replays once through the existing signed-cursor replay.
- The live view adds the event type to its typed binding with a fixed label, turns only an exact-payload `applied` event into a `file_change` entry (anything else stays a plain row with no fetch) and fetches `GET /api/v1/projects/{project}/tasks/{task}/file-changes/{change_id}/diff` once on open through a fail-closed client with exact keys, contract-version, project/task/change echo, kind whitelist and the 200-line, 16384-byte, 512-byte-per-line bounds. Lines render as plain text; `404 not_found` renders `No preview available.` with no diff text, `409 result_unsupported` and `503 source_unavailable` render fixed refusal text.
- Orchestrator contract moves 54 to 55 and interface contract 70 to 71; the foundation event list gains the value. Product API contract 35, the route shape, the diff bounds, schema 51 and the migration set are unchanged.

## Consequences

- The event table and stream stay content-free; the diff remains derived and redactor-checked at read time, so a reverted, unconfirmed or diverged change produces no preview even though a historical applied event exists.
- A live-view reader sees a file-change entry for every applied change; opening it costs one bounded read; failures are visible and retried only by closing and reopening.
- The event carries no truncation flag: whether the diff is truncated is a property of the read response (`truncated`), not of the change record.
