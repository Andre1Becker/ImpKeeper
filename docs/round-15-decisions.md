# Round 15 — Mobile companion reauth, emergency stop and delivery decisions

On 2026-12-17 the owner answered Round 15 (global Q221–Q226) with "all recommendations". This round accepts platform-synced passkeys with per-session binding (Q221), one canonical HTTPS origin per server (Q222), a hold-and-confirm emergency-stop guard with fresh passkey reauthentication to release (Q223), a default-on local app launch lock (Q224), a WP16 package brief as the next deliverable (Q225) and one rendered mobile layout/density study (Q226). This round authorizes no implementation, package scope or budget.

| Question | Source | Decision |
|---|---|---|
| Q221 | Accepted recommendation (interview Q221, owner answered "all recommendations") | Allow platform-synced passkeys (for example Google Password Manager) for mobile critical-action reauthentication, with mandatory user verification (biometric/PIN) on every assertion and the assertion bound to the enrolled per-device session and action. Document that only the paired device session plus a fresh assertion can perform critical actions; the credential is not required to be hardware-bound to one phone. |
| Q222 | Accepted recommendation (interview Q222, owner answered "all recommendations") | Each server installation has one canonical HTTPS origin (for example a reverse-proxy hostname or Tailscale MagicDNS name) used for pairing, the passkey relying-party ID and all API calls. Other access hostnames redirect to it or do not support passkey operations; changing the hostname requires re-pairing/re-registering passkeys. |
| Q223 | Accepted recommendation (interview Q223, owner answered "all recommendations") | The always-reachable emergency-stop control activates with press-and-hold (about 1 s) plus a confirmation sheet and **no** fresh reauthentication so it stays fast in an emergency. Releasing the emergency stop later requires owner confirmation and fresh passkey reauthentication. |
| Q224 | Accepted recommendation (interview Q224, owner answered "all recommendations") | The Android app requires a local app lock at launch (device biometric or PIN/pattern) by default when the device supports it, with an opt-out setting. It gates access to the cached read-only content (Q214), counts as a local convenience gate only and never as server reauthentication (Q215, Q221); no secret material is stored. |
| Q225 | Accepted recommendation (interview Q225, owner answered "all recommendations") | The next deliverable is the WP16 package brief (objective, allowed files, acceptance tests, budget) whose first slice is a fixture-backed mobile design/contract slice. The WP02 passkey amendment and the versioned product API/event-stream contract are explicit prerequisites for implementation; no implementation starts before the owner approves the brief. |
| Q226 | Accepted recommendation (interview Q226, owner answered "all recommendations") | Produce one rendered mobile layout/density study before closing the interview: three lettered variants over the same Workbench fixture data and Relay default palette in a local self-contained preview, shown side by side. The study is fixture-only; the owner's letter selection is the subsequent question. |

## Amendments and boundaries

- **Q221/Q222** clarify [ADR 0039](adr/0039-mobile-passkey-reauth.md): synced platform passkeys are acceptable because the per-device session and action binding gate critical actions; relying-party ID and passkey origin follow the single canonical HTTPS origin.
- **Q223** applies Q212/Q215 reauthentication to emergency-stop release only; activation stays immediate after the hold-and-confirm guard.
- **Q226** produced [the mobile layout and density study](../prototypes/wp16/mobile-study.html) with its fixture check script [`check-mobile-study.cjs`](../prototypes/wp16/check-mobile-study.cjs). The study is a simulation; its tokens are not final semantic tokens, and its screenshots and state checks are not contrast or WCAG evidence.

## Study verification (local, fixture-only — not acceptance evidence)

- Command: `NODE_PATH=<playwright dir> CHROMIUM=/usr/bin/chromium node prototypes/wp16/check-mobile-study.cjs` (also written with `MOBILE_STUDY_SHOTS=<scratch dir>` for local screenshots).
- Result: 16 state/sheet/hold combinations passed across the three lettered options; keyboard controls reachable with visible focus; 390 px view stacks options in one column without horizontal overflow; reduced-motion context toggles; no console errors and only local `file:` requests.
- Visual inspection at 1280 px and 390 px confirmed the three options render side by side / stacked cleanly with Relay tokens and no clipped approval cards. These are simulation checks, not contrast, WCAG, screen-reader, React Native or device evidence.

## Open implementation points

- Q226 letter selection (A Quiet compact recommended, B Airy reader, C Instrumented) is pending owner choice; the study stays fixture-only.
- Q225 WP16 package brief is not yet drafted; allowed files, dependencies/gate placement and budget remain open.
- Q223 rejection/release semantics on the server (how a release request is authenticated and audited) must be fixed in the WP02 passkey contract amendment and the WP16 brief.
- Q224 behaviour on devices without biometric/PIN support and the exact opt-out copy belong to the WP16 brief.
- Q221 synced-passkey attestation, user-verification flag and challenge lifecycle remain WP02 contract details before implementation.

## Planned acceptance checks (not results)

- Mobile companion (Q221/Q222): Register a platform passkey on Android; verify every assertion requires user verification, a paired device session and the action context, and that a synced credential alone on another device cannot act. Verify passkey operations work on the canonical HTTPS origin and a second hostname is rejected or redirected; document and test hostname change requiring re-pairing.
- Mobile companion (Q223): Verify the emergency-stop control stops execution after hold plus confirmation sheet with no fresh reauthentication; a single tap does not stop; releasing emergency stop requires owner confirmation and a fresh passkey assertion and fails closed without it.
- Mobile companion (Q224): Verify the app lock is on by default on a supported device, can be opted out, gates cached content, never counts as server reauthentication and stores no secret material.
- Mobile companion (Q225): Verify a WP16 brief approved by the owner exists before any implementation; verify the first slice is fixture-backed only and explicitly blocks implementation until the WP02 passkey amendment and versioned product API/event-stream contract exist.
- Mobile companion (Q226): Re-run the study check (`check-mobile-study.cjs`) and confirm the three lettered layouts still render at 1280 px and 390 px with no external requests; record the owner's letter choice separately and keep study tokens out of the shell token gate.
