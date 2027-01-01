import { useRef, useState } from 'react';
import { formatRecordedUtcDateTime } from '../views';
import { ETA_SOURCE_LABELS, etaLocalTimeZone, formatApproxDuration, formatRemaining } from '../eta';
import { isLiveTaskToken } from '../live';
import {
  fetchLiveEta,
  liveEtaPrimaryText,
  liveEtaWindowText,
  LIVE_ETA_COARSE_STAGE_LABELS,
  type LiveEtaResponse,
  type LiveEtaValue,
} from '../live-eta';

export interface LiveEtaProps {
  apiBase: string;
  /** The project this view is connected to. */
  project: string;
  fetchImpl?: typeof fetch;
}

function errorText(label: string): string {
  switch (label) {
    case 'owner_required':
      return 'Only the owner session can read an ETA. Load the ETA again with an owner session.';
    case 'project not allowed':
      return 'This session is not allowed to read that project. Load the ETA again after reconnecting.';
    case 'route_not_allowed':
      return 'This service does not allow that request. Load the ETA again.';
    case 'not_found':
      return 'No task with that id exists in the connected project. Check the task id and load again.';
    case 'source_unavailable':
      return 'The service cannot answer the ETA now. Load the ETA again before retrying.';
    case 'session expired or revoked':
    case 'authentication required':
      return 'The session is no longer valid. Load the ETA again.';
    case 'network_error':
      return 'Not confirmed: the service did not answer. Load the ETA again before retrying.';
    case 'payload_invalid':
      return 'The service sent an unexpected answer. Load the ETA again before retrying.';
    default:
      return 'The service refused the request. Load the ETA again before retrying.';
  }
}

const TASK_INVALID =
  'Enter a task id of the connected project (letters, digits, underscore, dot, colon or hyphen, at most 64 characters).';

function etaValueText(
  value: LiveEtaValue,
  referenceUnixSeconds: number,
  timeZone?: string,
): string {
  const primary = liveEtaPrimaryText(value, referenceUnixSeconds, timeZone);
  if (primary === null) {
    return 'ETA unknown';
  }
  return `${primary} · ${ETA_SOURCE_LABELS[value.source]}`;
}

/**
 * The synthesized `unknown` row carries the sentinel `computed_at = 0` and an
 * `unknown` source has no computed estimate clock, so the detail never formats
 * that sentinel as a 1970 timestamp; a recorded history row keeps its own
 * recorded time.
 */
function detailComputedText(value: LiveEtaValue): string {
  if (value.computed_at === 0 || value.source === 'unknown') {
    return 'Not computed';
  }
  return formatRecordedUtcDateTime(value.computed_at);
}

function historyComputedText(value: LiveEtaValue): string {
  if (value.computed_at === 0) {
    return 'Not computed';
  }
  return formatRecordedUtcDateTime(value.computed_at);
}

function EtaValueDetail({
  value,
  label,
  testId,
}: {
  value: LiveEtaValue;
  label: string;
  testId: string;
}) {
  const reference = value.computed_at;
  const timeZone = etaLocalTimeZone();
  const primary = etaValueText(value, reference, timeZone);
  const isEstimate = value.source === 'deadline' || value.source === 'historical';
  return (
    <div className="sb-live-eta-value" data-testid={testId} data-eta-source={value.source}>
      <span className="sb-live-task-meta">{label}</span>
      <p className="sb-eta-primary" data-testid={`${testId}-primary`}>
        {primary}
      </p>
      <dl className="sb-eta-facts">
        <div>
          <dt>Source</dt>
          <dd data-testid={`${testId}-source`}>{ETA_SOURCE_LABELS[value.source]}</dd>
        </div>
        <div>
          <dt>Stage</dt>
          <dd data-testid={`${testId}-stage`}>
            {LIVE_ETA_COARSE_STAGE_LABELS[value.coarse_stage]}
          </dd>
        </div>
        <div>
          <dt>Window</dt>
          <dd data-testid={`${testId}-window`}>{liveEtaWindowText(value, reference, timeZone)}</dd>
        </div>
        {value.sample_size !== null ? (
          <div>
            <dt>Sample size</dt>
            <dd data-testid={`${testId}-sample`}>{value.sample_size}</dd>
          </div>
        ) : null}
        <div>
          <dt>Computed</dt>
          <dd data-testid={`${testId}-computed`}>{detailComputedText(value)}</dd>
        </div>
        <div>
          <dt>Time zone</dt>
          <dd data-testid={`${testId}-zone`}>{timeZone}</dd>
        </div>
      </dl>
      {isEstimate && value.remaining_seconds !== null ? (
        <p className="sb-muted-note" data-testid={`${testId}-remaining`}>
          {formatRemaining(value.remaining_seconds)} (recorded remaining time)
        </p>
      ) : (
        <p className="sb-muted-note" data-testid={`${testId}-basis`}>
          Source: {ETA_SOURCE_LABELS[value.source]}. No recorded basis.
        </p>
      )}
      {value.agent_hint !== null ? (
        <p className="sb-eta-hint" data-testid={`${testId}-agent-hint`}>
          Agent estimate (advisory): {formatApproxDuration(value.agent_hint.remaining_seconds)} when
          recorded · model <code>{value.agent_hint.model}</code> · attempt{' '}
          {value.agent_hint.attempt}. It does not replace the value above.
        </p>
      ) : null}
    </div>
  );
}

/**
 * Live ETA read of the workbench (beta U5): one task's accepted ETA contract
 * version 2 read model over the product API contract-version-33 read route,
 * read-only. Loading is explicit and never polls; the recorded source label,
 * 5-minute grid and advisory hint are rendered without recomputing an
 * estimate, and an unknown value is never rendered as zero. There is no
 * write, model, provider or export control.
 */
export function LiveEta({ apiBase, project, fetchImpl }: LiveEtaProps) {
  const [taskId, setTaskId] = useState('');
  const [response, setResponse] = useState<LiveEtaResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [inputError, setInputError] = useState<string | null>(null);
  const [stale, setStale] = useState(false);
  const [busy, setBusy] = useState(false);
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
    const trimmed = taskId.trim();
    setInputError(null);
    if (!isLiveTaskToken(trimmed)) {
      setInputError(TASK_INVALID);
      return;
    }
    const hadRows = response !== null;
    const result = await fetchLiveEta({ apiBase, projectId: project, taskId: trimmed, fetchImpl });
    if (!result.ok) {
      setError(errorText(result.label));
      if (hadRows) {
        setStale(true);
      }
      return;
    }
    setResponse(result.value);
    setStale(false);
  };

  const timeZone = etaLocalTimeZone();

  return (
    <section
      className="sb-live-card"
      aria-label="ETA"
      data-testid="live-eta"
      data-live-source="live"
    >
      <h2>ETA</h2>
      <p className="sb-live-hint" data-testid="live-eta-note">
        Live read-only ETA read model of one task of the connected project, separate from the
        fixture Estimated completion detail. Loading is explicit and never polls. The recorded
        source label, uncertainty window and advisory agent hint are shown as recorded; an unknown
        value is never shown as zero, the view makes no model or provider call and it never
        estimates or recomputes a value.
      </p>
      <div className="sb-live-actions">
        <label className="sb-live-field">
          <span>Task id</span>
          <input
            type="text"
            data-testid="live-eta-task"
            value={taskId}
            placeholder="task-alpha"
            onChange={(event) => {
              setTaskId(event.target.value);
            }}
          />
        </label>
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-eta-load"
          disabled={busy}
          onClick={() => void run(load)}
        >
          Load ETA
        </button>
      </div>
      {busy ? (
        <p className="sb-live-empty" role="status" data-testid="live-eta-loading">
          Loading ETA…
        </p>
      ) : null}
      {inputError !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-eta-input-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{inputError}</span>
        </div>
      ) : null}
      {response === null ? (
        <p className="sb-live-empty" data-testid="live-eta-empty">
          No ETA loaded.
        </p>
      ) : (
        <>
          <EtaValueDetail
            value={response.eta}
            label={`${response.project_id} · ${response.task_id}`}
            testId="live-eta-value"
          />
          {response.history.length === 0 ? (
            <p className="sb-live-empty" data-testid="live-eta-history-empty">
              No recorded ETA rows.
            </p>
          ) : (
            <ul className="sb-live-approvals" data-testid="live-eta-history">
              {response.history.map((row, index) => (
                <li
                  key={`${row.scope}:${row.scope_ref}:${index}`}
                  className="sb-live-approval"
                  data-testid={`live-eta-history-row-${index}`}
                  data-eta-source={row.source}
                >
                  <span className="sb-live-task-head">
                    <code className="sb-live-task-id">
                      {row.scope}:{row.scope_ref}
                    </code>
                    <span className="sb-live-conn-state">
                      <span className="ph ph-clock" aria-hidden="true" />
                      {ETA_SOURCE_LABELS[row.source]}
                    </span>
                  </span>
                  <span className="sb-live-task-meta">
                    {etaValueText(row, row.computed_at, timeZone)}
                  </span>
                  <span className="sb-live-task-meta">
                    Stage {LIVE_ETA_COARSE_STAGE_LABELS[row.coarse_stage]} · Computed{' '}
                    {historyComputedText(row)}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
      {stale ? (
        <p className="sb-live-hint" role="status" data-testid="live-eta-stale">
          The last refresh failed; the ETA rows shown may be stale.
        </p>
      ) : null}
      {error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-eta-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : null}
    </section>
  );
}
