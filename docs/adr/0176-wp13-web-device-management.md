# ADR 0176: Device management in the web UI

**Status: accepted** (2026-12-27, standing owner approval). Extends [ADR 0173](0173-pairing-and-worker-node-identity.md); implementation is the [WP13 device pairing slice](../packages/evidence/WP13-live-ui-dashboards-slices.md#accepted-slice--pair-a-phone-from-the-web-ui-device-list-and-revocation).

## Context

Pairing a phone and confirming a worker needed a shell on the server. Doing both in the browser raises two questions: which address goes into the QR link, and where the QR code is rendered.

## Decision

- The link origin is the configured allowed origin that matches the request's `Origin`. It must be `https`. The `Host` header is never used.
- The service renders the QR code and returns only its module rows, not the token or link as text. The page needs no QR library.
- A write-enabled service lets any owner device issue a link and confirm a worker, without re-authentication ([Round 32](../round-32-decisions.md) Q347). A read-only service only lists and revokes.

- A paired device gets every configured project of the service, not only the one named in the link. The service therefore issues a link only to a session that holds all of them (`403 project not allowed`).

## Consequences

- One paired device can add further owner devices. Revocation from the device list or on the service host is the mitigation.
- Whoever sees the screen within ten minutes can pair in place of the phone; the list then shows the unknown device.
- A browser opened through an address the phone cannot reach yields a useless code; the card shows the address.

## Alternatives rejected

- A configured public URL flag: one more setting that can disagree with the origin allowlist.
- Rendering in the browser: needs a new dependency and puts the link in page state.
