# ADR 0213 — Live vault lock/unlock reuses the WP02 broker vault behind an owner-only product API control surface

- Status: accepted partial (standing owner approval; implemented `a035fffd`, CI run [52957335043](https://github.com/Andre1Becker/ImpKeeper/actions/runs/52957335043); live grant UI binding open)
- Decision scope: WP13/WP12/WP02 beta U3; product API contract 30, interface contract 62; no schema change

## Context

The Workbench vault view is fixture-only: `VaultView` renders a fixture read model and closes with a note that no unlock or lock control exists and that live product API routes are carried forward. The WP02 vault engine already owns lock state and the broker already exposes it: `Broker::vault_locked`, `Broker::lock_vault` (appends a `vault_locked` audit row) and `Broker::unlock_vault` (appends a `vault_unlocked` row) over `Vault::lock`/`unlock` with `VaultError::AuthenticationFailed` for a wrong passphrase. The write-capable service already holds the broker and passes it to its product control source for emergency-stop grant revocation.

U3 asks for live vault lock/unlock controls bound in the Workbench with masking, confirmation, audit and refusal on revoked sessions, together with grant, device and policy controls. A second vault implementation, a vault state table or a credential-metadata read route would duplicate the WP02 contract and add a stored shape the slice does not need.

## Decision

- Product API contract 30 adds three instance-level routes over the existing broker vault: `GET /api/v1/vault` returns `{"contract_version":30,"locked":<bool>}`, `POST /api/v1/vault/lock` takes an exact `{}` body and returns the same two-key body, and `POST /api/v1/vault/unlock` takes exactly `{"passphrase":"<text>"}` and returns the same two-key body. No route returns a credential, a passphrase, a vault path or credential metadata.
- The service attaches a `ProductVaultSource` implemented as `BrokerVaultSource` over the same `Arc<Broker>` it already holds; the routes delegate to `vault_locked`, `lock_vault` and `unlock_vault`. No new vault engine, crypto, table or migration.
- Authority is the accepted owner session boundary: active `owner` role, the inherited Origin/`X-CSRF-Token` check and an empty query string. There is no fresh-reauthentication gate, because ADR 0172 removed re-authentication and the owner secret from the remote boundary. `GET /api/v1/vault` joins the read-path allowlist; the two writes are refused `403 route_not_allowed` on a `product_read_only` instance and `403 owner_required` for a non-owner role.
- The passphrase text follows the shared vault passphrase rule (`validate_passphrase_text`: non-empty, at most 512 bytes, no control characters) and is never echoed in a response, an error body, an audit row or a log. A wrong passphrase answers `400 vault_unlock_failed` with one `blocked_action` audit row and leaves the lock state unchanged. Allowed lock and unlock add one metadata-only `vault_locked`/`vault_unlocked` row; both responses pass the fail-closed exact-shape and redactor check.
- The live view gains a `LiveVault` panel bound in the live workspace: it loads the status, requires an explicit confirmation click before each write, masks and clears the entered passphrase and maps refusal labels to fixed text. Interface contract 62 mirrors product API 30.

## Consequences

- Locking the vault through the browser makes credential-dependent broker calls wait (`WaitingForCredential`) until an owner unlocks it again; no running task, grant or approval is changed by the lock itself.
- A passphrase is carried in a request body over the service transport (loopback, LAN TLS or Unix socket). It stays out of responses, audit rows and logs, and the configured redactor holds it as a secret for the served installation; a plain-HTTP non-loopback transport remains a deployment decision outside this contract.
- The grant family (interactive grants issue/revoke have service routes but no live UI binding and no grant-state read) stays open; device and policy controls stay as bound today. The row is recorded partial for that reason.
