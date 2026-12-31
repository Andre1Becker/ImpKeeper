import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
  fetchLiveVault,
  lockLiveVault,
  unlockLiveVault,
  type LiveVaultStatus,
} from '../live-vault';

export interface LiveVaultProps {
  apiBase: string;
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

type Pending = 'lock' | 'unlock';

function errorText(label: string): string {
  switch (label) {
    case 'vault_unlock_failed':
      return 'The passphrase did not unlock the vault. The vault is unchanged.';
    case 'owner_required':
      return 'Only the owner session can change the vault.';
    case 'route_not_allowed':
      return 'This service does not allow vault changes. Load the vault status again.';
    case 'source_unavailable':
      return 'The service cannot do this now. Load the vault status again before retrying.';
    case 'session expired or revoked':
      return 'The session is no longer valid. Load the vault status again.';
    case 'csrf or origin check failed':
      return 'The request was refused before it reached the vault. Load the vault status again.';
    case 'network_error':
      return 'Not confirmed: the service did not answer. Load the vault status again before retrying.';
    case 'payload_invalid':
      return 'The service sent an unexpected answer. Load the vault status again before retrying.';
    default:
      return 'The service refused the request. Load the vault status again before retrying.';
  }
}

/**
 * Live vault lock/unlock of the workbench (beta U3, ADR 0213): an owner-only
 * control over the served WP02 broker vault. The status is loaded on demand,
 * every write needs an explicit confirmation click, and the entered passphrase
 * is masked, never rendered as text and cleared as soon as the request is made.
 */
export function LiveVault({ apiBase, csrfToken, fetchImpl }: LiveVaultProps) {
  const [status, setStatus] = useState<LiveVaultStatus | null>(null);
  const [pending, setPending] = useState<Pending | null>(null);
  const [passphrase, setPassphrase] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<ReactNode>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const confirmRef = useRef<HTMLButtonElement | null>(null);
  const headingRef = useRef<HTMLHeadingElement | null>(null);
  const lockRef = useRef<HTMLButtonElement | null>(null);
  const unlockRef = useRef<HTMLButtonElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const request = { apiBase, csrfToken, fetchImpl };

  useEffect(() => {
    if (pending !== null) {
      confirmRef.current?.focus();
    }
  }, [pending]);

  /** One request at a time; a second click while one is open does nothing. */
  const run = async (work: () => Promise<void>) => {
    if (busyRef.current) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      await work();
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const load = async () => {
    const result = await fetchLiveVault(request);
    if (result.ok) {
      setStatus(result.value);
      setNote(
        result.value.locked
          ? 'Vault status loaded. The vault is locked.'
          : 'Vault status loaded. The vault is unlocked.',
      );
    } else {
      setError(errorText(result.label));
    }
  };

  const review = (next: Pending) => {
    triggerRef.current = next === 'lock' ? lockRef.current : unlockRef.current;
    setError(null);
    setPending(next);
  };

  const close = () => {
    setPassphrase('');
    setPending(null);
    const trigger = triggerRef.current;
    (trigger !== null && !trigger.disabled ? trigger : headingRef.current)?.focus();
  };

  const perform = async (chosen: Pending) => {
    // The passphrase leaves the component state before the request goes out.
    const entered = passphrase;
    setPassphrase('');
    setPending(null);
    headingRef.current?.focus();
    const result =
      chosen === 'lock'
        ? await lockLiveVault(request)
        : await unlockLiveVault({ ...request, passphrase: entered });
    if (!result.ok) {
      setError(errorText(result.label));
      return;
    }
    setStatus(result.value);
    setNote(result.value.locked ? 'Vault locked.' : 'Vault unlocked.');
  };

  return (
    <section className="sb-live-card" aria-label="Vault">
      <h2 ref={headingRef} tabIndex={-1}>
        Vault
      </h2>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-vault-load"
          disabled={busy}
          onClick={() => void run(load)}
        >
          Load vault status
        </button>
      </div>
      {error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-vault-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : null}
      <p className="sb-live-hint" role="status" data-testid="live-vault-status">
        {note}
      </p>
      {status !== null ? (
        <>
          <p
            className="sb-live-hint"
            data-testid="live-vault-state"
            data-vault-locked={status.locked ? 'locked' : 'unlocked'}
          >
            <span
              className={`ph ${status.locked ? 'ph-lock' : 'ph-lock-open'}`}
              aria-hidden="true"
            />{' '}
            {status.locked
              ? 'Locked. Provider calls that need credentials wait until the vault is unlocked.'
              : 'Unlocked. Credentials can be used by allowed provider calls.'}
          </p>
          {status.locked ? (
            <div className="sb-live-actions">
              <label className="sb-live-hint" htmlFor="live-vault-passphrase">
                Vault passphrase
              </label>
              <input
                id="live-vault-passphrase"
                type="password"
                autoComplete="off"
                spellCheck={false}
                data-testid="live-vault-passphrase"
                value={passphrase}
                disabled={busy}
                onChange={(event) => setPassphrase(event.target.value)}
              />
              <button
                type="button"
                className="sb-live-button"
                data-testid="live-vault-unlock"
                ref={unlockRef}
                disabled={busy || passphrase.length === 0}
                onClick={() => review('unlock')}
              >
                Unlock vault
              </button>
            </div>
          ) : (
            <div className="sb-live-actions">
              <button
                type="button"
                className="sb-live-button"
                data-testid="live-vault-lock"
                ref={lockRef}
                disabled={busy}
                onClick={() => review('lock')}
              >
                Lock vault
              </button>
            </div>
          )}
        </>
      ) : null}
      {pending !== null ? (
        <div className="sb-live-confirm" role="group" aria-label="Confirm vault action">
          <p>
            {pending === 'lock'
              ? 'Lock the vault? Provider calls that need credentials wait until it is unlocked again.'
              : 'Unlock the vault with the passphrase you entered? It is sent once to the service and cleared here.'}
          </p>
          <div className="sb-live-actions">
            <button
              type="button"
              className="sb-live-primary"
              data-testid="live-vault-action-confirm"
              ref={confirmRef}
              disabled={busy}
              onClick={() => void run(() => perform(pending))}
            >
              {pending === 'lock' ? 'Lock now' : 'Unlock now'}
            </button>
            <button
              type="button"
              className="sb-live-button"
              data-testid="live-vault-action-close"
              onClick={close}
            >
              Close confirmation
            </button>
          </div>
        </div>
      ) : null}
    </section>
  );
}
