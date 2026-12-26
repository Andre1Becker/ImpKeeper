# ADR 0170: Ended session in the live view

**Status: accepted** (2026-12-26, standing owner approval; independently reviewed, implementation CI passed on `50a0e92`).

## Context

Sessions live in service memory for one hour, so expiry, revocation and a service restart end a second device's session. A `401` only marked the stream or one section as failed: the CSRF token was kept, loaded data stayed on screen and the way back was `Disconnect`, which also empties the stored goal draft.

## Decision

- Every authorized request of the connected view goes through one fetch wrapper. `401 authentication required` or `401 session expired or revoked` on the current connection ends the session; a late refusal of an earlier connection is ignored, as are late stream updates.
- The view drops the CSRF token, secrets, confirmations and loaded data, returns to the connect form with the project kept and focuses an explanation. Stored composer and goal drafts stay.
- Nothing is retried or resubmitted. If a write (other than reauthentication) was in flight, unanswered or failed with a `5xx` status during the ended connection, the explanation says that its outcome is unknown and must be checked before sending it again.

## Alternatives

- **Keep the view and offer a token field in place.** Leaves data of an ended session on screen.
- **Poll to detect the end early.** Adds requests; an idle view learns it on its next request.
- **Resubmit after reconnecting.** Repeats an external effect without reconciliation.

## Consequences

- The unknown-outcome note does not name the write and is not stored; a page reload loses it.
- A reload still needs a new token, because the CSRF token stays memory-only.
- No API, Rust, stored data or product API contract change. The interface contract version goes to 44.
