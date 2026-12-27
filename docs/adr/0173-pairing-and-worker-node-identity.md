# ADR 0173: Device pairing and worker-node identity

**Status: accepted** (2026-12-26, [Round 31](../round-31-decisions.md) Q339-Q346). QR phone pairing is implemented ([WP02 slice](../packages/evidence/WP02-security-vault-slices.md#accepted-slice--pair-a-phone-by-qr-code)); Worker-node pairing by code and its identity are implemented ([slice](../packages/evidence/WP02-security-vault-slices.md#accepted-slice--pair-a-worker-node-by-code-identity-only)); device management, phone pairing and worker confirmation in the web UI are implemented ([WP13 slice](../packages/evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--pair-a-phone-from-the-web-ui-device-list-and-revocation)); the code fallback for phones is not.

## Context

The owner wants to pair smartphones by QR code and agents on other systems by a short code. Today a device enrolls with a long one-time token entered by hand ([ADR 0132](0132-wp05-enrollment-token-store.md)). [Round 22](../round-22-decisions.md) Q273 keeps distributed workers out of 1.0.

## Decision

- A worker node executes for one central server, which alone keeps task state, authority, approvals and the vault. This round covers pairing and identity only; remote execution needs a later ADR.
- A phone is an owner device. A worker node has a separate identity type with no owner rights.
- QR pairing carries a one-time high-entropy token in the URL fragment of an HTTPS link; the page removes the fragment and sends the token in `X-Enrollment-Token`.
- Code pairing uses eight Crockford Base32 characters, single use, 10 minutes, one active code, 5 wrong attempts in total, then owner confirmation of name, type and address.
- A worker node pins the server certificate fingerprint after the operator compares it.

## Consequences

- The security boundary gains a second identity type that every route must refuse unless it explicitly allows it.
- A third party that can reach the server can burn an active code; it cannot gain access without the owner's confirmation.
- The QR link can reach browser history before the fragment is removed.
- A certificate change requires pairing worker nodes again.
- A paired worker node can only report status until the execution package exists.

## Alternatives rejected

- Independent peer instances: would need cross-instance authority and state synchronisation.
- Giving worker nodes owner sessions: a compromised node could approve its own actions.
- Digits only: about 27 bits instead of 40.
