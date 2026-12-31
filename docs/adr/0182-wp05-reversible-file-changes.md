# ADR 0182 — Reversible worktree file changes with a recorded inverse

- Status: accepted (standing owner approval)
- Decision scope: WP05, orchestrator contract 46, SQLite schema 41
- Amended by beta C1 (2026-12-29): headless `impkeeper file-change preview|apply|revert` CLI caller; no runner tool loop, product API or UI caller.
- Amended by beta U2 (2026-12-31): the product API reads bounded redacted diffs of applied changes (ADR 0212); no new writer, event or UI caller.

## Context

Round 22 Q275 limits reversible operations to those with a recorded inverse, such as file changes in a worktree. There is no generic undo for external systems and journalled external effects are never re-executed. Change-pointer and optimization rollback (WP09, WP14) exist separately. No production path writes worktree files yet.

## Decision

- A library-host operation, `Orchestrator::apply_file_change` and `revert_file_change`, changes one regular file (create, replace, delete) below a host-supplied root. `impkeeper_security::paths::confine_file` refuses traversal, absolute paths, `.git` components, symlinks, hardlinked files, other devices and non-files; parent directories must exist.
- Migration `0041_task_file_changes.sql` stores intent and inverse (preimage of at most 1 MiB, mode, pre and post digests) and commits them before the file is touched. Content the redactor would alter, read as lossy UTF-8, is refused (`file_change_secret`): no secret is stored and no inverse is lossy.
- File access runs inside an immediate database transaction after the emergency-stop, project, task-version and lease checks, so a stop or a second host cannot interleave. Writes are atomic renames. Paths are compared as the joined canonical path, so overlapping roots name the same file.
- States are `intent`, `applied`, `reverting` and `reverted`. `intent` and `reverting` are unresolved: apply never retries them and no new change of the path starts. Revert decides by digest: pre digest settles without a write, post digest restores, anything else refuses (`file_change_diverged`). An applied change is restored only from its post digest.
- When apply knows it wrote nothing (the file diverged before the write, or the write failed before the rename or removal), it commits `reverted`, drops the preimage and still returns the error: a later identical content is never undone. A lost commit or a failed directory sync stays `intent`.
- A change with a later unreverted change of the same path is refused (`file_change_superseded`), so equal digests cannot undo out of order.
- Apply needs an active, leased task. Revert also works on an inactive task, at its current version and without a lease.

## Consequences

- No runner, service, CLI or UI calls the operation; the evidence is fixtures. The journal and replay view do not cover file changes.
- Apply skips the per-task impact budget (Q279) and the WP02 policy decision. Both are preconditions for wiring any caller.
- A scope check that fails between the intent and the write (emergency stop, version or lease change) leaves `intent`, although nothing was written.
- Confinement checks paths, not held directory handles: a concurrently hostile process in the worktree can race it. A writer outside ImpKeeper can also change a file between the digest check and the rename.
- The database writer lock is held during the bounded file write.
- Only contents and permission bits are restored, not ownership, extended attributes or timestamps. A crash can leave an `.impkeeper-tmp-*` file.
- An unresolved change whose file has a third content stays unresolved until the file again matches the pre or post digest; there is no operator override.
- Preimages stay in the database until reverted; there is no retention or pruning. Secrets the redactor does not know are stored.
