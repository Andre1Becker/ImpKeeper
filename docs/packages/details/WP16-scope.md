# Scope and budget

[WP16-mobile-companion](../WP16-mobile-companion.md)

## Objective and non-goals

Build an Android-only React Native/Expo mobile companion as a **pure client** of an owner-provided ImpKeeper server ([ADR 0038](../../adr/0038-mobile-companion-react-native.md), Round 13 Q208). The app observes and controls tasks over the versioned REST/JSON and SSE API (Q17) at one canonical HTTPS origin (Round 15 Q222), with the same authorization rules as desktop (Q161) and the Quiet compact layout direction selected in [Round 16](../../round-16-decisions.md) (Q227, Q213): conversation-first single-column shell, slim project/state header, collapsed activity, compact approval cards opening review sheets, bottom navigation to Tasks and Approvals, always-reachable hold-to-stop, and full-screen read-only code/diff.

Non-goals: iOS builds, APNs, Apple signing or iOS passkeys (Round 14 Q216); relay/rendezvous services (Q209); management views (vault/credential management, provider/model activation, extensions, analytics, scheduler authoring, knowledge) and remote interactive terminal/browser control (Q211, Q152); offline command queues (Q214); secrets, provider credentials, execution runtime or task authority on the device (ADR 0038); product API server, WP02 auth implementation and WP13 dashboard work (owned by their packages); app-store distribution, EAS/cloud builds and live provider calls.

## Scope

Allowed files and tools before parallel work:

- A new `mobile/` workspace for the React Native/Expo app with its own component implementation, tests and Android build configuration; it must not import components from the web/desktop React UI package.
- Shared machine-readable artefacts agreed before work (Round 14 Q219): a platform-neutral design-token source consumed by both web/Tailwind and React Native, TypeScript API/event types generated from the OpenAPI/event schema, shared replay-cursor contract fixtures and CI drift checks.
- A new contract document `docs/contracts/mobile-contracts.md` recording the mobile API needs for owner approval with WP02/WP13: QR pairing payload, one-time enrollment header flow, per-device session/CSRF/Origin behaviour, passkey assertion and fresh reauthentication proposal (Round 14 Q215, Round 15 Q221/Q222), UnifiedPush registration and content-free notification payloads (Round 13 Q210, Round 14 Q220), and fixture replay format.
- Edits to this brief, [`docs/packages/README.md`](../README.md), the roadmap, work plan and new ADR(s) where a decision lands.
- Tools: Node/npm, Expo prebuild/development builds, Android SDK/JDK on the Linux development host, a local Android emulator or device for smoke evidence, Jest and React Native Testing Library, pinned package-registry downloads, local Git and secret-scan checks. No EAS/cloud build, no macOS/Xcode/iOS toolchain, no live accounts, credentials or paid calls, no external runtime requests, and no new mandatory runtime dependency outside the approved stack (ADR 0011).

Scope items, each stopping for owner review:

1. **Fixture-backed design and contract slice (first slice).** Deliver the mobile contract document, the shared token/type/fixture drift-check plan, and a read-only React Native shell over recorded fixture data covering the three WP12 scenarios (simple question, two-file coding approval, blocked multi-agent goal) in the Quiet compact layout (Round 16 Q227). All data is labelled simulation; no product API call, no writes, no approvals, no credentials, no live streaming. This converts the study into real RN components only after the brief is approved.
2. **Enrollment, origin and reauthentication.** QR pairing carrying the canonical HTTPS origin and one-time token sent in `X-Enrollment-Token` (never in a URL), per-device `HttpOnly; SameSite=Strict; Secure` session cookie, CSRF/Origin enforcement, passkey registration during pairing and fresh WebAuthn platform assertions for critical R3/R4 actions inside 120 s with mandatory user verification and session/action binding; app launch lock default-on with opt-out (Round 13 Q212/Q214, Round 14 Q215, Round 15 Q221/Q222/Q224). Requires the WP02 contract amendment to exist and be agreed; passphrase re-entry is not offered and biometric app unlock alone is not server reauthentication.
3. **Control surface.** New task/conversation in an authorized project, streamed conversation, task list and status summary, approval inbox with explicit confirmation and fresh passkey reauthentication, steering, pause/resume/stop/cancel, emergency stop with press-and-hold plus confirmation sheet (no fresh reauth) and release with owner confirmation plus fresh passkey reauthentication, project switcher and model/effort selection, with the same authorization as desktop (Round 13 Q211, Round 15 Q223).
4. **Optional notifications.** Self-hosted UnifiedPush/ntfy endpoint, off by default and explicitly enabled by the owner, default triggers limited to approval requests, clarification questions, task completion/failure and emergency-stop changes, with category/quiet-hours/per-project controls per Q155, content-free wake-up payloads and deep links resolving only after authenticated fetch (Round 13 Q210, Round 14 Q220). Requires the agreed server-side registration/notification contract before implementation.
5. **Offline reading and local protection.** Read-only cache of last-synced conversation/task state labelled stale when disconnected, cleared on sign-out and when the server reports the session revoked, drafts preserved locally, no queued or auto-retried commands, visible not-sent/unknown state, no secrets stored (Round 13 Q214); app launch lock gates cached content.
6. **Android build, accessibility and CI.** Expo prebuild/development-build APK built and smoke-tested on Linux, direct APK/internal distribution first, automated unit/contract/component checks, RN accessibility and touch-target checks, shared Round 11 tokens (Relay default palette family, typography, motion, status never colour alone, reduced motion), contrast/zoom checks in the slice gate, and no iOS target or cloud build configured (Round 14 Q216/Q217, Round 15 Q226/Q227).

## Budget

- First slice (fixture-backed design and contract slice): proposed cap 6 agent-hours, €0 external spend, local fixtures and pinned package downloads only. Stop for owner review at the cap or if external access, credentials, spending, cloud build, iOS tooling or a new mandatory runtime dependency would be needed.
- Later slices are budgeted separately before work starts; record actual wall-clock time, token use if the runtime exposes it (otherwise say so, do not estimate), cost and untested checks with each Result.
- No implementation, package scope or budget is authorized until the owner accepts this brief.
