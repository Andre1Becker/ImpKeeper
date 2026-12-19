# Mobile companion acceptance checks (Rounds 13–16, planned — not results)

Part of the [SynapBench work plan](../work-plan.md).

## Mobile companion acceptance checks (Round 13, planned — not results)

Package placement: [WP16 — Mobile companion](../packages/WP16-mobile-companion.md) (Round 14 Q218; brief proposed, no implementation authorized). These checks are planned, not executed.

- Mobile companion (Q208/Q213): Run the React Native/Expo client against the recorded fixture API; verify the conversation-first single-column shell, bottom navigation to Tasks and approval inbox, always-reachable emergency stop, sheet inspector and full-screen read-only code/diff; verify Round 11 palette/typography/status rules apply through the app's own components and that no web-shell component is imported.
- Mobile companion (Q209): Point the app at a plaintext remote URL and verify refusal; verify a TLS connection works through an owner-provided reverse proxy and through a private-network/VPN endpoint with no relay service and no unexpected outbound requests.
- Mobile companion (Q210): With the optional UnifiedPush/ntfy endpoint unconfigured, verify no notification registration or outbound push traffic; enable a self-hosted endpoint and verify payloads carry no task content, secrets or approval parameters, and that disabling it removes the registration.
- Mobile companion (Q211): Exercise new task/conversation, streaming, task list/status summary, approval inbox with explicit confirmation, steering, pause/resume/stop/cancel, emergency stop, project switcher and model/effort selection with the same authorization as desktop; verify excluded management views and remote terminal/browser controls are absent or unavailable.
- Mobile companion (Q212/Q214): Verify QR enrollment sends the one-time token in `X-Enrollment-Token` and never in a URL, with per-device cookie/CSRF/Origin enforcement; verify critical actions fail closed without the decided replacement reauth and that passphrase reentry is not offered. Verify the read-only cache is labelled stale when disconnected, holds no secret material, clears on sign-out/revocation, preserves drafts, queues no offline commands and shows explicit not-sent/unknown state.

## Mobile companion acceptance checks (Round 14, planned — not results)

- Mobile companion (Q215): Register a platform passkey on Android during pairing; verify a critical R3/R4 action requires a fresh WebAuthn assertion inside 120 s bound to the device session and action, and that passphrase re-entry is not offered. Verify missing, stale, wrong-action, wrong-session and replayed assertions fail closed and the action stays blocked. Verify local biometric unlock alone is rejected as server proof.
- Mobile companion (Q216/Q217): Build and install an Android development/prebuild APK on the Linux host with Android SDK/JDK; verify no iOS build target, APNs path or cloud build service is configured or claimed.
- Mobile companion (Q218/Q219): Verify the shared token source yields identical semantic roles and values for web and React Native, generated API/event types match the contract version, and the shared replay-cursor fixtures (no gaps, no duplicates, tampered/cross-project fail closed) pass on both clients; verify the drift check fails on a deliberate mismatch.
- Mobile companion (Q220): With UnifiedPush enabled, verify default notifications fire only for approvals, clarification questions, task completion/failure and emergency-stop changes; verify category, quiet-hours and per-project controls are honoured, payloads contain no task content, secrets or approval parameters, and a deep link resolves only after authenticated fetch.

## Mobile companion acceptance checks (Round 15, planned — not results)

- Mobile companion (Q221/Q222): Register a platform passkey on Android; verify every assertion requires user verification, a paired device session and the action context, and that a synced credential alone on another device cannot act. Verify passkey operations work on the canonical HTTPS origin and a second hostname is rejected or redirected; document and test hostname change requiring re-pairing.
- Mobile companion (Q223): Verify the emergency-stop control stops execution after hold plus confirmation sheet with no fresh reauthentication; a single tap does not stop; releasing emergency stop requires owner confirmation and a fresh passkey assertion and fails closed without it.
- Mobile companion (Q224): Verify the app lock is on by default on a supported device, can be opted out, gates cached content, never counts as server reauthentication and stores no secret material.
- Mobile companion (Q225): Verify a WP16 brief approved by the owner exists before any implementation; verify the first slice is fixture-backed only and explicitly blocks implementation until the WP02 passkey amendment and versioned product API/event-stream contract exist.
- Mobile companion (Q226): Re-run the study check (`check-mobile-study.cjs`) and confirm the three lettered layouts still render at 1280 px and 390 px with no external requests; record the owner's letter choice separately and keep study tokens out of the shell token gate.

## Mobile companion acceptance checks (Round 16, planned — not results)

- Mobile companion (Q227): In the WP16 fixture-backed slice, verify the Quiet compact layout: conversation-first single column, slim project/state header, compact approval card opening a review sheet, collapsed activity rows, bottom navigation to Tasks and Approvals badge, always-reachable hold-to-stop, and full-screen read-only code/diff. Verify shared token roles match the web shell and that no web-shell React component is imported. Real contrast, accessibility and device checks remain for the slice gate.
