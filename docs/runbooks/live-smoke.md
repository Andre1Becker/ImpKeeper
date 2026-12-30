# Live smoke runbook (WP03 / Round 20)

This runbook is for the owner-operated Round 20 live smoke runs. Nothing in default CI or in an agent session executes a live provider call. The transport, command and experimental subscription routes are fixture-tested; every real run is a separate, explicit, owner-executed live-evidence step with the recorded ceilings in [Round 20](../round-20-decisions.md).

## Scope and ceilings

- Authorized routes ([Round 20](../round-20-decisions.md) Q264, extended by [Round 30](../round-30-decisions.md) Q338): the OpenAI subscription, the Anthropic subscription, a DeepSeek API key and a Mistral API key (MVP provider B). The command supports the official API-key adapters (`openai`, `anthropic`, `gemini`, `mistral`, `kimi`, `deepseek`) for API-key routes and the experimental subscription routes (`openai`, `anthropic`, `gemini`) introduced under [ADR 0009](../adr/0009-experimental-harness-oauth.md), [ADR 0082](../adr/0082-wp03-subscription-oauth-routes.md) and [ADR 0083](../adr/0083-wp03-gemini-antigravity-cloudcode-inference.md) (live-smoke contract version 4). The Gemini / Antigravity subscription route implements sign-in, token store, refresh and the Cloud Code inference adapter (project discovery through `loadCodeAssist` plus the wrapped SSE `v1internal:streamGenerateContent?alt=sse` call). The Gemini route is not among the Q264 authorized live routes: a live run requires explicit owner authorization under the same plan-quota, one-run-per-UTC-day and no-paid-fallback rules.
- API-key routes (Q262–Q263, Q269): **10 billing-currency units total, 2 per run, abort at 80 %** (so 8 total and 1.6 per run). The currency is the route's billing currency; no euro ceiling was ever set and there is no currency conversion.
- Subscription/OAuth routes: plan quota only, at most **10** runs per UTC day per route ([Round 21](../round-21-decisions.md) Q270, raised from 1 for development), no separate spend cap and no paid fallback. They are experimental harness-emulation routes: visible experimental label, explicit per-provider/per-account opt-in on every invocation (`--experimental-opt-in`), recorded restricted/experimental permission status, and no fallback to an API-key or paid route if the provider blocks the route (`subscription_route_unavailable`).
- One smoke request per run: the fixed prompt `Reply with the single word: ok`, text output, `stream = true`, at most 16 output tokens by default (bounded 1–64).

## Local data outside the repository

Keep all live-test data outside the tracked tree, for example under the Hermes profile directory:

```sh
mkdir -p /home/andre/.hermes/profiles/impkeeper/live-smoke
LEDGER=/home/andre/.hermes/profiles/impkeeper/live-smoke/live-smoke-ledger.json
TOKEN_STORE=/home/andre/.hermes/profiles/impkeeper/live-smoke/subscription-tokens.json
```

- Never commit the ledger or the token store and never edit them by hand; the commands validate both fail-closed and write atomically.
- The token store is created with mode `0600`; a file readable by group/others is refused with `subscription_token_store_insecure` (fix with `chmod 600 "$TOKEN_STORE"`).
- The token store holds only the OAuth token entries (`access_token`, `refresh_token`, expiry, opt-in, timestamp); the ledger holds only route spend/dates and run records. Neither contains the prompt or response text.

## Before the first API-key run

1. Build the CLI locally: `cargo build --locked -p impkeeper-cli`.
2. Choose the ledger path **outside the tracked tree**, for example `target/live-smoke/live-smoke-ledger.json` (`/target/` is git-ignored). Never commit the ledger or edit it by hand; the command validates it fail-closed and writes it atomically.
3. Confirm the model id and the model's current public price list from the provider. Record the price snapshot values and the date/source you took them from. The DeepSeek example below is the [snapshot confirmed on 2026-12-26](../packages/evidence/WP03/evidence-10.md#price-snapshot-confirmation--2026-12-26-owner-confirmed-deepseek-flash-only) and applies to `deepseek-flash` only:

   ```sh
   export IMPKEEPER_SMOKE_MODEL="deepseek-flash"
   export IMPKEEPER_SMOKE_INPUT_PRICE="0.30"   # per million input tokens, peak, cache miss
   export IMPKEEPER_SMOKE_OUTPUT_PRICE="1.20"  # per million output tokens, peak
   export IMPKEEPER_SMOKE_CURRENCY="USD"       # billing currency of the route
   ```

4. Export the route policy. The example is the DeepSeek API-key route with the Round 20 ceilings; adjust `currency` to the provider's billing currency but never raise `total` above 10 or `per_run` above 2:

   ```sh
   export IMPKEEPER_ALLOW_LIVE_CALLS=1
   export IMPKEEPER_LIVE_ROUTES='[{"provider":"deepseek","account_id":"deepseek-api","mode":"api_key","total":{"amount":10,"currency":"USD"},"per_run":{"amount":2,"currency":"USD"}}]'
   ```

   The subscription rule shapes (implemented, experimental) are `{"provider":"openai","account_id":"openai-sub","mode":"subscription"}`, `{"provider":"anthropic","account_id":"anthropic-sub","mode":"subscription"}` and `{"provider":"gemini","account_id":"gemini-sub","mode":"subscription"}`. Any invalid or duplicate rule fails the whole configuration closed and authorizes nothing.

5. Load the credential into an environment variable without echoing it and without shell history. Type the value only at the silent prompt; never paste it into chat, a commit, a log or a shell argument:

   ```sh
   read -rsp "DeepSeek API key: " IMPKEEPER_LIVE_SMOKE_KEY; echo
   export IMPKEEPER_LIVE_SMOKE_KEY
   ```

   `read` only sets a shell variable; `export` is required so the `cargo run` child process sees it in its environment (otherwise the command fails with `live_credential_invalid`).

## Dry check (no call, no ledger write)

```sh
cargo run --locked -p impkeeper-cli -- live-smoke \
  --ledger target/live-smoke/live-smoke-ledger.json \
  --provider deepseek --account-id deepseek-api \
  --model "$IMPKEEPER_SMOKE_MODEL" \
  --credential-env IMPKEEPER_LIVE_SMOKE_KEY \
  --input-price-per-million "$IMPKEEPER_SMOKE_INPUT_PRICE" \
  --output-price-per-million "$IMPKEEPER_SMOKE_OUTPUT_PRICE" \
  --price-currency "$IMPKEEPER_SMOKE_CURRENCY" \
  --plan-only
```

Expected: a JSON object with `ok: true`, `plan_only: true`, `route_mode: "api_key"`, the UTC `run_date`, `total`, `per_run` and the derived `abort_thresholds` (80 % of each ceiling). No provider call happens and no ledger file is written. A refusal exits non-zero with a fixed label on stderr (`live_not_allowed`, `live_credential_invalid`, `live_pricing_missing`, `live_currency_mismatch`, `live_total_abort_threshold`, …) and writes nothing.

## The single live run

Remove `--plan-only` from the same command and run it once. It prints one JSON line with the fixed key set:

- `ok: true` and `outcome: "completed"` for a completed smoke call;
- token counts, `cost: {amount, currency}` from measured tokens × the supplied price snapshot, `aborted_at_threshold` (true when the cost reached the per-run or total 80 % threshold), `total_spent` for the route, `paid_fallback_authorized: false` and `failure_kind` (`null` on a completed run, else the fixed failure label of the failed call, e.g. `auth_expired`, `auth_revoked`, `invalid_request`, `server_error`, `malformed`);
- exit status 0 when a run record was written (completed or failed); a provider failure is recorded as `outcome: "failed"` (no spend for an API-key run without measured cost; the `cost_unknown` latch then denies further runs until the ledger is reviewed). A refusal the provider returns with an HTTP 4xx status (`rate_limited`, `quota_exhausted`, `auth_expired`, `auth_revoked`, `invalid_request` with no usage) is recorded as `failed` but does not latch. After checking the provider's usage records, clear a latch with `impkeeper live-smoke-review --ledger "$LEDGER" --provider <id> --account-id <id> --confirm-no-charge`; never edit the ledger by hand.

## Experimental subscription routes (OpenAI Codex / Anthropic Claude Code / Gemini Antigravity)

The subscription routes use a local token store outside the tracked tree (`$TOKEN_STORE`, mode 0600) instead of a credential environment variable, and require an explicit per-invocation opt-in. The public OAuth client configuration is resolved the same way the harness apps obtain it, in a fixed chain: first a non-empty named environment variable override (`IMPKEEPER_SUBSCRIPTION_CLIENT_ID`, or any name passed to `--client-id-env`), else the owner's local client config file outside the repository (`IMPKEEPER_OAUTH_CLIENT_CONFIG`, default `~/.config/impkeeper/oauth-clients.json` or `~/.hermes/profiles/impkeeper/live-smoke/oauth-clients.json`, mode 0600), else the public client configuration discovered in the locally installed application sources (`~/.hermes/hermes-agent/hermes_cli/auth_constants.py`, `~/.hermes/hermes-agent/agent/anthropic_credentials.py`, and `OAuthProvider.kt` of a TokenApp checkout when `IMPKEEPER_OAUTH_DISCOVERY_ROOTS` lists it), else the embedded public default. OpenAI Codex (`app_EMoamEEZ73f0CkXaXp7hrann`) and Anthropic Claude Code (`9d1c250a-e61b-44d9-88ed-5944d1962f5e`) have embedded public defaults. The Gemini / Antigravity route has no embedded client configuration: the public Google Antigravity client id and its public installed-app client secret stay out of the repository and are read from the local client config file (or a locally configured TokenApp checkout / override); without one the route fails closed with `subscription_client_id_unavailable`. Local client config file template (create it outside the repository, mode 0600; fill `client_id` and `client_secret` from the local Antigravity/TokenApp app configuration):

```json
{"version":1,"clients":{"gemini":{"client_id":"<public Antigravity client id>","client_secret":"<public installed-app client secret>"}}}
```

Inspect which value and source would be used (prints no secret material):

```sh
cargo run --locked -p impkeeper-cli -- subscription-client-id --provider gemini
IMPKEEPER_OAUTH_DISCOVERY_ROOTS=/path/to/TokenAppMobile \
  cargo run --locked -p impkeeper-cli -- subscription-client-id --provider gemini
```

```sh
export IMPKEEPER_ALLOW_LIVE_CALLS=1
export IMPKEEPER_LIVE_ROUTES='[{"provider":"openai","account_id":"openai-sub","mode":"subscription"},{"provider":"anthropic","account_id":"anthropic-sub","mode":"subscription"},{"provider":"gemini","account_id":"gemini-sub","mode":"subscription"}]'
```

1. OpenAI Codex device-code login (prints the verification URL `https://auth.openai.com/codex/device` and a user code on stderr; complete the sign-in in the browser):

   ```sh
   cargo run --locked -p impkeeper-cli -- subscription-auth \
     --provider openai --account-id openai-sub \
     --token-store "$TOKEN_STORE"
   ```

2. Anthropic Claude Code setup-token import (obtain a setup token with the Claude Code CLI in your own shell; enter it only at the silent prompt):

   ```sh
   read -rsp "Claude Code setup token: " CLAUDE_CODE_OAUTH_TOKEN; echo
   export CLAUDE_CODE_OAUTH_TOKEN
   cargo run --locked -p impkeeper-cli -- subscription-auth \
     --provider anthropic --account-id anthropic-sub \
     --token-store "$TOKEN_STORE" \
     --token-env CLAUDE_CODE_OAUTH_TOKEN
   ```

   Console API keys (`sk-ant-api*` etc.) are refused with `subscription_token_invalid` on this route; use the API-key route for those.

3. Gemini / Antigravity loopback PKCE login (binds `127.0.0.1:51121`, prints the Google authorize URL on stderr; open it in a browser on the same machine and approve — the command receives the redirect, validates `state`, exchanges the code with the public installed-app client secret from the resolved client configuration and stores the tokens):

   ```sh
   cargo run --locked -p impkeeper-cli -- subscription-auth \
     --provider gemini --account-id gemini-sub \
     --token-store "$TOKEN_STORE"
   ```

4. Dry check (no call, no refresh, no ledger or store write):

   ```sh
   cargo run --locked -p impkeeper-cli -- live-smoke \
     --ledger "$LEDGER" --provider openai --account-id openai-sub \
     --model gpt-6.2-sol \
     --token-store "$TOKEN_STORE" --experimental-opt-in \
     --plan-only
   ```

   The plan prints `route_mode: "subscription"`, `route_class: "experimental"`, `experimental: true` and `null` monetary ceilings. The same command with `--provider anthropic --account-id anthropic-sub --model <claude-model>` checks the Anthropic route. Pick a model id the account's subscription serves: for the Codex route a model from the account's Codex catalog (e.g. `gpt-6.2-sol` or `gpt-6.3-astra`; `gpt-5-codex` is no longer served), for Anthropic e.g. `claude-sonnet-4-6` or `claude-sonnet-4-5-20250929`.

5. The single live run: the same command without `--plan-only`. When the stored token is at or inside the 120-second expiry window the command refreshes once before the smoke call (using the resolved public client id, or the optional `--client-id-env` override when set) and persists the rotated tokens in the token store before recording the run. Outcome fields: `route_mode: "subscription"`, `route_class: "experimental"`, `experimental: true`, `plan_quota_used: true`, `cost: null`, `paid_fallback_authorized: false`, `aborted_at_threshold: false` and `failure_kind` (`null` on success, else the fixed failure label such as `auth_expired`, `auth_revoked`, `invalid_request`, `server_error` or `malformed`). The eleventh run on the same UTC day is refused with `live_subscription_daily_cap`; a revoked/rejected refresh returns `subscription_auth_revoked` and writes nothing (re-authenticate with `subscription-auth` before retrying). For the Gemini / Antigravity route the run first performs one `loadCodeAssist` project-discovery request and then the single wrapped-SSE Cloud Code smoke call; a discovery refusal (`subscription_project_unavailable`, `subscription_auth_revoked`, `subscription_route_unavailable`, `subscription_oauth_invalid` or `subscription_transport_error`) writes no ledger record, while a failed provider call is recorded as `failed` and consumes the UTC day slot.

## Seed a live provider route for `run` and `serve`

Seed both providers into **one shared set of stores** for a version-2 `run`/`serve` route. These commands do not call either provider. Run them in Bash on the operator host, outside the repository, with `jq` installed. Replace the quoted placeholders before running; use a new directory you control. `approved-secret-manager read` is a placeholder for your approved secret-manager command: it must write just the selected secret (optionally with one trailing newline) to stdout. Only the item locator goes on argv, never the secret. Disable shell tracing first.

1. Prepare the owner-only directory and publish a new passphrase file without clobbering an existing one. The secret-manager command must succeed before the passphrase is published. Do not retry initialization by replacing a passphrase; an existing vault must keep its matching passphrase.

   ```bash
   set +x
   set -euo pipefail
   umask 077
   ROUTE="$HOME/.local/share/impkeeper/live-route"
   mkdir -p -- "$ROUTE"
   chmod 700 -- "$ROUTE"
   ROUTE=$(cd -- "$ROUTE" && pwd -P)
   V="$ROUTE/provider.vault"
   P="$ROUTE/vault.passphrase"
   A="$ROUTE/operator-audit.sqlite"
   C="$ROUTE/capability.sqlite"
   G="$ROUTE/grants.sqlite"
   PROJECT='project-a'
   (
     tmp=$(mktemp -- "$ROUTE/.passphrase.XXXXXX")
     trap 'rm -f -- "$tmp"' EXIT
     approved-secret-manager read 'impkeeper/vault-passphrase' > "$tmp"
     test -s "$tmp"
     ln -T -- "$tmp" "$P"
   )
   impkeeper vault init --vault-file "$V" --passphrase-file "$P" --audit-db "$A" --actor owner
   ```

2. Store both keys. A terminal is refused, and a producer must never be piped straight into `vault put`: end-of-input does not tell the CLI whether the producer succeeded, so a producer that prints a valid-looking prefix and then exits nonzero would still have that prefix stored. Instead stage each key in an owner-only file inside a private `mktemp -d` directory (umask 077), check the producer's exit status first, run `vault put` with the staged file as redirected stdin only on success, then remove the staging directory on every path, including a failing `vault put` (the function stays safe under `set -euo pipefail`). Removal is plain deletion, not secure erasure: the key may remain recoverable from the underlying storage, so use a protected local filesystem. Never put a secret in an argument, shell variable, environment variable or note. If a step fails, inspect `vault list` before trying again. Use `--replace` only for intentional rotation. The regression `documented_staged_procedure_stores_nothing_when_the_producer_fails` runs this exact function against a synthetic failing producer.

   ```bash
   stage_put() { # usage: stage_put <secret-manager-name> <credential-ref> <label>
     local stage rc
     stage=$(mktemp -d -- "$ROUTE/.stage.XXXXXX") || return 1
     chmod 700 -- "$stage" || { rm -rf -- "$stage"; return 1; }
     if ! approved-secret-manager read "$1" > "$stage/key"; then
       rm -rf -- "$stage"
       echo 'secret producer failed; nothing stored' >&2
       return 1
     fi
     if ! test -s "$stage/key"; then
       rm -rf -- "$stage"
       echo 'secret producer returned nothing; nothing stored' >&2
       return 1
     fi
     rc=0
     impkeeper vault put --vault-file "$V" --passphrase-file "$P" --audit-db "$A" --actor owner \
       --project "$PROJECT" --credential-ref "$2" --label "$3" < "$stage/key" || rc=$?
     rm -rf -- "$stage"
     return "$rc"
   }
   stage_put 'impkeeper/deepseek-api-key' deepseek-key 'DeepSeek API key'
   stage_put 'impkeeper/mistral-api-key' mistral-key 'Mistral API key'
   impkeeper vault list --vault-file "$V" --passphrase-file "$P"
   ```

3. Use the actual model ids/version labels for the two providers. Reuse these exact values in the route file below. Keep the registry’s default rollback journaling; `provider-consent list` refuses WAL mode rather than creating sidecars. Mistral is provider B ([Round 30](../round-30-decisions.md) Q338). Give the base URLs without `/v1`: the route appends `/v1/chat/completions` itself.

   ```bash
   DEEPSEEK_MODEL='<deepseek-model-id>'
   DEEPSEEK_VERSION='<deepseek-model-version>'
   MISTRAL_MODEL='<mistral-model-id>'
   MISTRAL_VERSION='<mistral-model-version>'
   DEEPSEEK_BASE='https://api.deepseek.com'
   MISTRAL_BASE='https://api.mistral.ai'
   for action in catalog grant; do
     impkeeper provider-consent "$action" --capability-db "$C" --audit-db "$A" \
       --account-id deepseek-api --model "$DEEPSEEK_MODEL" --model-version "$DEEPSEEK_VERSION" \
       --actor owner --note 'DeepSeek operator seeding'
     impkeeper provider-consent "$action" --capability-db "$C" --audit-db "$A" \
       --account-id mistral-api --model "$MISTRAL_MODEL" --model-version "$MISTRAL_VERSION" \
       --actor owner --note 'Mistral operator seeding'
   done
   impkeeper provider-consent list --capability-db "$C"
   ```

   Then record each route's terms. Without a profile, `run` and `serve` block project data with `disclosure_confidential_<field>` ([ADR 0195](../adr/0195-wp02-data-class-disclosure-gate.md)); `live-smoke` itself sends only its built-in prompt. Fill in what you read in the provider's current terms, never a guess; omit an option you could not source. Project data needs `training_use = none`.

   ```bash
   impkeeper provider-consent disclose --capability-db "$C" --audit-db "$A" \
     --account-id deepseek-api --model "$DEEPSEEK_MODEL" --model-version "$DEEPSEEK_VERSION" \
     --actor owner --note 'DeepSeek terms' --region '<region>' --retention '<retention>' \
     --training-use '<none|used>' --source '<where read>' --source-date '<YYYY-MM-DD>'
   # Repeat for mistral-api with its own sourced values.
   ```

4. Add both durable broker grants. The grant host must match the corresponding base URL in step 3. HTTPS routing checks the hostname against both host fields. `--project` on `run`/`serve` must equal `$PROJECT`.

   ```bash
   set -C  # Do not overwrite operator JSON files below.
   add_provider_grant() {
     local id=$1 ref=$2 host=$3
     jq -n --arg id "$id" --arg ref "$ref" --arg host "$host" --arg project "$PROJECT" '
       {id:$id, credential_ref:$ref, project_id:$project, agent:"synapbench-runner",
        tool:"provider", operation:"generate", target:{allowed_hosts:[$host],
        allowed_ports:[443], allowed_path_prefix:"/", allowed_resolved_ips:[$host]},
        task_id:null, workflow:null, expires_at:null, one_time:false, approval_id:null,
        created_at:0, revoked:false, consumed:false}' > "$ROUTE/$id.json"
     impkeeper broker-grant --store "$G" --audit-db "$A" --add "$ROUTE/$id.json"
   }
   add_provider_grant grant-deepseek deepseek-key api.deepseek.com
   add_provider_grant grant-mistral mistral-key api.mistral.ai
   impkeeper broker-grant --store "$G" --audit-db "$A" --list
   ```

5. Write the [version-2 route file](../contracts/runner-failover-contracts.md#cli-operator-failover-route). The fallback inherits the primary vault, passphrase, registry, grant store and broker audit DB. Catalog, consent and grants do **not** authorize billed fallback: keep `paid_fallback_authorized: false` unless the owner separately authorizes paid fallback under the applicable policy and budget.

   ```bash
   jq -n --arg v "$V" --arg p "$P" --arg a "$A" --arg c "$C" --arg g "$G" \
     --arg abase "$DEEPSEEK_BASE" --arg amodel "$DEEPSEEK_MODEL" --arg av "$DEEPSEEK_VERSION" \
     --arg bbase "$MISTRAL_BASE" --arg bmodel "$MISTRAL_MODEL" --arg bv "$MISTRAL_VERSION" '
     {version:2, provider:"openai_compatible", base_url:$abase, model:$amodel, model_version:$av,
      account_id:"deepseek-api", credential_ref:"deepseek-key", vault_file:$v,
      vault_passphrase_file:$p, grant_store_file:$g, broker_audit_db:$a, capability_db:$c,
      failover:{paid_fallback_authorized:false, routes:[{base_url:$bbase, model:$bmodel,
        model_version:$bv, account_id:"mistral-api", credential_ref:"mistral-key", fallback_billed:true}]}}' \
     > "$ROUTE/route-v2.json"
   impkeeper audit-verify --db "$A"
   ```

Use `--provider-route "$ROUTE/route-v2.json"` only for a separately authorized owner-run `run`/`serve` invocation; keep its orchestrator database distinct from the seeding stores and bootstrap that database's setup record first (below). `provider-consent revoke` with the corresponding account, model and version records `declined`; the primary route then refuses a new run with `consent_required` before connecting. The audit rows show intent, not completed seeding. If a command reports failure or durability uncertainty after audit admission, reconcile with `vault list`, `provider-consent list` and `broker-grant --list` before retrying. Existing service processes may have loaded a previous vault snapshot or failover configuration; restart before relying on changed seeding state.

### Bootstrap the run/serve state database (beta S1)

`run` and `serve` claim no task and the registry creates no record until the operator state database has an activated setup record ([setup manifest bootstrap](setup-bootstrap.md)). The manifest records the seeded vault `$V` and passphrase file `$P` from step 1 and issues its own owner token file (or takes over an existing valid one). It has **no `[provider]` section**: the seeded route file, credential, consent, broker grant, CA certificate and vault stay untouched (setup writes a route only from a provider section). Prepare the project root first (`mkdir -p ~/impkeeper && cp -r fixtures/mvp/project-a ~/impkeeper/project-a` for the fixture project) or adjust the manifest root and the `--project-root` argument together.

```bash
set -C
STATE="$HOME/.local/share/impkeeper/live-state"
mkdir -p -- "$STATE"
chmod 700 -- "$STATE"
cat > "$STATE/setup.toml" <<EOF
version = 1
deployment_mode = "headless"
activate = true

[owner_authentication]
enrollment_token_file = "$STATE/owner.token"

[vault]
file = "$V"
passphrase_file = "$P"
unlock_mode = "manual"

[[agent_profiles]]
name = "Helper"

[[projects]]
name = "Project A"
root = "$HOME/impkeeper/project-a"
policy_preset = "standard"
agent_profile = "helper"
EOF
impkeeper setup --manifest "$STATE/setup.toml" \
  --db "$STATE/orchestrator.sqlite" \
  --audit-db "$STATE/setup-audit.db" > "$STATE/setup.json"
impkeeper setup status --db "$STATE/orchestrator.sqlite"
```

The `--project` of the `run`/`serve` invocation must equal the manifest project slug (`project-a` here), and its `--project-root` must be the manifest project root (`$HOME/impkeeper/project-a`; adjust both for another layout). `setup status` reports `activated`; a repeat setup is refused as `already_activated`. An existing pre-S1 orchestrator database adopts with the same manifest matching its stored profile/project entries (same slug, name, root, `policy_preset`, `agent_profile`) and the seeded vault/passphrase; it keeps its tasks and events and does not replace the route, vault or certificates. A differing stored entry, wrong passphrase or invalid token is refused (`setup_conflict`, `setup_invalid: vault`, `invalid_path`), not bypassed.

## Stop and abort rules

- Stop immediately at the 80 % thresholds (8 total, 1.6 per run) or when the command reports `live_total_abort_threshold`, `live_ceiling_reached`, `live_cost_unknown` or `over_limit`. Do not raise or edit ceilings, do not delete the ledger to continue, clear `live_cost_unknown` only with `live-smoke-review` after checking the provider usage and never while a `live-smoke` run is in progress, and do not pursue paid fallback.
- At most 10 runs per UTC day per subscription route (Round 21 Q270); never run in default CI, tests or an automated agent turn.
- If a credential or token was exposed (terminal scrollback, log, chat), rotate it at the provider first and re-run `subscription-auth`.

## After the run

1. Keep the ledger and token store under the local data directory outside the repository (never commit them).
2. Record in the WP03 brief result: the date/time (UTC), provider, account id, model, route mode, the JSON output (including `failure_kind` for a failed run), the price snapshot with its source/date (API-key routes), the plan-quota use (subscription routes) and the ledger `total_spent` after the run. Label it as **live evidence**, separate from the fixture-only transport evidence.
3. `unset IMPKEEPER_LIVE_SMOKE_KEY IMPKEEPER_SUBSCRIPTION_CLIENT_ID CLAUDE_CODE_OAUTH_TOKEN` and close the shell when finished.
4. The MVP second-device demonstration, the fresh independent agent review, the owner manual accessibility checks and Gate B/C/D closures stay separate evidence-gated steps; a live smoke run alone closes no package or gate.

## Current limitations (carried forward)

- The subscription routes (OpenAI Codex device-code login, Anthropic Claude Code setup-token import, Gemini / Antigravity loopback PKCE login) are experimental harness-emulation routes (ADR 0009, Round 20 Q265); the Google client configuration is not stored in the repository and comes from the local client config file outside the tracked tree; their live provider acceptance, token refresh/revocation at the provider and provider-block behavior are unverified until the owner-executed runs. Anthropic still uses the external `claude setup-token`/credentials token imported from a named environment variable. The Gemini / Antigravity Cloud Code inference adapter is implemented fixture-tested (discovery plus wrapped-SSE smoke call), but real wire acceptance, model catalog discovery (`fetchAvailableModels`) and thinking/effort routing stay unverified/carried forward. A discovery block returns `subscription_route_unavailable`; there is no paid fallback.
- Non-streaming response parsing and mid-stream abort inside one streaming response stay carried forward.
- No custom base URL or proxy; the command uses the adapter's official HTTPS endpoint only.
