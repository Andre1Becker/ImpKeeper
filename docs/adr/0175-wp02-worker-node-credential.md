# ADR 0175: Worker-node credential

**Status: accepted** (2026-12-27, standing owner approval). Extends [ADR 0173](0173-pairing-and-worker-node-identity.md); implementation is the [WP02 worker pairing slice](../packages/evidence/WP02-security-vault-slices.md#accepted-slice--pair-a-worker-node-by-code-identity-only).

## Context

ADR 0173 gives a worker node its own identity type without owner rights and lets it pin the server certificate. It does not say what the worker presents to the server.

## Decision

- The worker holds a random bearer credential of 32 bytes. The server stores its SHA-256 hash.
- Workers are kept in their own tables of the session store file, never in the device session table.
- The credential is sent only in `Authorization: Bearer` over a connection whose certificate matches the pin.
- A waiting worker request lapses after 600 seconds without confirmation.

## Consequences

- Owner routes cannot accept a worker by mistake: they never read the worker tables.
- One file holds the device list, so revocation and containment reach both kinds.
- Whoever reads the worker's state file can report status as that worker until it is revoked.
- Residual risk: the pairing code is stored as an unsalted SHA-256 of 40 bits, so whoever can read the session store can recover it offline within its 600 seconds and pair in the worker's place. The owner's confirmation of the printed worker id is the remaining barrier; write access to the store defeats it, as it does for device sessions.

## Alternatives rejected

- Mutual TLS with a client certificate: stronger against copying, but needs certificate issuance and renewal before a worker can do more than report status. Revisit with the execution package.
- A role column in the device session table: one missed role check would give a worker owner rights.
