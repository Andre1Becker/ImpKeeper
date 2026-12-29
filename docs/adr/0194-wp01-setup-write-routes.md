# ADR 0194 — Setup writes over the product API run the CLI setup plan

- Status: accepted (standing owner approval)
- Decision scope: WP01/WP13 beta S5; product API contract 26

## Context

The setup steps, their validation and their audit entries live in the `impkeeper` binary and use its `vault`, registry, consent and broker-grant command paths. The product API has to offer the same steps to a later UI wizard without a second implementation.

## Decision

- The security crate defines a `ProductSetupSource` boundary and the routes; the binary implements it over the CLI's `Plan` and attaches it to the write-capable `serve`, like the conversation source. No setup logic moves or is copied.
- Every request carries the whole draft in the manifest's shape and is validated as a manifest. A step write then applies only the named step, which must be the first missing one.
- The record revision is the number of recorded steps. Steps are append-only and activation is final, so it needs no column or migration.
- Writes hold the CLI's `<db>.setup-lock`; revision and order are checked under it.
- Secrets stay file references. Refusals are mapped to a closed set of labels; anything else is `source_unavailable`.
- Relative draft paths are relative to the state database's directory. The service's own files are added to the paths no project root may reach, and `credential_file`, `passphrase_file` and `enrollment_token_file` may not name one of them (compared with links resolved; `invalid_path: <field>`).
- A review reads the named secret files and unlocks an existing vault, so it is audited like a write.

## Consequences

- A client cannot write an early step before the whole draft is complete and valid.
- An owner session can name server files: the service reads the passphrase and credential files and creates the token, vault and route files, under the CLI's ownership and no-replace rules.
- Apart from the service's own files, a remote owner can name any owner-only single-line file of the service user as `credential_file` together with a `base_url` of their choice: its content is stored as the provider credential and is sent to that host once an operator runs the generated route.
- Refusals are file oracles, as in the CLI but now reachable remotely: `vault_file` and `enrollment_token_file` answer differently for an absent and an existing invalid path, and `ca_certificate_file` reads any readable regular file without a size bound and reveals whether it is PEM.
- A service started with a file the setup draft names, such as the setup-issued `owner.token` or the passphrase file of its `--provider-route`, refuses that draft (`invalid_path: <field>`). It fails closed; resume with a separately paired service or the CLI.
- Vault creation runs on the request thread.

## Alternatives rejected

- Per-step request shapes with their own validation: two rule sets for one record.
- Moving the plan into a library crate: it pulls the vault, consent and grant commands with it, with no second consumer outside the service.
- A revision column: the step count already is one.
