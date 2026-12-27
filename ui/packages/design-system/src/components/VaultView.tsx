import { formatRecordedUtc } from '../views';
import { buildVaultView, parseVaultReadModel, type VaultView as VaultViewModel } from '../vault';

const VAULT_STATE_ICONS: Record<string, string> = {
  uninitialized: 'ph-lock-open',
  locked: 'ph-lock',
  unlocked: 'ph-lock-open',
};

function VaultModel({ view }: { view: VaultViewModel }) {
  return (
    <>
      <section
        className="sb-vault-section sb-vault-summary"
        aria-label="Vault state"
        data-testid="vault-state"
      >
        <h4>Vault state</h4>
        <p
          className="sb-vault-status"
          data-testid="vault-state-label"
          data-vault-state={view.state}
        >
          <span
            className={`ph ${VAULT_STATE_ICONS[view.state] ?? 'ph-question'}`}
            aria-hidden="true"
          />
          <span>{view.stateLabel}</span>
        </p>
        <p className="sb-muted-note" data-testid="vault-checked">
          Checked at {formatRecordedUtc(view.checkedAt)} UTC
        </p>
        {view.initialized ? (
          <>
            <p className="sb-muted-note" data-testid="vault-unlock-mode">
              Unlock mode: {view.unlockModeLabel}
            </p>
            <p className="sb-muted-note" data-testid="vault-format">
              Format version: {view.formatVersion} · Key epoch: {view.keyEpoch}
            </p>
          </>
        ) : (
          <p className="sb-empty" data-testid="vault-uninitialized-note">
            Vault is not initialized. No credential metadata is recorded.
          </p>
        )}
      </section>

      <section
        className="sb-vault-section"
        aria-label="Credential metadata"
        data-testid="vault-credentials"
      >
        <h4>Credential metadata ({view.credentialCount})</h4>
        {view.credentials.length === 0 ? (
          <p className="sb-empty" data-testid="vault-credentials-empty">
            No credential metadata recorded.
          </p>
        ) : (
          <ul className="sb-vault-credential-list" data-testid="vault-credential-list">
            {view.credentials.map((row) => (
              <li
                key={row.id}
                className="sb-vault-credential"
                data-testid={`vault-credential-${row.id}`}
              >
                <span className="sb-vault-credential-head">
                  <span className="sb-task-title">{row.id}</span>
                  <span className="sb-vault-pill" data-status={row.status}>
                    <span className={`ph ${row.statusIcon}`} aria-hidden="true" />
                    {row.statusLabel}
                  </span>
                </span>
                <span className="sb-muted-note sb-vault-meta">
                  Provider: {row.provider} · Route: {row.routeId} · Kind: {row.kindLabel}
                </span>
                <span className="sb-muted-note sb-vault-meta">Vault slot: {row.vaultSlot}</span>
                <span
                  className="sb-muted-note sb-vault-meta"
                  data-testid={`vault-expiry-${row.id}`}
                >
                  {row.expiresAt === null
                    ? 'No recorded expiry'
                    : `Expires at ${formatRecordedUtc(row.expiresAt)} UTC`}
                </span>
                <span className="sb-muted-note sb-vault-meta">
                  Created {formatRecordedUtc(row.createdAt)} UTC · Updated{' '}
                  {formatRecordedUtc(row.updatedAt)} UTC
                </span>
                <span className="sb-muted-note sb-vault-meta">
                  Policy: {row.policyLabel} · {row.consentLabel}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>

      <p className="sb-readonly-note" data-testid="vault-readonly-note">
        Read-only vault view · no unlock, lock, rotate, revoke, delete or edit control · unlock and
        lock controls and live product API routes are carried forward · Local simulation
      </p>
    </>
  );
}

/**
 * Project-scoped read-only Vault and credential metadata management view. A
 * malformed read model fails closed with the fixed reason label and renders no
 * partial vault state or credential list.
 */
export function VaultView({ model }: { model: unknown }) {
  if (model === null || model === undefined) {
    return (
      <section
        className="sb-view-panel sb-vault"
        aria-label="Vault management view"
        data-testid="vault-view"
      >
        <p className="sb-empty" data-testid="vault-empty">
          No vault read model in this fixture.
        </p>
      </section>
    );
  }
  const parsed = parseVaultReadModel(model);
  if (!parsed.ok) {
    return (
      <section
        className="sb-view-panel sb-vault"
        aria-label="Vault management view"
        data-testid="vault-view"
      >
        <div
          className="sb-card sb-card--resync"
          role="alert"
          data-testid="vault-unavailable"
          data-vault-reason={parsed.label}
        >
          <strong>Vault view unavailable · {parsed.label}</strong>
          <p>The recorded vault read model failed closed. No partial vault data is rendered.</p>
        </div>
      </section>
    );
  }
  const view = buildVaultView(parsed.value);
  return (
    <section
      className="sb-view-panel sb-vault"
      aria-label="Vault management view"
      data-testid="vault-view"
    >
      <div className="sb-section-head">
        <h3>Vault ({view.credentialCount})</h3>
        <span className="sb-muted-note">Read-only fixture</span>
      </div>
      <VaultModel view={view} />
    </section>
  );
}
