# ADR 0212 — Bounded redacted file-change diffs are derived from the stored preimage and the digest-verified worktree file

- Status: accepted partial (standing owner approval; implemented `e2861bfc`, CI run [52942682750](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52942682750); live-view diff replay open)
- Decision scope: WP04/WP13/WP12 beta U2; product API contract 29, interface contract 61; no schema change

## Context

Reversible worktree file changes record intent and inverse in `task_file_changes` (migration `0041_task_file_changes.sql`): the preimage (at most 1 MiB), pre and post digests, mode and state. The post contents are never persisted, file changes emit no task event, and the live stream only replays the 24 stored event types. U2 asks the service to produce bounded redacted diffs and the live view to replay them, with a denied file producing no preview.

A preview can either store the postimage (a migration and a second copy of file content in the database) or derive it from the recorded worktree file when the recorded change is applied. The applied change's `post_digest` is already recorded, so the current file can be verified against it; a diverged, missing or unreadable file must not be previewed.

## Decision

- Product API contract 29 adds the read-only route `GET /api/v1/projects/{project}/tasks/{task}/file-changes/{change_id}/diff`.
- The service produces the diff on demand from the stored preimage and the recorded post state: for create and replace it reads the confined worktree file (`confine_file`, `O_NOFOLLOW`, at most 1 MiB) and requires its SHA-256 to equal the stored `post_digest`; for delete the post state is empty. Unknown, foreign, unconfirmed (`intent`, `reverting`, `reverted`) changes are `404 not_found`; a missing/diverged/non-UTF-8/over-bound change or file is `409 result_unsupported`, an unreadable file is `503 source_unavailable`.
- The diff is a deterministic UTF-8 line diff with hunk headers and three context lines, bounded to `PRODUCT_FILE_DIFF_MAX_SOURCE_LINES = 2048` per side, `PRODUCT_FILE_DIFF_MAX_CELLS = 1_000_000` after common prefix/suffix trimming, `PRODUCT_FILE_DIFF_MAX_LINE_BYTES = 512`, `PRODUCT_FILE_DIFF_MAX_LINES = 200` and `PRODUCT_FILE_DIFF_MAX_BYTES = 16384` line-text bytes; reaching the output bound returns the emitted prefix with `truncated: true`. The whole response must pass the configured redactor unchanged, otherwise `503 source_unavailable` (fail-closed); no diff is stored in the database or emitted into the event stream.
- No migration is added: the postimage is not persisted. No new event type is added: live-view rendering of the diff in the browser stays open for a follow-up slice, and the interface contract bump is only the product API mirror.

## Consequences

- An applied change keeps a preview while its worktree file still matches `post_digest`; after external edits or file deletion the preview refuses `409 result_unsupported` instead of showing a stale diff.
- The service reads the worktree file behind the same confinement checks as the file-change caller. File changes made by the CLI with its empty redactor can leave secret-shaped post content in the worktree; the route fails closed when its configured redactor would change the diff and never stores or streams the diff.
- A `delete` change has no post digest to verify, so its preview shows the recorded preimage-to-empty diff independent of later file creation.
- Live-view replay of diffs needs a recorded file-change event or another discovery path and a bounded renderer; it is not claimed here.
