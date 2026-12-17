# ADR 0021 — Exercise the WP04 browser tool boundary with isolated profiles, brokered login and sandboxed page reads

- Status: accepted (WP04 browser slice, 2026-12-17)
- Context: the [WP04 brief](../packages/WP04-runtime-tools.md) still lists browser, shell and file tools beyond fixtures as open and the acceptance row "MCP, browser and tool safety" requires separate browser profiles, assisted login with synthetic credentials and denial of unapproved upload/elevation ([Round 4](../round-4-decisions.md) Q46–Q52, [Round 8](../round-8-decisions.md) Q123–Q126). The WP02 security crate already provides an in-memory per-project `BrowserFixture` and a read-only `browser` sandbox profile.

## Decision

- Record the browser boundary in the versioned [browser contract](../contracts/browser-contracts.md) (`BROWSER_CONTRACT_VERSION = 1`). The runtime receives trusted typed `BrowserStep` entries and evaluates every step through WP02 policy, exact approval revalidation and fixed denial labels before any profile, upload, download or page action.
- Run saved-page inspection (`Navigate`) in a new sandboxed `synapbench-browser-worker` under `SandboxProfile::Browser` with fail-closed capability refusal, mandatory outside-read and loopback probes that succeed only on observed kernel denial, a `File::take(MAX_PAGE_BYTES + 1)` bounded page read and an exact trusted-host identity comparison. Raw page text/title stays in the worker; only fixed evidence counters are exported. Page content is untrusted data and never enters `untrusted_context` or policy inputs.
- Keep profiles, cookies, sanitized activity, upload sink and sandboxed downloads in the WP02 `BrowserFixture`. Assisted login resolves the credential reference only through the WP02 `Broker` worker closure, requires an existing profile, refuses to store an unredactable credential and exposes only a redacted session cookie; the runtime exports fixed labels. Uploads require an exact one-time approval scope bound to project, tool, operation, host, risk and file and revalidate through `BrowserFixture::request_upload_checked`, which records the sink only on approval; non-upload approvals bind the scope to the step and require high-assurance approval when policy asks; elevation is denied with `elevation_denied` before policy/approval dispatch. Downloads accept only single plain components under the canonical project directory and open with `O_NOFOLLOW` so planted symlinks are refused.
- Expose the fixture as `synapbench browser-fixture --scenario <name>` (13 scenarios, including revoked-grant denial and deadline-without-clock/cancellation coverage) and keep default CI live-call-free.

## Consequences

- The browser part of the WP04 acceptance row has local fixture evidence: profile separation, brokered assisted login, exact upload approval/denial, host identity mismatch, elevation denial, untrusted page content and deadline kill.
- This is not a real browser engine or remote boundary: headless/Tauri control, TLS host identity, persistent/encrypted profiles, profile deletion/expiration, real upload/download sanitization and shell/file tools beyond fixtures remain open and are carried forward.
