# Setup manifest bootstrap (beta S1)

Manual and unattended first-run bootstrap of an ImpKeeper installation: write a version 1 [setup manifest](../contracts/setup-contracts.md#manifest), run `impkeeper setup`, and keep the durable setup record activated before `impkeeper run` or `impkeeper serve` claims tasks, and before `project new`/`profile new` create registry records. The same command, manifest and setup record cover the terminal wizard and the manifest; see the [setup contracts](../contracts/setup-contracts.md) for validation, resume, audit and the provider section.

## Fresh installation

`impkeeper setup --manifest <file.toml> --db <state.sqlite> --audit-db <audit.db>` binds deployment mode, owner token, vault, agent profile and project, then activates the record (`activate = true`) and runs the read-only closing doctor. It prints JSON and makes no provider request. `--dry-run` validates and prints the plan without writing.

- Create the passphrase file for a new vault first, mode `0600`, outside the repository; the manifest names it, never embeds its value (a manifest containing the passphrase, the token or a provider key is `secret_in_manifest`). For a synthetic fixture installation:

```bash
python3 -c 'import secrets; print(secrets.token_hex(32))' > "$CONFIG/vault.pass"
chmod 600 "$CONFIG/vault.pass"
```

For a real installation, provision it with your approved secret manager as in the [live smoke seeding procedure](live-smoke.md#seed-a-live-provider-route-for-run-and-serve).

- Manifest with absolute paths (the manifest file is data; no secret value goes in it). The token file may already exist and be valid (setup takes it over without replacing it) or absent (setup issues it mode `0600`); an existing vault is taken over only when the passphrase file unlocks it in `manual` mode, otherwise setup initializes a new vault at `file`:

```bash
cat > "$CONFIG/setup.toml" <<EOF
version = 1
deployment_mode = "headless"
activate = true

[owner_authentication]
enrollment_token_file = "$HOME/.config/impkeeper/enroll.token"

[vault]
file = "$HOME/.local/share/impkeeper/vault.bin"
passphrase_file = "$HOME/.config/impkeeper/vault.pass"
unlock_mode = "manual"

[[agent_profiles]]
name = "Helper"

[[projects]]
name = "Project A"
root = "$HOME/impkeeper/project-a"
policy_preset = "standard"
agent_profile = "helper"
EOF
impkeeper setup --manifest "$CONFIG/setup.toml" \
  --db "$HOME/.local/share/impkeeper/service.sqlite" \
  --audit-db "$HOME/.local/share/impkeeper/audit.db" > "$CONFIG/setup.json"
impkeeper setup status --db "$HOME/.local/share/impkeeper/service.sqlite"
```

What `setup` prints is the activated record (`state: "activated"`, five steps); `setup status` shows the same state read-only. An interrupted run resumes with the same manifest; a completed installation refuses a repeat with `already_activated`. There is no reset or edit command.

## Existing installation and provisioned routes

A pre-setup installation is adopted with the **same manifest and matching existing configuration**, not a bypass: point `[vault]` at its existing vault and passphrase file, `[owner_authentication]` at its existing valid token file (or a new one), and list the agent profile and project entries with the same slug, name, root, `policy_preset` and `agent_profile` the state database already stores. Setup validates and takes over the existing token and vault, creates missing registry entries and writes the activated record without replacing task or event data. A differing stored profile/project, wrong passphrase or invalid token is refused (`setup_conflict: ...`, `setup_invalid: vault`, `invalid_path: ...`).

- **Use no `[provider]` section when a standalone route is already provisioned.** A `serve`/`run --provider-route <route.json>` installation already owns its route file, vault credential, consent, broker grant and CA certificate; the manifest without `[provider]` leaves all of them untouched, and also leaves TLS certificates alone (setup does not manage them). Adding `[provider]` would instead seed a new `openai_compatible` route and its stores; see [Provider section](../contracts/setup-contracts.md#provider-section).
- Omitting `[privacy]` and `[budget]` records the restrictive defaults and writes no route-scope rows; setup enables no telemetry, registration or external channel and makes no provider call. With no `[provider]` section the result carries `no_route_reason: "no_provider_section"`; a loopback `serve --base-url ...` trio or an existing `--provider-route` remains the task route.
- Run the manifest once against the state database the service or runner will use, with a separate audit database (`--audit-db` cannot equal the state database). If the database is already activated, `setup status` reports `activated` and a repeat setup is refused as `already_activated`.

## Browser resume with a separate service enrollment token

The live setup view resumes a partial record through the guarded product API writes on a `serve --api-write`. A service's own files are refused as setup inputs: a draft whose `enrollment_token_file` names the running service's `--api-enrollment-token-file` is refused `invalid_path: enrollment_token_file`, so a service started with the setup-issued `owner.token` cannot resume that setup over the API. The supported browser pairing keeps the two files separate:

1. Let the setup manifest name the setup-issued `owner.token` (issued by the `owner_authentication` step or taken over when it already exists).
2. Issue a separate one-time enrollment token for the browser and start the service with it: `impkeeper enrollment issue --token-file "$RUN/browser.token"` and `impkeeper serve ... --api-enrollment-token-file "$RUN/browser.token" --api-write --api-ui-dir <built web bundle>`.
3. Open `/?live=1&project=<project slug>`, paste the token from `impkeeper enrollment show --token-file "$RUN/browser.token"` once, and choose `Resume setup`. The wizard prefills `local`, `owner.token`, `vault.bin` and `vault.pass`; recorded mode and file paths cannot be read back over the API, so enter the same values as the manifest (relative paths resolve beside the state database directory). Then review, write each missing step after its confirmation and activate.

The refusal rules, token ownership and permission checks and redaction are unchanged; do not point the draft at the service's own token file. The CLI can always resume the same record instead (`impkeeper setup --manifest ... --db ... --audit-db ...`).

The fixture check `scripts/setup-resume-browser-check.mjs` (run by CI `checks`) exercises this pairing in a real Chromium against a loopback `serve` on a CLI-created partial record.

## Repository wrappers

The shared helper `scripts/mvp/setup-bootstrap.sh` writes the version 1 manifest (without `[provider]`) and runs `setup`:

```bash
bash scripts/mvp/setup-bootstrap.sh \
  --bin "$BIN" --db "$RUN/orchestrator.sqlite" --audit-db "$RUN/audit.db" \
  --token-file "$RUN/enroll.token" --route-file "$RUN/route.json" \
  --project project-a --project-name "Project A" --project-root "$RUN/project-a" \
  --manifest "$RUN/setup.toml"
```

`--route-file` reuses the run-local route copy's `vault_file` and `vault_passphrase_file` (copies, with the source route and stores read-only); for a loopback fixture run without a route, pass `--vault-file`, `--passphrase-file` and `--create-passphrase` to create a fresh synthetic passphrase. `--dry-run` prints the setup plan. The helper is used by `scripts/mvp/single-task.sh`, `scripts/mvp/live-controls.sh`, `scripts/mvp/live-restart-run.sh`, `scripts/mvp/live-remote.sh`, `scripts/mvp/live-browser-remote.mjs`, `scripts/live-browser-check.mjs`, `scripts/mvp/live-isolation.sh` and `scripts/mvp/live-report.sh`.

The isolation wrapper activates only the run database, not the database paths in its cross-project refusal probes. The report wrapper activates only a new `--with-reference` database. A finished source or provided reference stays read-only. Repeated helper invocations never replace a different manifest; preview requires an existing passphrase file and persists no manifest.

## Proven by

Local fixture checks only (no provider call, paid spend, network egress or live evidence): `scripts/mvp/setup-bootstrap.sh --dry-run`, fresh activation, repeat refusal (`already_activated`), takeover of an existing vault/passphrase/token and a standalone route file with their files unchanged, mismatched-passphrase refusal (`setup_invalid: vault`), and real `impkeeper run`/`serve` on the activated loopback fixture database with `no_route_reason: "no_provider_section"`. Record the slice results in the [WP01 setup evidence](../packages/evidence/WP01/records-03.md).
