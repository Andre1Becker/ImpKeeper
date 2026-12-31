import { useRef, useState } from 'react';
import { listLiveQuotaUsage } from '../live-quota';
import {
  QUOTA_USAGE_LIMIT,
  QUOTA_USAGE_SOURCE_DESCRIPTIONS,
  QUOTA_USAGE_SOURCE_LABELS,
  formatQuotaPercent,
  formatQuotaTimestamp,
  quotaUsagePercentTenths,
  quotaWindowText,
  type QuotaUsageResponse,
} from '../quota-usage';

export interface LiveQuotaUsageProps {
  apiBase: string;
  /** The project this view is connected to. */
  project: string;
  fetchImpl?: typeof fetch;
}

function errorText(label: string): string {
  switch (label) {
    case 'owner_required':
      return 'Only the owner session can read quota usage. Load quota usage again with an owner session.';
    case 'project not allowed':
      return 'This session is not allowed to read that project. Load quota usage again after reconnecting.';
    case 'route_not_allowed':
      return 'This service does not allow that request. Load quota usage again.';
    case 'source_unavailable':
      return 'The service cannot answer quota usage now. Load quota usage again before retrying.';
    case 'invalid_query':
      return 'The service refused the request query. Load quota usage again.';
    case 'session expired or revoked':
    case 'authentication required':
      return 'The session is no longer valid. Load quota usage again.';
    case 'network_error':
      return 'Not confirmed: the service did not answer. Load quota usage again before retrying.';
    case 'payload_invalid':
      return 'The service sent an unexpected answer. Load quota usage again before retrying.';
    default:
      return 'The service refused the request. Load quota usage again before retrying.';
  }
}

/**
 * Live quota-usage read of the workbench (beta U4): the project's latest
 * recorded quota snapshots, read-only. Loading is explicit and never polls.
 * Every row keeps its recorded label and an `unknown` row is never rendered as
 * zero. There is no quota write, probe or reset control.
 */
export function LiveQuotaUsage({ apiBase, project, fetchImpl }: LiveQuotaUsageProps) {
  const [usage, setUsage] = useState<QuotaUsageResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [stale, setStale] = useState(false);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const request = { apiBase, projectId: project, fetchImpl };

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
    const hadRows = usage !== null && usage.snapshots.length > 0;
    const result = await listLiveQuotaUsage(request);
    if (!result.ok) {
      setError(errorText(result.label));
      if (hadRows) {
        setStale(true);
      }
      return;
    }
    setUsage(result.value);
    setStale(false);
  };

  return (
    <section
      className="sb-live-card"
      aria-label="Quota usage"
      data-testid="live-quota-usage"
      data-live-source="live"
    >
      <h2>Quota usage</h2>
      <p className="sb-live-hint" data-testid="live-quota-usage-note">
        Live read-only quota snapshots recorded for the connected project, separate from the fixture
        quota chip. Loading is explicit and never polls. Usage labels stay as recorded (reported,
        calculated, estimated or unknown) and an unknown row is never shown as zero; the view never
        probes a provider.
      </p>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-quota-usage-load"
          disabled={busy}
          onClick={() => void run(load)}
        >
          Load quota usage
        </button>
      </div>
      {busy ? (
        <p className="sb-live-empty" role="status" data-testid="live-quota-usage-loading">
          Loading quota usage…
        </p>
      ) : null}
      {usage === null ? (
        <p className="sb-live-empty" data-testid="live-quota-usage-empty">
          No quota snapshots loaded.
        </p>
      ) : usage.snapshots.length === 0 ? (
        <p className="sb-live-empty" data-testid="live-quota-usage-empty">
          No quota snapshots recorded for this project.
        </p>
      ) : (
        <ul className="sb-live-approvals" data-testid="live-quota-usage-list">
          {usage.snapshots.map((snapshot) => {
            const percentTenths = quotaUsagePercentTenths(snapshot);
            const percentText = percentTenths === null ? null : formatQuotaPercent(percentTenths);
            return (
              <li
                key={`${snapshot.scope}:${snapshot.scope_ref}:${snapshot.window}`}
                className="sb-live-approval"
                data-testid={`live-quota-snapshot-${snapshot.scope}-${snapshot.scope_ref}-${snapshot.window}`}
                data-quota-label={snapshot.label}
              >
                <span className="sb-live-task-head">
                  <code className="sb-live-task-id">
                    {snapshot.scope}:{snapshot.scope_ref}
                  </code>
                  <span className="sb-live-conn-state">
                    <span className="ph ph-gauge" aria-hidden="true" />
                    {QUOTA_USAGE_SOURCE_LABELS[snapshot.label]}
                  </span>
                </span>
                <span className="sb-live-task-meta">
                  Window {quotaWindowText(snapshot)} ·{' '}
                  {QUOTA_USAGE_SOURCE_DESCRIPTIONS[snapshot.label]}
                  {snapshot.window_label !== null ? (
                    <>
                      {' '}
                      · recorded window label <code>{snapshot.window_label}</code>
                    </>
                  ) : null}
                </span>
                <span className="sb-live-task-meta">
                  Used {snapshot.used_value === null ? 'Unknown' : snapshot.used_value} · Limit{' '}
                  {snapshot.limit_value === null ? 'Unknown' : snapshot.limit_value} ·{' '}
                  {percentText === null ? 'Percent Unknown' : `${percentText}% used`} · Reset{' '}
                  {snapshot.reset_at === null
                    ? 'Not recorded'
                    : formatQuotaTimestamp(snapshot.reset_at)}
                </span>
                <span className="sb-live-task-meta">
                  Recorded {formatQuotaTimestamp(snapshot.recorded_at)}
                </span>
              </li>
            );
          })}
        </ul>
      )}
      {usage?.truncated ? (
        <p className="sb-live-hint" data-testid="live-quota-usage-truncated">
          The quota snapshot listing is capped at {QUOTA_USAGE_LIMIT} rows; more may exist.
        </p>
      ) : null}
      {stale ? (
        <p className="sb-live-hint" role="status" data-testid="live-quota-usage-stale">
          The last refresh failed; the quota rows shown may be stale.
        </p>
      ) : null}
      {error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-quota-usage-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : null}
    </section>
  );
}
