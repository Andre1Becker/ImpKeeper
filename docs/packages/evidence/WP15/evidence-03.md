# WP15 · Evidence 03

[Previous](evidence-02.md) · [Index](../WP15-integration-release-slices.md) · [Next](evidence-04.md)

## Live evidence — browser on the second device, 2026-12-25

Agent-executed with explicit owner authorization for this live provider test, using [`scripts/mvp/live-browser-remote.mjs`](../../../../scripts/mvp/live-browser-remote.mjs) and a binary built from `66714d5` (SHA-256 prefix `1241998094ad3d83`). Headless Chromium 161 on `agentrunner` (`172.18.0.120`) over LAN TLS (`172.18.70.1:8443`); the self-signed certificate was pinned by SPKI in that browser, not installed in a trust store. This closes no package or gate and does not replace the owner's manual desktop checks.

- **Live run** (`--live`, run directory `20261225T185951Z-browser-live-EQncef`, script SHA-256 prefix `84d42673a119cc5c`): **failed at check 21**. The 20 `ok` checks cover the refused unpinned certificate, submit in the served UI, approval checkpoint, UI closed, service restart, replay, approval and resume, browser gone before the task finished (6 stored events) and completion without a client (14 events). The check `reconnected browser shows all 14 events` failed after a fixed 2 s wait; the checks after it did not run.
- **Read afterwards from the run directory:** task `completed`, one `effect_confirmed`, answer `` `rejects_empty_name` failed at `src/validation.rs:27`. ``; three `credential_use` rows for `api.deepseek.com` and none for Mistral in the run-local broker audit (primary-only route copy). Source route files kept their earlier modification times; the vault passphrase was not found in the service log, service database or API audit database. The enrollment token and re-authentication secret were deleted by the script and not checked.
- **Replay without a provider call:** a new remote browser on a copy of the live database showed `14 recorded events · last sequence 14` within 1 s. A fixed wait that was too short is the likely cause of the failed check; this is not proven. The script now waits up to 20 s for the count.
- **Fixture run of the filed script** (SHA-256 prefix `b6f7aa36bfc8e1ac`, run directory `20261225T190124Z-browser-fixture-XPiKt4`): 27 `ok`. The live run was not repeated with this version.
- **Not covered:** pause, cursor resume in a browser with a retained profile (each phase used a new profile), trust-store installation, accessibility, OS keyboard and native zoom.

## Live evidence — browser reconnect passed, 2026-12-26

Agent-executed once with explicit owner authorization: `node scripts/mvp/live-browser-remote.mjs --live`, built from `646dfdd`, script SHA-256 prefix `b6f7aa36bfc8e1ac`, run directory `20261226T051641Z-browser-live-GJeq54` outside the repository. The test used Chromium on `agentrunner` over LAN TLS with the browser SPKI pin and a run-local primary-only copy of the `deepseek-flash` route.

- **29 checks passed.** The browser closed at the approval checkpoint; the restarted service replayed 5 events and accepted the approval and resume. The browser then exited with the task unfinished (6 stored events). The task finished without a client; after another service restart a fresh browser showed all 14 events. The database independently confirms 14 events and one `effect_confirmed`; the answer cited `rejects_empty_name` at `src/validation.rs:27`.
- The runner recorded 3 new primary credential uses, no configured fallback, unchanged source stores and no checked secret in the databases or output. The run-local route copy was independently confirmed to have no fallback. Cost was not measured. Run artifact SHA-256 prefixes: `service.sqlite` `a0069cffb4b438f1e`, `service.log` `2b6a484b10e847f0c`, `final.png` `fa2543eb2cc4c861b`.
- This completes MVP task-list item 3, not the two-provider demonstration, retained-browser-profile cursor resume, manual second-device checks, a package or a gate exit.

## Owner-reported evidence — manual desktop checks, 2026-12-25

The owner reported in chat that all manual checks on the Linux desktop passed, naming zoom and screen reader ("Alles, zoom Screenreader usw"). The checks asked for were: the task flow with the keyboard only, the extension operator steps with the live panel, 200 % and 400 % zoom, a screen reader and, if used, an on-screen keyboard, against the loopback fixture provider (no live provider call). This records the owner's report; no per-check notes, tool versions or screenshots were retained. This closes no package or gate.

- **Build:** the instance started for the check served `master` at `ad01a94`; it did not include the pause control or the three UI fixes that came out of this session.
- **Findings reported during the check:** the refused-token text said "already used" for a wrong token; the task list sat below all control sections, so the task status was not found; a cursor stored from an earlier run produced an unexplained stream failure. A fix exists on a branch and is not on `master`.
- **Extension steps:** the owner's command output and the extension audit show install, review, activate, load, deactivate and revoke. Activate to revoke ran within one second, so the data does not show a panel check between those steps.
- **Task flow:** the instance database read after the report showed the task still waiting for approval, with no `effect_confirmed`; completion in the manual run is not confirmed by data.
- **Not covered:** the optional second-device browser check by hand.

## Live evidence — trace exports of earlier live runs, 2026-12-25

Agent-executed without any provider call. Each run database was copied, the copy migrated, and `usage-report --export --canary` run with both project-B canaries; all four exports succeeded. The files stay outside the repository under `live-run/20261225T200807Z-traces`. This closes no package or gate.

| Source run | Task | `task_outcome` | Export SHA-256 (prefix) |
|---|---|---|---|
| `20261224T152038Z-UBdW` (first provider A task) | `first-live-run` | `completed` | `ecc8c3200dff544a` |
| `20261224T155733Z-quota-deny-bhqj` | `live-quota-deny` | unknown | `fd15f065442d5286` |
| `20261224T155744Z-quota-handover-Opzy` | `live-quota-handover` | `completed` | `e5ec3a3483978d19` |
| `20261225T185951Z-browser-live-EQncef` | `task-remote-browser` | `completed` | `44a5d81028bd9c58` |

**Limit:** all four usage reports hold zero cost records, including runs with billed provider requests. The reports therefore do not show spend, and the zero in the denial run is not proof that nothing was spent; the broker audit (no `mistral-key` use) remains the evidence for that run.

## Owner manual test on the real service (2026-12-26)

Owner run on the build before [ADR 0172](../../../adr/0172-remove-reauth-durable-device-sessions.md), real `impkeeper serve` with the web UI, loopback fixture provider, no live provider call. "Database" means confirmed by read-only inspection of the run's service database; "owner" means reported by the owner only.

| Check | Result | Basis |
|---|---|---|
| Skill management: install, review, activate, load, deactivate, load refused, revoke, activate refused | passed | database (extension audit and activation rows); panel states: owner |
| Emergency stop activate and release, test task halted and then run | passed | database (stop history: activated, released) |
| Task stop | passed | database |
| Pause | passed | owner only (no database trace) |
| Task run with approval and resume | completed | observed on the old build |

Findings: re-authentication on every write and on the emergency stop, a new one-time token after a tab reload, "Review release" wording, "Blocked by a task control guard" hiding the active stop, and extension review requests accepted for a revoked version. All are addressed by [ADR 0172](../../../adr/0172-remove-reauth-durable-device-sessions.md) ([Round 32](../../../round-32-decisions.md)).

## Accepted slice — no re-authentication and durable device pairing

Brief (standing owner approval). Objective: the Round 32 instructions. Allowed: security, CLI, orchestrator, storage and UI code, their tests, `scripts/`, runbooks, contracts and records. Budget: one agent session, €0, no live provider call, one independent review with re-review. Acceptance: real-browser check (enroll once, reload and restart without a token, every write without a password, revoked device refused after restart) and real-process tests for persisted sessions, expiry, revocation and cross-site refusal.

Evidence (fixtures and local real processes only):

- `node scripts/live-browser-check.mjs`: 36 checks passed.
- `node scripts/mvp/live-browser-remote.mjs` over LAN TLS with the browser on a second machine: 27 checks passed, one pairing across two service restarts.
- `cargo test -p impkeeper-cli --test service_product_api cli_serve_paired_device_survives_restart_until_revoked_or_idle`, session-store and remote-boundary tests in `impkeeper-security`.
- Independent read-only review: five major and three minor findings, fixed; re-review found two high, three medium and one low, of which the token reuse across store configurations, the session-id gap and the unpair message are fixed.
- Carried forward from the re-review: a revocation that commits while a request is already being authorized can let that one request finish (also before ADR 0172); the browser drops the cookie 400 days after pairing even when in use; `extension review` checks revocation before, not inside, its write transaction; an enrollment token store consumes a token even if storing the session then fails.
- Delivery: commit `ce85c3c`, passing CI run [52002129306](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52002129306). The local pre-push gate passed; one earlier attempt failed in two pause tests of `service_product_api`. One of them, `cli_serve_pause_and_resume_before_the_provider_answers_completes`, also failed once in eight runs on the unchanged base `e29f336` (pre-existing flake, carried forward).

### Owner check on the delivered build (2026-12-26)

Owner-reported (answer: "Passt"), commit `ce85c3c`, loopback fixture provider, own instance; not verified against the database and no live provider call. Covered: pair once; a task completes without an approval and without a password; a tab reload stays signed in; emergency stop activation and release with the confirmation step only. Not covered by this report: service restart without a new token and refusal of a revoked device (automated evidence above). No package is closed.


## Live evidence — quota denial and write controls, 2026-12-26

Owner-executed on build `18fef84`; the owner pasted the script output, and the run databases were read read-only afterwards. DeepSeek route only; no Mistral credential use.

- **Quota denial** (`live-quota-run.sh deny`, run `20261226T211824Z-quota-deny-Gby8`, database SHA-256 prefix `12370b750ecf7379`): all six checks `ok`. The quota error was **injected**, not a provider quota failure. Task `live-quota-deny` is `waiting_for_quota` with one `effect_confirmed`; the fallback credential was never used. One real request by script design.
- **Write controls and emergency stop** (`scripts/mvp/live-controls.sh`, run `20261226T211825Z-controls-dKmw`, database SHA-256 prefix `db72ca9497497105`): all checks `ok`, including refusal of a pre-stop approval after release (ADR 0160) and no provider request or effect while stopped. Two tasks `completed` with one `effect_confirmed` each; the task submitted during the stop stays `queued`. At most seven real requests (script check).

This closes no package or gate.

## Offline usage-report guard replay

Source: retained owner restart run `20261224T173909Z-restart-4tkH`. The current CLI refused the older database schema, so the existing database and WAL/SHM were copied to a private scratch directory and only that copy was migrated. The source database and sidecars were byte-identical before and after the replay.

All four renderings (human usage, JSON usage, human trace and JSON trace) were unchanged when guarded with the two project-B canaries. As a positive control for the refusal, each rendering was checked with a benign marker known to occur in its stdout; each returned `telemetry_redaction`, exit 1, empty stdout and no export. For human usage the marker included the display prefix, so it matched the rendered stdout rather than the JSON export. This is a local replay of a live dataset, not an observation of model input or proof that real provider keys were registered in the scan. No provider request was made.

## Independent pre-demo review

Baseline: `4e50dc4` passed all four jobs in [CI run 52010172799](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52010172799). Separate read-only reviewers covered the backend follow-up changes from `ce85c3c`, browser and operational paths, and retained owner evidence. No live provider request was made by an agent.

- **Pause/resume:** 32 baseline repeats passed naturally. A test intervention forced the earlier timing and reproduced the failure (`paused` reported instead of `queued`). The corrected test checks the actual pause and resume API receipts, keeps the provider answer gated through cancellation, and checks eventual completion; an additional ordered case requires the cancelled runner to report `paused` before resume. The service API suite passed 46 cases and the corrected immediate-resume case passed 32 parallel repeats.
- **Report and comparison:** `outcome.json` is accepted when `run.out` is absent; the report commands register both stdout canaries. The report still requires matching outcomes, citations, effect counts, usage evidence labels/counts and cost evidence. It reports token-amount variations and narrowly classifies the extra attempt and rotation of one recorded handover. The loopback comparison exercised one DeepSeek plus one Mistral fixture request and a two-request DeepSeek reference with different token amounts; both tasks had one confirmed read. The live comparison is not yet executed.
- **Remote instructions:** API-client and browser flows are separate; an obsolete re-authentication file is not needed. The retained browser probe shows completion with no browser connected, not an observed `running` state at close or reuse of a browser-persisted cursor. Those stricter checks remain open.
- **Pairing:** blank-token reconnect cannot fall through to enrollment; the UI distinguishes inactive pairing, inaccessible project and unreachable service. Host-side containment revokes pending durable invitations and all device sessions after the owner stops the service; bootstrap rotation is separate. Revocation can write a host audit receipt and enrollment responses are marked `no-store`. The legacy enrollment response still carries `cookie_value` for manual clients under the current API contract; removing it requires a coordinated client and contract change. Revocation does not claim to roll back an already authorized request.
- **Retained evidence:** scoped redaction was present in the recorded build for the quota-denial and write-control runs. The reviewer scanned 319 retained files for provider-key shapes with no matches; no retained receipt proves an exact-key scan or a redaction against an echoed live key. The stdout guard is proven by the offline replay above, not by the historical report alone. The [dated DeepSeek snapshot](../WP03/evidence-10.md#price-snapshot-confirmation--2026-12-26-owner-confirmed-deepseek-flash-only) covers `deepseek-flash` only; no actual billing charge is inferred from it.

Independent re-review: no must-fix issues. Its follow-ups tightened refusal of empty store paths (no schema created) and removed the remaining stale re-authentication wording. `Cache-Control: no-store` on administrator invitation issue/reissue responses is a separate follow-up; this slice adds it to the enrollment response.

No demo gate or package is closed. See the [owner sequence and request totals](../../../runbooks/mvp-demo.md#12-owner-sequence--both-providers-and-uninterrupted-comparison).

## Owner live run — both providers and uninterrupted comparison, 2026-12-26

The owner ran the demo segment for `516a036`. The two fresh successful smokes are present in the local ledger: DeepSeek `deepseek-flash`, 37 input/9 output tokens and USD 0.000022 calculated from the supplied price; Mistral `mistral-small-2603`, 22 input/2 output tokens and USD 0.000020 calculated from the owner-supplied price. One preceding Mistral smoke returned `quota_exhausted` with no recorded usage or cost; the handover did not start until after the successful retry. The DeepSeek smoke was not repeated.

- **Handover:** `demo-Xl1cdE/20261226T215754Z-quota-handover-ABaj`. The owner output records one fallback credential use; the quota error was injected, not a provider quota event. The stored task completed with one `effect_confirmed` and one `task_handover_recorded`. The CLI recorded the citation: `rejects_empty_name` failed at `src/validation.rs:27`.
- **Uninterrupted reference and report:** `demo-Xl1cdE/20261226T215756Z-report-dt4j`. All comparison checks passed. The reference database has one completed task, one `effect_confirmed` and no handover. The answers agree. Usage reports carry two provider-reported usage rows each: 532 input/65 output tokens for the handover and 576 input/58 output for the reference; task-run costs are `unknown`, not zero. The one-line export is clean for both registered project-B canaries (SHA-256 prefix `a54d714a21b8ff11`). This does not establish exact provider-key absence or absence in model input.
- **Request accounting:** six successful requests by the script paths and usage evidence (four DeepSeek, two Mistral), plus the earlier refused Mistral smoke. The injected turn made no provider connection. The agent read the artifacts and SQLite copies only; the original database and sidecars were unchanged and no live request was made by an agent.

This records the live smoke, handover and comparison segment, not the complete single-task restart/handover/LAN sequence or a new browser disconnect observation.

## Single-task MVP sequence result (fixture-backed, 2026-12-26)

Status: accepted under the standing owner approval. Independently reviewed (verdict block; findings fixed below). Implementation commit `0024456`, [CI run 52024330284](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52024330284) green (checks, commit-policy, ui, desktop). This accepts the slice only: WP15 and MVP items 9 and 11 stay open. No live provider call, real credential or spend.

Already working before this slice: injected 429 with handover or denial in one invocation (`crates/impkeeper-cli/tests/provider_route_failover.rs`); restart and primary-route wake; `scripts/mvp/live-remote.sh` with its client (restart and cursor replay, primary-only route); `scripts/mvp/live-browser-remote.mjs` (browser closed before the task ran). No product gap was found: the existing `serve` options express the whole sequence.

Added: `scripts/mvp/single-task.sh`, `single-task-client.py`, `single-task-browser.mjs`; `crates/impkeeper-cli/tests/single_task_sequence.rs`; a reply delay in the loopback fixture provider; `Cache-Control: no-store` on the two administrator enrollment-token responses. [Runbook section 13](../../../runbooks/mvp-demo.md#13-owner-sequence--one-task-through-the-whole-scenario) has the owner command and request counts. The fallback denial is part of the main sequence (service 1), not a separate variant.

Independent review findings, all fixed with tests: service 1 could wake the parked task and send a real provider-A request while the client was still replaying (the parked phase now has a hard limit, service 1 is stopped after half of `QUOTA_WAIT_MS`, values under 10000 are refused and two provider-A credential uses are required before service 2); the canary checks had no positive control; the zero-request project-B report probe was missing; the client could not read again after a socket timeout; and the coverage claim for steps 1–5 was too broad. Minor fixes: browser preflight before the run directory exists, deletion of secret copies, session cookie and second-device token in the leak scan, a free CDP port, and asserted `FAIL` texts.

Not covered, so this is not a complete steps 1–5 proof: no live-UI task ID or progress by default; the comparison with an uninterrupted run is separate (`live-report.sh`); the disconnect is an API client's, not a browser's, unless `BROWSER=1`; `BROWSER_SSH` has never been run.

Local fixture checks: `cargo test --locked -p impkeeper-cli --test single_task_sequence` covers the whole sequence, the client run through a stand-in `ssh`, the missed `running` window, the missing authorization argument, a refusing provider B (one request, no retry) and a repeated invocation; with `IMPKEEPER_BROWSER_DISCONNECT=1 CHROMIUM_PATH=/usr/bin/chromium` it also covers the local headless browser (kept outside CI).

Gates on the final tree (2026-12-27, local): `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --workspace --all-targets --locked --no-fail-fast` (1629 passed, 0 failed, 0 ignored; includes `docs_links`; the browser test returns early without `IMPKEEPER_BROWSER_DISCONNECT`) and `scripts/check-commits.sh origin/master..HEAD`. The local browser variant was run separately and passed.

Not established: any live result, a real second device or SSH connection, the `BROWSER_SSH` variant, and canary absence in live model input (only the fixture provider observes request bodies). MVP items 9 and 11 stay open until the owner runs the script.
