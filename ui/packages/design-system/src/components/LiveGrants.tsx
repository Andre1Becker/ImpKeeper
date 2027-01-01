import { useRef, useState } from 'react';
import {
  fetchLiveGrants,
  LIVE_GRANT_SCOPE_LABELS,
  revokeLiveGrant,
  type LiveGrant,
  type LiveGrantsResponse,
} from '../live-grants';

export interface LiveGrantsProps {
  apiBase: string;
  /** The project this view is connected to. */
  project: string;
  /** The in-memory CSRF token of the owner session. */
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

function errorText(label: string): string {
  switch (label) {
    case 'owner_required':
      return 'Only the owner session can read or revoke interactive grants. Load grants again with an owner session.';
    case 'project not allowed':
      return 'This session is not allowed to see that project. Load grants again after reconnecting.';
    case 'grant not found':
      return 'The service no longer holds that grant. Load grants again to see the stored state.';
    case 'route_not_allowed':
      return 'This service does not allow that request. No change was made.';
    case 'invalid_body':
    case 'invalid_query':
      return 'The request was refused as invalid. No change was made.';
    case 'source_unavailable':
      return 'The service cannot answer the grant state now. Load grants again before retrying.';
    case 'session expired or revoked':
    case 'authentication required':
      return 'The session is no longer valid. Load grants again.';
    case 'network_error':
      return 'Not confirmed: the service did not answer. Load grants again before retrying.';
    case 'payload_invalid':
      return 'The service sent an unexpected answer. Load grants again before retrying.';
    default:
      return 'The service refused the request. Load grants again before retrying.';
  }
}

/**
 * Live interactive grants panel of the workbench (beta U3, ADR 0221): the
 * project's stored grant state over the product API contract-version-35
 * `GET /api/v1/projects/{project}/interactive-grants` read route and the
 * accepted audited revoke route `POST /api/v1/admin/interactive-grants/revoke`.
 * Loading and revoking are explicit and never poll; the loaded grant record is
 * metadata only and no session cookie, token or secret is rendered. A revoke
 * waits for an explicit two-step confirmation, sends one request, then re-reads
 * the authoritative grant state through the `GET` route and renders that
 * answer. Grant issuance stays on the owner admin route; there is no issuance
 * control, model or provider call.
 */
export function LiveGrants({ apiBase, project, csrfToken, fetchImpl }: LiveGrantsProps) {
  const [state, setState] = useState<LiveGrantsResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [inputError, setInputError] = useState<string | null>(null);
  const [stale, setStale] = useState(false);
  const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState<LiveGrant | null>(null);
  const [statusNote, setStatusNote] = useState<string | null>(null);
  const busyRef = useRef(false);

  /** One request at a time; a second click while one is open does nothing. */
  const run = async (work: () => Promise<void>) => {
    if (busyRef.current) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await work();
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const load = async () => {
    setInputError(null);
    setPending(null);
    const hadState = state !== null;
    const result = await fetchLiveGrants({ apiBase, projectId: project, fetchImpl });
    if (!result.ok) {
      setError(errorText(result.label));
      if (hadState) {
        setStale(true);
      }
      return;
    }
    setState(result.value);
    setStale(false);
    setStatusNote(null);
  };

  const stage = (grant: LiveGrant) => {
    setInputError(null);
    setPending(grant);
    setStatusNote(null);
  };

  const confirm = async () => {
    if (pending === null) {
      return;
    }
    setInputError(null);
    const staged = pending;
    const result = await revokeLiveGrant({
      apiBase,
      csrfToken,
      sessionId: staged.session_id,
      fetchImpl,
    });
    setPending(null);
    if (!result.ok) {
      setError(errorText(result.label));
      return;
    }
    const refresh = await fetchLiveGrants({ apiBase, projectId: project, fetchImpl });
    if (!refresh.ok) {
      setError(
        'The revoke was recorded, but the authoritative grant state could not be read back. Load grants again.',
      );
      setStale(true);
      return;
    }
    setState(refresh.value);
    setStale(false);
    setStatusNote(
      `Grant for ${staged.session_id} revoked. The list shows the stored state read back from the service.`,
    );
  };

  return (
    <section
      className="sb-live-card"
      aria-label="Interactive grants"
      data-testid="live-grants"
      data-live-source="live"
    >
      <h2>Interactive grants</h2>
      <p className="sb-live-hint" data-testid="live-grants-note">
        Live interactive grants of this project over the product API contract-version-35 read route
        and the accepted audited revoke route. Loading and revoking are explicit and never poll. The
        grant record is metadata only: no session token or other credential material is stored or
        shown, and grant issuance stays on the owner admin route.
      </p>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-grants-load"
          disabled={busy}
          onClick={() => void run(load)}
        >
          Load grants
        </button>
      </div>
      {busy ? (
        <p className="sb-live-empty" role="status" data-testid="live-grants-loading">
          Loading grants…
        </p>
      ) : null}
      {inputError !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-grants-input-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{inputError}</span>
        </div>
      ) : null}
      {state === null ? (
        <p className="sb-live-empty" data-testid="live-grants-empty">
          No grants loaded.
        </p>
      ) : (
        <div
          className="sb-live-eta-value"
          data-testid="live-grants-state"
          data-grants-truncated={state.truncated ? 'true' : 'false'}
        >
          <span className="sb-live-task-meta">
            Project <code>{state.project_id}</code>
          </span>
          {state.grants.length === 0 ? (
            <p className="sb-live-empty" data-testid="live-grants-none">
              No interactive grants for this project.
            </p>
          ) : (
            <ul className="sb-live-devices" aria-label="Interactive grants">
              {state.grants.map((grant) => (
                <li key={grant.session_id} data-testid={`live-grants-row-${grant.session_id}`}>
                  <code>{grant.session_id}</code>
                  <span>{LIVE_GRANT_SCOPE_LABELS[grant.scope]}</span>
                  <span data-testid={`live-grants-row-state-${grant.session_id}`}>
                    {grant.revoked ? 'Revoked' : 'Active'}
                  </span>
                  {!grant.revoked ? (
                    <button
                      type="button"
                      className="sb-live-button"
                      data-testid={`live-grants-revoke-${grant.session_id}`}
                      disabled={busy}
                      onClick={() => {
                        stage(grant);
                      }}
                    >
                      Revoke grant
                    </button>
                  ) : null}
                </li>
              ))}
            </ul>
          )}
          {state.truncated ? (
            <p className="sb-live-hint" data-testid="live-grants-truncated">
              Showing the first 256 grants of this project.
            </p>
          ) : null}
        </div>
      )}
      {pending !== null && state !== null ? (
        <div className="sb-live-banner" role="status" data-testid="live-grants-confirm-panel">
          <span data-testid="live-grants-confirm-text">
            Revoke the interactive grant for session <code>{pending.session_id}</code> (
            {LIVE_GRANT_SCOPE_LABELS[pending.scope]}) in project <code>{project}</code>? That
            session loses this interactive scope immediately.
          </span>
          <button
            type="button"
            className="sb-live-button"
            data-testid="live-grants-confirm"
            disabled={busy}
            onClick={() => void run(confirm)}
          >
            Confirm revoke
          </button>
          <button
            type="button"
            className="sb-live-button"
            data-testid="live-grants-cancel"
            disabled={busy}
            onClick={() => {
              setPending(null);
            }}
          >
            Cancel
          </button>
        </div>
      ) : null}
      {statusNote !== null ? (
        <p className="sb-live-hint" role="status" data-testid="live-grants-status">
          {statusNote}
        </p>
      ) : null}
      {stale ? (
        <p className="sb-live-hint" role="status" data-testid="live-grants-stale">
          The list shown may be stale; load grants again to see the stored state.
        </p>
      ) : null}
      {error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-grants-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : null}
    </section>
  );
}
