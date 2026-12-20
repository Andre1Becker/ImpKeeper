# Live smoke runbook (WP03 / Round 20)

This runbook is for the owner-operated Round 20 live smoke runs. Nothing in default CI or in an agent session executes a live provider call. The transport and command are fixture-tested; every real run is a separate, explicit, owner-executed live-evidence step with the recorded ceilings in [Round 20](../round-20-decisions.md).

## Scope and ceilings

- Authorized routes ([Round 20](../round-20-decisions.md) Q264): the OpenAI subscription, the Anthropic subscription and a DeepSeek API key. This command supports the official API-key adapters only (`openai`, `anthropic`, `gemini`, `mistral`, `kimi`, `deepseek`). Subscription/OAuth routes are refused with `live_subscription_route_unavailable` until the ADR 0009 experimental harness-emulation OAuth route exists in the adapters.
- API-key routes (Q262–Q263, Q269): **10 billing-currency units total, 2 per run, abort at 80 %** (so 8 total and 1.6 per run). The currency is the route's billing currency; no euro ceiling was ever set and there is no currency conversion.
- Subscription/OAuth routes: plan quota only, at most one run per UTC day, no separate spend cap and no paid fallback.
- One smoke request per run: the fixed prompt `Reply with the single word: ok`, text output, `stream = true`, at most 16 output tokens by default (bounded 1–64).

## Before the first run

1. Build the CLI locally: `cargo build --locked -p synapbench-cli`.
2. Choose the ledger path **outside the tracked tree**, for example `target/live-smoke/live-smoke-ledger.json` (`/target/` is git-ignored). Never commit the ledger or edit it by hand; the command validates it fail-closed and writes it atomically.
3. Confirm the model id and the model's current public price list from the provider. Record the price snapshot values and the date/source you took them from:

   ```sh
   export SYNAPBENCH_SMOKE_MODEL="deepseek-chat"
   export SYNAPBENCH_SMOKE_INPUT_PRICE="0.27"   # per million input tokens, from the provider price page
   export SYNAPBENCH_SMOKE_OUTPUT_PRICE="1.10"  # per million output tokens, same page
   export SYNAPBENCH_SMOKE_CURRENCY="USD"       # billing currency of the route
   ```

4. Export the route policy. The example is the DeepSeek API-key route with the Round 20 ceilings; adjust `currency` to the provider's billing currency but never raise `total` above 10 or `per_run` above 2:

   ```sh
   export SYNAPBENCH_ALLOW_LIVE_CALLS=1
   export SYNAPBENCH_LIVE_ROUTES='[{"provider":"deepseek","account_id":"deepseek-api","mode":"api_key","total":{"amount":10,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}}]'
   ```

   The subscription rule shape (documented for later routes; the command refuses it today) is `{"provider":"openai","account_id":"openai-sub","mode":"subscription"}`. Any invalid or duplicate rule fails the whole configuration closed and authorizes nothing.
5. Load the credential into an environment variable without echoing it and without shell history. Type the value only at the silent prompt; never paste it into chat, a commit, a log or a shell argument:

   ```sh
   read -rsp "DeepSeek API key: " SYNAPBENCH_LIVE_SMOKE_KEY; echo
   export SYNAPBENCH_LIVE_SMOKE_KEY
   ```

   `read` only sets a shell variable; `export` is required so the `cargo run` child process sees it in its environment (otherwise the command fails with `live_credential_invalid`).

## Dry check (no call, no ledger write)

```sh
cargo run --locked -p synapbench-cli -- live-smoke \
  --ledger target/live-smoke/live-smoke-ledger.json \
  --provider deepseek --account-id deepseek-api \
  --model "$SYNAPBENCH_SMOKE_MODEL" \
  --credential-env SYNAPBENCH_LIVE_SMOKE_KEY \
  --input-price-per-million "$SYNAPBENCH_SMOKE_INPUT_PRICE" \
  --output-price-per-million "$SYNAPBENCH_SMOKE_OUTPUT_PRICE" \
  --price-currency "$SYNAPBENCH_SMOKE_CURRENCY" \
  --plan-only
```

Expected: a JSON object with `ok: true`, `plan_only: true`, `route_mode: "api_key"`, the UTC `run_date`, `total`, `per_run` and the derived `abort_thresholds` (80 % of each ceiling). No provider call happens and no ledger file is written. A refusal exits non-zero with a fixed label on stderr (`live_not_allowed`, `live_credential_invalid`, `live_pricing_missing`, `live_currency_mismatch`, `live_total_abort_threshold`, …) and writes nothing.

## The single live run

Remove `--plan-only` from the same command and run it once. It prints one JSON line with the fixed key set:

- `ok: true` and `outcome: "completed"` for a completed smoke call;
- token counts, `cost: {amount, currency}` from measured tokens × the supplied price snapshot, `aborted_at_threshold` (true when the cost reached the per-run or total 80 % threshold), `total_spent` for the route and `paid_fallback_authorized: false`;
- exit status 0 when a run record was written (completed or failed); a provider failure is recorded as `outcome: "failed"` (no spend for an API-key run without measured cost; the `cost_unknown` latch then denies further runs until the ledger is reviewed).

## Stop and abort rules

- Stop immediately at the 80 % thresholds (8 total, 1.6 per run) or when the command reports `live_total_abort_threshold`, `live_ceiling_reached`, `live_cost_unknown` or `over_limit`. Do not raise or edit ceilings, do not delete the ledger to continue, and do not pursue paid fallback.
- One run per UTC day per subscription route; never run in default CI, tests or an automated agent turn.
- If a credential was exposed (terminal scrollback, log, chat), rotate it at the provider first.

## After the run

1. Keep the ledger under `target/live-smoke/` (never commit it).
2. Record in the WP03 brief result: the date/time (UTC), provider, account id, model, route mode, the JSON output, the price snapshot with its source/date, and the ledger `total_spent` after the run. Label it as **live evidence**, separate from the fixture-only transport evidence.
3. `unset SYNAPBENCH_LIVE_SMOKE_KEY` and close the shell when finished.
4. The MVP second-device demonstration, the fresh independent agent review, the owner manual accessibility checks and Gate B/C/D closures stay separate evidence-gated steps; a live smoke run alone closes no package or gate.

## Current limitations (carried forward)

- Subscription/OAuth routes (OpenAI/Anthropic subscription, Q265/ADR 0009 experimental harness-emulation OAuth) are refused with `live_subscription_route_unavailable` until implemented in the adapters.
- Non-streaming response parsing and mid-stream abort inside one streaming response stay carried forward.
- No custom base URL or proxy; the command uses the adapter's official HTTPS endpoint only.
