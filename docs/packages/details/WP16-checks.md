# Acceptance tests

[WP16-mobile-companion](../WP16-mobile-companion.md)

## Acceptance tests

Every row is exercised on recorded fixtures unless labelled build or live; fixture, build and manual evidence stay separate, and nothing here is a result yet.

| Criterion | Observable check |
|---|---|
| Pure client boundary (Q17, Q208, Q211) | No execution runtime, provider credentials or secrets on device; excluded management views and remote terminal/browser controls are absent or unavailable; every control uses the same server authorization as desktop. |
| Quiet compact shell (Q213, Q227) | Fixture slice shows the conversation-first single column, slim project/state header, collapsed activity, compact approval card and review sheet, Tasks/Approvals bottom nav, hold-to-stop, and full-screen read-only code/diff; no web-shell React component is imported; shared token roles match web. |
| Origin and enrollment (Q209, Q212, Q222) | App refuses plaintext remote URLs and connects only over TLS to the canonical origin; QR enrollment sends the token only in `X-Enrollment-Token`; per-device cookie/CSRF/Origin enforced; a second hostname redirects or is rejected; revocation takes effect. |
| Passkey reauthentication (Q215, Q221, Q223) | Platform passkey assertion requires user verification, a paired device session and action context inside 120 s; missing, stale, wrong-action, wrong-session or replayed assertions fail closed; a synced credential alone on another device cannot act; passphrase re-entry is not offered; local biometric unlock alone is rejected as server proof. |
| Control surface and emergency stop (Q211, Q223) | New task/conversation, streaming, task list, approval inbox, steering, pause/resume/stop/cancel, project switcher and model/effort selection work with desktop-equivalent authorization; reading an approval does not approve it; approval requires explicit confirmation and fresh passkey reauth; hold+confirm stops without reauth; a single tap does not; release requires owner confirmation and fresh passkey reauth. |
| Notifications (Q210, Q220) | With the endpoint unconfigured there is no registration or outbound push traffic; when enabled, default triggers match the four approved categories, quiet-hours/category/per-project controls hold, payloads carry no task content, secrets or approval parameters, and disabling removes the registration. |
| Offline cache and app lock (Q214, Q224) | Cache is read-only, labelled stale when disconnected, cleared on sign-out/revocation, holds no secrets, preserves drafts, queues no offline commands and shows explicit not-sent/unknown state; app lock is on by default where supported, can be opted out, gates cached content and never counts as server reauthentication. |
| Shared artefacts and drift (Q219) | The token source yields identical semantic roles and values for web and React Native; generated API/event types match the contract version; shared replay-cursor fixtures pass on both clients (no gaps or duplicates; tampered/cross-project fail closed); a deliberate mismatch fails the drift check. |
| Android build and CI (Q216, Q217) | An Expo prebuild/development-build APK builds and installs on the Linux host; CI runs type, unit, contract and component checks and the Android build; no iOS target, APNs path or cloud build service is configured or claimed. |
| Docs and contracts | `docs/contracts/mobile-contracts.md`, ADR(s), brief result and docs-link checks are updated; every claimed check names the executed command or manual review. No implementation starts before the WP02 passkey amendment and versioned product API/event-stream contract exist. |
