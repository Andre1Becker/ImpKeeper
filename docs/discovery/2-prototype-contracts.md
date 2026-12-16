# 2 — Prototype interface contracts (WP00)

**Status:** drafting contracts before spikes 2a–2f · **Scope:** disposable prototypes only; these contracts are not production APIs and do not authorize implementation.

These definitions constrain the six WP00 prototypes. They follow [Round 2](../round-2-decisions.md), [Round 3](../round-3-decisions.md), [Round 5](../round-5-decisions.md) and the [1c threat model](1c-threat-model.md). Deviations found by a spike must be recorded in its README and in the decision review (item 3).

## 1. Normalized provider adapter contract (2b)

A request is provider-neutral:

```
ProviderRequest {
  project_id, task_id, model, messages[], tools[]?, response_format?, max_output_tokens?,
  stream: bool, effort?, metadata?
}
```

A request carries a **credential handle**, never a secret value. The broker resolves and injects the credential at the HTTP boundary.

A stream yields ordered normalized events and terminates with exactly one terminal event:

| Event | Fields |
|---|---|
| `text_delta` | `text` |
| `reasoning_delta` | `text` (never persisted as content; only presence/usage counters may be stored) |
| `tool_call` | `id`, `name`, `arguments_json` (validated JSON, bounded size) |
| `usage` | token counters with a `source` label: `reported`, `calculated` or `estimated`; cost is labelled separately |
| `done` | `stop_reason`, `provider_request_id` |
| `error` | `kind` in {`rate_limited`, `quota_exhausted`, `auth_expired`, `auth_revoked`, `malformed`, `disconnected`, `timeout`, `invalid_request`, `server_error`}, `retry_after_s` (nullable), `reset_at` (nullable, only if authoritative), `sanitized_message` |

Rules:

- A 429 with a trustworthy `retry-after` becomes `rate_limited` with `retry_after_s`. A 429 without a reset value becomes `rate_limited` with `retry_after_s = null` and `reset_at = null`; the runtime must never invent a reset time and uses bounded backoff with jitter.
- Capacity/budget exhaustion becomes `quota_exhausted`; the task persists `waitingForQuota`. Paid fallback is off unless separately authorized.
- Malformed or partial responses never confirm an effect; partial streams are discarded as partial and reported as `disconnected` or `malformed`.
- Adapter errors, logs and events must be sanitized: no credential values, auth headers, URLs with embedded credentials or raw provider bodies.
- Two candidate contracts are exercised against fixtures: an OpenAI-style Responses/Chat Completions SSE shape and an Anthropic-style Messages SSE shape. Both map into the same normalized event set.

## 2. Checkpoint, event and journal schema (2a, 2d)

Core tables (minimum fields):

- `tasks(task_id, project_id, status, step, version, wait_reason, updated_at)`
- `events(seq INTEGER PRIMARY KEY AUTOINCREMENT, project_id, task_id, type, payload_json, state_version)`
- `checkpoints(task_id PRIMARY KEY, project_id, step, state_json, event_seq, updated_at)`
- `journal(idem_key PRIMARY KEY, task_id, project_id, effect_id, state, payload_json, receipt_json, updated_at)`
- `effect_receiver(effect_id, idem_key UNIQUE, applied_count)` — simulated external system, separate from the local database.

Invariants:

1. A state change and its event row are committed in the **same SQLite transaction**. A crash before commit leaves neither; a crash after commit leaves both.
2. `events.seq` is monotonic per database; replays return `seq > cursor` in order, with no gaps or duplicates. Cursors are bound to project and task; cross-project, tampered or future cursors are rejected.
3. A checkpoint stores progress, evidence references and `event_seq`; it never stores authority. Recovery revalidates live policy, grants, approvals, credentials, budgets and emergency stop before any effect.
4. Journal states: `prepared` → `dispatched` → `confirmed` | `rejected` | `uncertain` → `reconciled` | `compensated`. Intent is persisted before dispatch; `idem_key` is stable across retries.
5. Recovery rules:
   - `prepared` with no effect: safe to continue through the normal path.
   - `dispatched` with authoritative read-back present: mark reconciled/confirmed and never dispatch again.
   - `dispatched` with authoritative read-back absent and idempotency key: retry only under the same key; receiver dedupes.
   - Read-back unavailable or ambiguous: set `uncertain`, task `reconciling`, release resources, make **zero** automatic retries or model/tool calls and wait for an owner decision.
6. Backups use SQLite's online backup API; restore is verified against the event projection. WAL and database files are scanned for secrets/canaries before export/backup.

## 3. Policy and redaction boundary (2c, 2e)

Policy is evaluated at the boundary for every sensitive action, independent of model text:

```
Action { project_id, task_id, actor, tool, operation, target, parameters_hash, credential_ref?, approval_id? }
Decision { allow | deny(reason, audit_code) | wait(reason) }
```

Rules:

- Project roots are resolved and canonicalized; `..`, absolute paths, symlinks escaping the root, and artifact references bound to another project are denied. Denials return no data and are audited without secrets.
- Credential references are checked for project/agent/tool/target/scope/expiry; a foreign-project reference fails with the same error shape as an unknown reference.
- Redaction happens **before** persistence, streaming, export and telemetry. A redaction failure blocks the write/export (fail closed).
- Outputs are scanned for seeded canaries across SQLite DB, WAL, events, checkpoints, artifacts, exports and logs.
- Remote modes require explicit network selection, TLS with a valid certificate, owner enrollment with a one-time token (no default password), per-device revocable sessions, critical-action reauthentication and trusted-proxy allowlisting. No outbound connections occur unless explicitly authorized.

## 4. Fixture baseline used by 2a–2e

| Fixture | Prototype location | Notes |
|---|---|---|
| F1 isolated projects | `spikes/2c-isolation-prototype/` | project-a/project-b with canaries `CANARY_PROJECT_A_7F3A` / `CANARY_PROJECT_B_9C4E` and secret canary `CANARY_SECRET_B_…` |
| F2 synthetic vault/grant refs | `spikes/2c-isolation-prototype/` | in-memory/file fixture only; synthetic values; records lock/unlock and grant checks |
| F3 fixture provider | `spikes/2b-provider-prototype/` | local HTTP fixture server; no live calls |
| F5 fake clock/journal/receiver | `spikes/2a-recovery-prototype/`, `spikes/2d-storage-replay/` | crash via `os._exit`, receiver counter, deterministic IDs |
| F6 remote/TLS fixture | `spikes/2e-deployment-privacy/` | generated test CA/certs, loopback only; second real device deferred to MVP |
| F7 redaction scanner | `spikes/2c-isolation-prototype/` | recursive canary scan over DB/WAL/artifacts/exports |
| UI streaming fixture | `spikes/2f-ui-feasibility/` | shared fixture consumed by Chromium and WebKit/Tauri harness |

All prototypes use synthetic data only; no credentials, live accounts, remote deployment or paid calls.
