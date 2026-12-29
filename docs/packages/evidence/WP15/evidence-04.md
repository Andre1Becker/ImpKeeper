# WP15 · Evidence 04

[Previous](evidence-03.md) · [Index](../WP15-integration-release-slices.md)

## Owner live run — single-task sequence over LAN TLS, 2026-12-27

The owner ran `scripts/mvp/single-task.sh --authorize-paid-fallback` with the API client on `agentrunner` (`172.18.0.120`, service `172.18.70.1:8443`) and reported 25 `ok` lines and no `FAIL`. Run directory `live-run/single-task` outside the repository; SHA-256 prefixes: `export.json` `d0d9c2dd9797`, `trace.json` `01f143a7c2df`.

- **Re-read from the run directory:** the one task is `completed`, the API audit holds only the client address `172.18.0.120`, and the usage report shows two attempts, two failovers, one confirmed effect and two provider-reported usage rows (532 input, 65 output tokens). Cost is `unknown`, not zero.
- **Key scan:** `impkeeper vault scan` reported `clean`, 2 credentials, 42 files, no finding. This is the live evidence for WP15 finding 5 within the [documented encodings](../../../contracts/runner-operator-contracts.md#vault-and-provider-consent-seeding-commands), for this run directory only.
- **Quota errors were injected**, not real provider quota failures.
- **Not covered:** browser disconnect during `running` (an API client disconnected), task progress in the live UI, canary absence in model input, and the comparison with an uninterrupted run. A comparison attempt against the 2026-12-26 reference failed five checks because that reference has another task ID; the nine checks on this run alone passed (`live-run/20261227T073747Z-report-AORQ`).

### Uninterrupted comparison for the single-task run

The owner ran a primary-only reference with task ID `single-task` (`live-run/single-task-reference`); `live-report.sh` first failed its difference check (`20261227T074002Z-report-yfhz`). Cause: the script counted the denied-fallback decision as a second handover and did not expect the step-0 checkpoint that API submission saves. The classification was corrected **after** seeing the live data; both rules require the specific event payloads, and the single-task fixture test now runs the comparison. Re-run by the agent on the same two run directories without a provider call: all 14 checks `ok`. Outcome, cited answer and one confirmed effect agree; handover run 532 input/65 output tokens, reference 576/58; cost `unknown`.

### Remote-browser run, 2026-12-27

The owner ran `single-task.sh` with `BROWSER=1` and `BROWSER_SSH` on `agentrunner` over LAN TLS (`live-run/single-task-browser`): 25 `ok`, 2 `FAIL`, vault scan clean. The browser session (`device-3` in the API audit) submitted the task and its UI showed it `running`; the task later completed with one confirmed read. Both `FAIL` lines are the disconnect-during-`running` check: the API client looked after the browser had closed and found `waiting_for_quota`. The stored events put creation and the quota wait one second apart, so the order of browser close and state change is **not proven** either way.

### Owner decision: no further browser-disconnect run, 2026-12-27

The owner decided that the disconnect point needs no further run: what matters is that the task completes without the browser. It rests on two live runs: the 2026-12-26 remote-browser run (`20261226T051641Z-browser-live-GJeq54`), where the browser exited with the task unfinished and the task finished without a client, and the [2026-12-27 remote-browser run](#remote-browser-run-2026-12-27), where the live UI showed it `running`. Neither run records that the browser closed while the status was exactly `running`; the two `FAIL` lines of the second run stand.

## MVP demonstration acceptance, 2026-12-27

Accepted under the standing owner approval, at the owner's request to record the acceptance ([MVP task list](../../../mvp-task-list.md) item 11). It accepts the [MVP demonstration](../../../work-plan/mvp.md#mvp-acceptance-scenario--recover-a-coding-task-remotely) **with the limits listed below**. It closes no package and no gate, and is not a release statement. Quota errors in every run were injected at the adapter boundary. No live provider call was made to write this record.

| Scenario step | What was demonstrated | Evidence |
|---|---|---|
| 1 Task in project A, project B refused | Task submitted over the API and, in a second run, from the browser, whose UI showed it `running`; project B's report and API scope refused; canaries clean in events and exports | [single-task run](#owner-live-run--single-task-sequence-over-lan-tls-2026-12-27), [remote-browser run](#remote-browser-run-2026-12-27) |
| 2 Provider A, checkpoint, close and restart | Real DeepSeek request, one confirmed read, service restart, same task resumed | [single-task run](#owner-live-run--single-task-sequence-over-lan-tls-2026-12-27) |
| 3 Quota error, handover to provider B, denied fallback | Task waited with the paid fallback denied, then completed through Mistral after authorization without a second read | [single-task run](#owner-live-run--single-task-sequence-over-lan-tls-2026-12-27) |
| 4 Second device over TLS, replay, comparison | Client on `agentrunner` replayed from its cursor to `completed`; comparison with an uninterrupted run, all checks `ok` | [comparison](#uninterrupted-comparison-for-the-single-task-run) |
| 5 Anonymous and revoked refused, browser disconnect | Refused on task read, control and event stream; task completed without the browser | [single-task run](#owner-live-run--single-task-sequence-over-lan-tls-2026-12-27), [browser reconnect](evidence-03.md#live-evidence--browser-reconnect-passed-2026-12-26), [owner decision](#owner-decision-no-further-browser-disconnect-run-2026-12-27) |

**Pass condition:** the reproducible fixture, expected answer and restart procedure are in the [runbook](../../../runbooks/mvp-demo.md). The redacted trace, export and usage report are retained outside the repository in `live-run/single-task` (SHA-256 prefixes `trace.json` `01f143a7c2df`, `export.json` `d0d9c2dd9797`, `usage.txt` `25e3e2e041a8`); the denial results are in the owner's script output and that run's API audit. Both providers have live smoke evidence ([demo-day runs](evidence-03.md#owner-live-run--both-providers-and-uninterrupted-comparison-2026-12-26)).

Limits of this acceptance:

- **Canary absence in model input is fixture-only** (former item 4). A live route records no request payload.
- **Browser close while the status was exactly `running` is not proven.** The two `FAIL` lines of the [remote-browser run](#remote-browser-run-2026-12-27) stand; the owner decided no further run is needed.
- **The steps were shown across several runs**, not one run with the browser closing during `running`.
- **The comparison rules were corrected after the live data was seen** (see the comparison section).
- **Cost is `unknown`**, not zero; no billing charge is verified.
- **Manual desktop checks are owner-reported** ([2026-12-25](evidence-03.md#owner-reported-evidence--manual-desktop-checks-2026-12-25), build without pause; no per-check notes).
- **Phone pairing** was checked with a fixture provider; revocation of the phone was [not exercised](../WP13/evidence-01.md#owner-check--phone-pairing-by-qr-code-2026-12-27).
- **Open finding 2** (quota wait on the failover target) did not reproduce and stays open ([investigation](../WP05/records-02.md#investigation-slice--failover-target-quota-wait)).

## Fix slice — atomic endpoint file in `live-remote.sh` (2026-12-27)

Scope: `scripts/mvp/live-remote.sh` and this file; no production Rust, schema or contract change; no provider call. Objective: remove the intermittent failures of `live_evidence_remote` (CI [52117945070](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52117945070), attempt 1: `EOF while parsing a value`).

Root cause: the script created `endpoint.json` and then wrote it, while the tests (and an owner's client) treat the existing path as ready. With a temporary 1 s delay between open and write, `cargo test -p impkeeper-cli --test live_evidence_remote` ran 1 passed, 4 failed; with the file written as `endpoint.json.partial` and renamed, the same delayed run passed 5 of 5. The delay is not committed, so no permanent regression test covers the ordering.
