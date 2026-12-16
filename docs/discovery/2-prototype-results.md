# 2 — WP00 prototype results (2a–2f)

**Status:** completed fixture prototypes, 2026-12-16 · **Evidence class:** local disposable fixtures only; **not** live provider/device/remote evidence. Item 3 (decision review) and owner review remain open before any WP01 work.

Contracts agreed before the prototypes: [2-prototype-contracts.md](2-prototype-contracts.md). Runnable code and raw observed output: [`spikes/`](../../spikes/README.md). All prototypes used the synthetic fixtures and controls from the [1c threat model](1c-threat-model.md); no credentials, live accounts, paid calls or remote deployment were used.

## Summary

| Item | Evidence produced | Key observed result | Verdict / gap |
|---|---|---|---|
| **2a Recovery** | `spikes/2a-recovery-prototype/` | 7/7 scenarios passed. Hard crash before checkpoint commit rolled back state+event; crash after commit kept both; remote effect happened once with `effect_rows=1` across prepared/dispatched/confirm crash windows; read-back present reconciled without redispatch; read-back unavailable entered `reconciling` with zero automatic retries until owner decision | VALIDATED for fixture; real external APIs may lack read-back/idempotency (owner path remains) |
| **2b Provider** | `spikes/2b-provider-prototype/` | 19/19 checks. Both OpenAI-style and Anthropic-style SSE fixtures normalized to the same events: streaming text+usage, tool call, 429 with/without retry-after (unknown reset bounded, no invented reset), quota exhaustion → `waitingForQuota` with paid fallback denied, malformed/disconnect/timeout errors, auth body canary absent from events/logs | VALIDATED for contract; real wire formats, quota payloads, refresh/revocation need WP03/live proof |
| **2c Isolation** | `spikes/2c-isolation-prototype/` | 13/13 checks. Traversal, absolute, symlink escape, cross-project hardlink, foreign artifact and foreign credential refs denied with no data; foreign refs indistinguishable from unknown; expired/revoked/locked denied; broker injection once; tool output secret redacted before persistence/export/log; broken redactor blocked write; byte scan of DB/WAL/SHM/export/log found zero canaries | VALIDATED for policy/redaction fixture; OS sandbox, vault crypto and independent review remain WP02/WP15 |
| **2d Storage/replay** | `spikes/2d-storage-replay/` | 6 checks; 12 crash points (single + 10 loop points before/after commit) left state/events/checkpoint in agreement; SQLite integrity ok, WAL mode; online backup restored and replay from saved signed cursor returned exact remaining events; duplicate cursor replay deduped on display; tampered/cross-project/future cursors rejected; retention gap returned explicit resync snapshot | VALIDATED for fixture; real SSE transport/browser client and encrypted backups not exercised here |
| **2e Deployment/privacy** | `spikes/2e-deployment-privacy/` | 7 checks across local, LAN, private network and HTTPS reverse-proxy modes. Mode refusals (no explicit selection, missing/invalid/expired TLS, wildcard bind, proxy without trusted proxy, non-loopback proxy bind, missing local socket); unix socket `0600`; anonymous 401; one-time enrollment; owner/member roles; revocation closed open SSE stream and invalidated requests; fake-clock expiry 401; critical reauth required; trusted proxy+allowlisted host headers honored, untrusted/non-allowlisted ignored; zero outbound connections | VALIDATED for loopback fixture; real second-device verification deferred to MVP as planned |
| **2f UI feasibility** | `spikes/2f-ui-feasibility/` | Same Vite fixture in Chromium 159 (Playwright headless) and real Tauri 2.13.1/WebKitGTK 2.54.3 debug build, 3 runs each, zero errors. Medians: virtual list (20k rows, 16-row window, 18 DOM nodes) update 0.18/0.49 ms; highlight 800 lines 11/17 ms; 1,000-line diff 10.8/21 ms; Monaco mount 42.5/62 ms and setValue 3.9/8 ms (34 DOM nodes); CodeMirror mount 18.4/22 ms and setValue 22.2/60 ms (266 DOM nodes); xterm 2,000 lines 27/55 ms. Build: main JS 4.12 MB minified (1.09 MB gzip), dist 5.1 MB; debug Tauri binary 201 MB | VALIDATED for fixture comparison with caveats: debug build, compositing disabled, synthetic shortcuts/container resizes, per-editor bundle not isolated |

## What is not proven

- **No live evidence:** no real OpenAI/Anthropic calls, real auth refresh/revocation, real quota headers/limits or billing error payloads (2b fixtures only).
- **No real OS sandbox or crypto review:** 2c tests policy path/redaction logic in-process plus a local scanner, not namespaces/Bubblewrap/Landlock, vault encryption/KDF or tamper resistance.
- **No real remote second device:** 2e uses loopback + generated test certs and an in-process fake clock; real TLS chain/network/device verification is deferred to the MVP gate per the work plan.
- **UI limitations:** 2f used a debug Tauri build with `WEBKIT_DISABLE_COMPOSITING_MODE=1` on a headless Wayland output, synthetic keyboard events, container resizes, no accessibility/zoom/mobile/font-rendering tests and no isolated per-editor bundle size. It is not the WP12 design/product UI.
- **No power-loss filesystem testing:** 2d killed processes with `os._exit`; it did not test disk/hardware failure.

## Open items before WP01

1. **Owner review of 1a–1c and 2a–2f:** confirm/correct findings, especially the eligible provider pair and whether the budget defaults remain acceptable.
2. **Item 3 decision review:** compare the Round 2 direction (Rust core, SQLite/WAL + atomic state/events, normalized provider adapter, Tauri 2 + React/TypeScript, policy/redaction boundary) against observed results; record exceptions/trade-offs in ADRs. No exception has been decided by these prototypes so far; the main open questions are provider/account authorization and cost ceilings (WP00 brief) and final editor choice (Monaco vs CodeMirror) at WP12.
3. **Before live smoke tests:** identify authorized OpenAI/Anthropic accounts and explicit cost ceilings; WP00 itself authorizes no live calls.
4. No implementation package (WP01+) is authorized until the WP00 decision review is accepted.
