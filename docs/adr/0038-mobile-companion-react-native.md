# ADR 0038 — Build the mobile companion as a separate React Native/Expo client

- Status: accepted 2026-12-17 (owner selection Round 13 Q208)
- Decision scope: mobile companion client architecture; no implementation, package scope or budget is authorized

## Context

Q5 chose responsive web for mobile, and Q19 with the WP12 shell chose one shared React/TypeScript UI package for browser and Tauri 2 desktop. [ADR 0008](0008-workspace-presets.md) keeps the desktop layouts as presets over that one component set. For a dedicated phone companion the owner weighed an installable PWA, a Tauri 2 mobile wrapper around the same React shell, a separate React Native/Expo app and fully native Swift/Kotlin apps, and selected the separate React Native/Expo app (Round 13 Q208). Choosing it gives up component reuse with the web/desktop shell, so the deviation is recorded here rather than left implicit in the new codebase.

## Decision

- The mobile companion is a separate React Native/Expo application with its own UI codebase. The browser and Tauri 2 desktop clients continue to share one React/TypeScript UI package; the mobile app does not import that component package, and the web/desktop shell does not adopt React Native.
- The companion is a pure client of the versioned REST/JSON API and SSE event stream (Q17). It holds no execution runtime, task authority, provider credentials or secret material; authorization, approvals, vault access and task state remain server-side.
- The Round 11 visual language (Relay default palette family and selectable themes, typography, motion, status-never-by-colour-alone rules) and Round 9 interaction principles apply to the mobile app through its own React Native components; shared artefacts are limited to design tokens, contract types generated from the API/event schema and test fixtures, with drift checks.
- The phone connects only to owner-provided endpoints over the existing Q18 modes (LAN, private network/VPN, HTTPS reverse proxy), requires TLS and adds no relay (Round 13 Q209).

## Consequences

- Design-system and component work is duplicated between the web/desktop shell and the mobile app; token exports, generated contract types and shared fixtures need explicit drift checks or the two clients diverge.
- Optional self-hosted UnifiedPush (Round 13 Q210) requires a native Android module, so an Expo Go-only workflow cannot exercise it; development/prebuild builds are required. Android builds can run on the Linux development host with Android SDK/JDK; iOS builds require macOS/Xcode and Apple signing, or a cloud build service that has not been authorized.
- Mobile accessibility, input, contrast and release-resource measurements need their own gates; contract tests for the event envelope and signed replay cursor must match the web/desktop client semantics (no gaps or duplicates).
- The open reauthentication replacement (Round 13 Q212) is a WP02 security-contract amendment, not a mobile-only implementation detail; until it is decided, critical actions on the phone fail closed.
