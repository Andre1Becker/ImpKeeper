import { useRef, useState } from 'react';
import { LIVE_AUTONOMY_LEVELS } from '../live-registry';
import {
  fetchLiveProjectAutonomy,
  LIVE_AUTONOMY_CONFLICT,
  LIVE_AUTONOMY_LEVEL_LABELS,
  LIVE_AUTONOMY_SOURCE_LABELS,
  writeLiveProjectAutonomy,
  type LiveAutonomyAction,
  type LiveAutonomyLevel,
  type LiveAutonomyResponse,
} from '../live-autonomy';

export interface LiveAutonomyProps {
  apiBase: string;
  /** The project this view is connected to. */
  project: string;
  /** The in-memory CSRF token of the owner session. */
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

const STAGE_NEEDS_LOAD = 'Load autonomy before changing the project override. No request was sent.';

function errorText(label: string): string {
  switch (label) {
    case LIVE_AUTONOMY_CONFLICT:
      return 'Stale write refused: the project override changed since it was loaded. Load autonomy again to see the stored state.';
    case 'owner_required':
      return 'Only the owner session can change project autonomy. Load autonomy again with an owner session.';
    case 'project not allowed':
      return 'This session is not allowed to change that project. Load autonomy again after reconnecting.';
    case 'route_not_allowed':
      return 'This service does not allow that request. No change was made.';
    case 'not_found':
      return 'No project with that id exists in this service. Load autonomy again.';
    case 'invalid_body':
    case 'invalid_query':
      return 'The request was refused as invalid. No change was made.';
    case 'source_unavailable':
      return 'The service cannot answer the autonomy state now. Load autonomy again before retrying.';
    case 'session expired or revoked':
    case 'authentication required':
      return 'The session is no longer valid. Load autonomy again.';
    case 'network_error':
      return 'Not confirmed: the service did not answer. Load autonomy again before retrying.';
    case 'payload_invalid':
      return 'The service sent an unexpected answer. Load autonomy again before retrying.';
    default:
      return 'The service refused the request. Load autonomy again before retrying.';
  }
}

function levelText(level: LiveAutonomyLevel | null): string {
  return level === null ? 'No override' : LIVE_AUTONOMY_LEVEL_LABELS[level];
}

/**
 * Live project autonomy override management of the workbench (beta U4): the
 * stored project autonomy override over the product API contract-version-34
 * `GET`/`POST /api/v1/projects/{project}/autonomy` management route pair.
 * Loading and changing are explicit and never poll; the write sends the
 * last-read `override` value as the `expected_version` stale-write token
 * behind a two-step confirmation, then re-reads the authoritative state through
 * the GET route and renders that answer. A `409 autonomy_conflict` refusal
 * keeps the displayed state and marks it stale. There is no profile control,
 * model or provider call.
 */
export function LiveAutonomy({ apiBase, project, csrfToken, fetchImpl }: LiveAutonomyProps) {
  const [state, setState] = useState<LiveAutonomyResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [inputError, setInputError] = useState<string | null>(null);
  const [stale, setStale] = useState(false);
  const [busy, setBusy] = useState(false);
  const [draftAction, setDraftAction] = useState<LiveAutonomyAction>('set');
  const [draftLevel, setDraftLevel] = useState<LiveAutonomyLevel>('developer');
  const [pending, setPending] = useState<{
    action: LiveAutonomyAction;
    level: LiveAutonomyLevel | null;
  } | null>(null);
  const [auditNote, setAuditNote] = useState<string | null>(null);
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
    const result = await fetchLiveProjectAutonomy({ apiBase, projectId: project, fetchImpl });
    if (!result.ok) {
      setError(errorText(result.label));
      if (hadState) {
        setStale(true);
      }
      return;
    }
    setState(result.value);
    setStale(false);
    setAuditNote(null);
  };

  const stage = () => {
    setInputError(null);
    if (state === null) {
      setInputError(STAGE_NEEDS_LOAD);
      return;
    }
    setPending(
      draftAction === 'set'
        ? { action: 'set', level: draftLevel }
        : { action: 'clear', level: null },
    );
    setAuditNote(null);
  };

  const confirm = async () => {
    if (pending === null || state === null) {
      setInputError(STAGE_NEEDS_LOAD);
      return;
    }
    setInputError(null);
    const staged = pending;
    const result = await writeLiveProjectAutonomy({
      apiBase,
      projectId: project,
      csrfToken,
      action: staged.action,
      level: staged.level,
      expectedVersion: state.autonomy.override,
      fetchImpl,
    });
    setPending(null);
    if (!result.ok) {
      setError(errorText(result.label));
      if (result.label === LIVE_AUTONOMY_CONFLICT) {
        setStale(true);
      }
      return;
    }
    // The write answers the authoritative stored state; the panel then
    // re-reads the same state through the explicit GET route.
    setState({
      contract_version: result.value.contract_version,
      project_id: result.value.project_id,
      autonomy: result.value.autonomy,
    });
    setAuditNote(
      result.value.audit_recorded
        ? null
        : 'The change was applied, but its audit entry could not be recorded.',
    );
    const refresh = await fetchLiveProjectAutonomy({ apiBase, projectId: project, fetchImpl });
    if (!refresh.ok) {
      setError(
        'The change was recorded, but the authoritative state could not be read back. Load autonomy again.',
      );
      setStale(true);
      return;
    }
    setState(refresh.value);
    setStale(false);
  };

  return (
    <section
      className="sb-live-card"
      aria-label="Project autonomy"
      data-testid="live-autonomy"
      data-live-source="live"
    >
      <h2>Project autonomy</h2>
      <p className="sb-live-hint" data-testid="live-autonomy-note">
        Live management of the stored project autonomy override over the product API
        contract-version-34 route pair. Loading and changing are explicit and never poll. The
        override value last loaded is sent as the stale-write token, and the stored state is read
        back after a change. There is no profile control, model or provider call.
      </p>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-autonomy-load"
          disabled={busy}
          onClick={() => void run(load)}
        >
          Load autonomy
        </button>
      </div>
      {busy ? (
        <p className="sb-live-empty" role="status" data-testid="live-autonomy-loading">
          Loading autonomy…
        </p>
      ) : null}
      {inputError !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-autonomy-input-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{inputError}</span>
        </div>
      ) : null}
      {state === null ? (
        <p className="sb-live-empty" data-testid="live-autonomy-empty">
          No autonomy state loaded.
        </p>
      ) : (
        <div
          className="sb-live-eta-value"
          data-testid="live-autonomy-state"
          data-autonomy-source={state.autonomy.source}
          data-autonomy-override={state.autonomy.override ?? 'none'}
        >
          <span className="sb-live-task-meta">{state.project_id}</span>
          <dl className="sb-eta-facts">
            <div>
              <dt>Scope</dt>
              <dd data-testid="live-autonomy-scope">{state.autonomy.scope}</dd>
            </div>
            <div>
              <dt>Slug</dt>
              <dd data-testid="live-autonomy-slug">
                <code>{state.autonomy.slug}</code>
              </dd>
            </div>
            <div>
              <dt>Override</dt>
              <dd data-testid="live-autonomy-override">{levelText(state.autonomy.override)}</dd>
            </div>
            <div>
              <dt>Effective</dt>
              <dd data-testid="live-autonomy-effective">
                {LIVE_AUTONOMY_LEVEL_LABELS[state.autonomy.effective]}
              </dd>
            </div>
            <div>
              <dt>Source</dt>
              <dd data-testid="live-autonomy-source">
                {LIVE_AUTONOMY_SOURCE_LABELS[state.autonomy.source]}
              </dd>
            </div>
            <div>
              <dt>Expected version</dt>
              <dd data-testid="live-autonomy-expected">
                {state.autonomy.override === null
                  ? 'none (no override)'
                  : LIVE_AUTONOMY_LEVEL_LABELS[state.autonomy.override]}
              </dd>
            </div>
          </dl>
        </div>
      )}
      <div className="sb-live-actions">
        <label className="sb-live-field">
          <span>Change</span>
          <select
            data-testid="live-autonomy-action"
            value={draftAction}
            disabled={busy}
            onChange={(event) => {
              setDraftAction(event.target.value === 'clear' ? 'clear' : 'set');
            }}
          >
            <option value="set">Set project override</option>
            <option value="clear">Clear project override</option>
          </select>
        </label>
        {draftAction === 'set' ? (
          <label className="sb-live-field">
            <span>Level</span>
            <select
              data-testid="live-autonomy-level"
              value={draftLevel}
              disabled={busy}
              onChange={(event) => {
                const next = LIVE_AUTONOMY_LEVELS.find((level) => level === event.target.value);
                if (next !== undefined) {
                  setDraftLevel(next);
                }
              }}
            >
              {LIVE_AUTONOMY_LEVELS.map((level) => (
                <option key={level} value={level}>
                  {LIVE_AUTONOMY_LEVEL_LABELS[level]}
                </option>
              ))}
            </select>
          </label>
        ) : null}
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-autonomy-stage"
          disabled={busy}
          onClick={stage}
        >
          Review change
        </button>
      </div>
      {pending !== null && state !== null ? (
        <div className="sb-live-banner" role="status" data-testid="live-autonomy-confirm-panel">
          <span data-testid="live-autonomy-confirm-text">
            {pending.action === 'set'
              ? `Set the project override to ${LIVE_AUTONOMY_LEVEL_LABELS[pending.level as LiveAutonomyLevel]}?`
              : 'Clear the project override?'}{' '}
            It replaces the stored override last loaded (expected version:{' '}
            {state.autonomy.override === null
              ? 'none'
              : LIVE_AUTONOMY_LEVEL_LABELS[state.autonomy.override]}
            ).
          </span>
          <button
            type="button"
            className="sb-live-button"
            data-testid="live-autonomy-confirm"
            disabled={busy}
            onClick={() => void run(confirm)}
          >
            Confirm change
          </button>
          <button
            type="button"
            className="sb-live-button"
            data-testid="live-autonomy-cancel"
            disabled={busy}
            onClick={() => {
              setPending(null);
            }}
          >
            Cancel
          </button>
        </div>
      ) : null}
      {auditNote !== null ? (
        <p className="sb-live-hint" role="status" data-testid="live-autonomy-audit-note">
          {auditNote}
        </p>
      ) : null}
      {stale ? (
        <p className="sb-live-hint" role="status" data-testid="live-autonomy-stale">
          The state shown may be stale; load autonomy again to see the stored state.
        </p>
      ) : null}
      {error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-autonomy-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : null}
    </section>
  );
}
