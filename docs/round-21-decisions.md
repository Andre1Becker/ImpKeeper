# Round 21 — Subscription live-smoke daily cap amendment

On 2026-12-21 the owner amended the Round 20 Q263 subscription/OAuth live-test daily cap during development: the fixed cap of one live smoke run per UTC day per subscription route was raised to 10. The amendment changes only the daily run counter; the plan-quota-only accounting, the absence of any paid fallback and the fixed one-request-per-run smoke prompt stay unchanged. No live test, spend, package closure or gate exit is authorized or performed by this round.

| Question | Source | Decision |
|---|---|---|
| Q270 | Owner decision (chat 2026-12-21, after the Q263 one-run-per-UTC-day cap was explained: "Achso, ja das macht bei der Entwicklung wenig Sinn. Erhöhe den counter auf etwas sinnvolles, vielleicht 10 oderso") | The subscription/OAuth live smoke daily cap (`SUBSCRIPTION_MAX_RUNS_PER_DAY`, label `live_subscription_daily_cap`) is raised from 1 to **10 live smoke runs per UTC day per route**. The cap stays fixed and fail-closed in the contract; it remains a development-stage limit that bounds plan-quota consumption and is not a spending authorization. The per-route date list in the ledger records each run date up to the new cap (non-decreasing, at most 10 entries per UTC date, 640 entries per route); runs recorded under the old cap stay in the ledger and count against their UTC date. |

## Amendments and boundaries

- Amends [Round 20](round-20-decisions.md) Q263 for the subscription/OAuth daily cap only; the API-key ceilings (10 billing-currency units total, 2 per run, abort at 80 %, currency-neutral) are unchanged.
- Recorded as live-smoke contract version 6 (`LIVE_SMOKE_CONTRACT_VERSION = 6`) in [live-smoke contracts](contracts/live-smoke-contracts.md).
- No live provider call, credential use, paid spend, remote deployment, schedule or default-CI network call is performed by this round.

## Planned checks (not results)

- A route with fewer than 10 recorded runs on the current UTC date is authorized; the eleventh run on the same UTC date is refused with `live_subscription_daily_cap` without a provider request or write; the next UTC date is authorized again.
- The ledger accepts non-decreasing run dates with at most 10 entries per UTC date and rejects more than 10 entries on one UTC date or decreasing dates with `live_ledger_invalid`; existing ledgers with unique dates load unchanged.
