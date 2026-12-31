import { useEffect, useRef, useState } from 'react';
import { LIVE_PAYLOAD_INVALID } from '../live';
import {
  LIVE_RECOMMENDATION_EFFORT_LABELS,
  LIVE_RECOMMENDATION_REQUEST_INVALID,
  LIVE_RECOMMENDATION_SELECTION_INVALID,
  LIVE_RECOMMENDATION_TASK_ID_INVALID,
  buildLiveRecommendationPreviewRequest,
  previewLiveRecommendation,
  type LiveRecommendationRecord,
  type LiveRecommendationResponse,
} from '../live-recommendation';

export interface LiveRecommendationProps {
  apiBase: string;
  /** The project this view is connected to. */
  project: string;
  /** The task id currently in the owner task submission form. */
  taskId: string;
  /** The session CSRF token, sent only on the explicit preview POST. */
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

const REASON_TEXT: Record<string, string> = {
  pinned_route: 'Pinned route',
  history_evidence: 'History evidence',
  rule_automatic_preference: 'Automatic preference',
  rule_quality_fit: 'Quality fit',
  rule_lower_cost: 'Lower cost',
};

const EFFORT_RATIONALE_TEXT: Record<string, string> = {
  configured_route_effort: 'Configured route effort',
  effort_unknown: 'Effort unknown',
};

const SELECTION_SOURCE_TEXT: Record<string, string> = {
  recommendation: 'Recommendation',
  manual_selection: 'Manual selection',
  pinned: 'Pinned route',
  none: 'None',
};

const BASIS_TEXT: Record<string, string> = {
  rule_based: 'Rule based',
  history_based: 'History based',
  mixed: 'Mixed',
};

const EVIDENCE_TEXT: Record<string, string> = {
  unknown: 'Unknown',
  preliminary: 'Preliminary',
  developing: 'Developing',
  established: 'Established',
  stale: 'Stale',
};

function errorText(label: string): string {
  switch (label) {
    case LIVE_RECOMMENDATION_TASK_ID_INVALID:
      return 'Enter a task id in the owner task submission form before previewing a recommendation.';
    case LIVE_RECOMMENDATION_REQUEST_INVALID:
      return 'The preview inputs must be a bounded JSON object with exact keys candidates, requirements and strategy_enabled and optional workload_class and estimate (at most 64 candidates and 32768 bytes).';
    case LIVE_RECOMMENDATION_SELECTION_INVALID:
      return 'A manual selection needs a valid provider and model, or all selection fields unset, with an effort from the six fixed labels.';
    case 'adaptive_task_recommendation':
      return 'The service refused the recommendation preview for these inputs, for example an ineligible manual selection. The composer selection is unchanged.';
    case 'owner_required':
      return 'Only the owner session can request a recommendation preview.';
    case 'project not allowed':
      return 'This session is not allowed to read that project. Reconnect and preview again.';
    case 'route_not_allowed':
      return 'This service does not allow the recommendation preview request.';
    case 'source_unavailable':
      return 'The service cannot answer a recommendation preview now. Preview again before retrying.';
    case 'invalid_body':
    case 'malformed json':
      return 'The service rejected the preview inputs body. Check the bounded preview inputs and preview again.';
    case 'invalid_query':
      return 'The service refused the recommendation preview query.';
    case 'session expired or revoked':
    case 'authentication required':
      return 'The session is no longer valid. Reconnect and preview again.';
    case 'network_error':
      return 'Not confirmed: the service did not answer. Preview again before retrying.';
    case LIVE_PAYLOAD_INVALID:
      return 'The service sent an unexpected recommendation answer. Preview again before retrying.';
    default:
      return 'The service refused the recommendation preview. Preview again before retrying.';
  }
}

function effortText(effort: string | null): string {
  return effort === null ? 'not set' : effort;
}

function estimateText(value: number | null): string {
  return value === null ? 'Unknown' : String(value);
}

function RecordView({ record }: { record: LiveRecommendationRecord }) {
  const pick = record.recommended;
  return (
    <div data-testid="live-recommendation-report">
      {pick === null ? (
        <p className="sb-live-hint" data-testid="live-recommendation-no-candidate">
          No candidate is eligible for these inputs; no route is selected and no default route is
          substituted.
        </p>
      ) : (
        <div data-testid="live-recommendation-recommended">
          <p>
            <span className="sb-task-title">Recommended</span> <code>{pick.provider}</code>/
            <code>{pick.model}</code> (version <code>{pick.model_version}</code>) · effort{' '}
            <span data-testid="live-recommendation-recommended-effort">
              {effortText(pick.effort)}
            </span>{' '}
            · route class {pick.route_class}
          </p>
          <p className="sb-live-hint" data-testid="live-recommendation-reason">
            Reason: {REASON_TEXT[pick.reason] ?? pick.reason} ({pick.reason})
          </p>
          <p className="sb-live-hint" data-testid="live-recommendation-effort-rationale">
            Effort rationale:{' '}
            {EFFORT_RATIONALE_TEXT[pick.effort_rationale] ?? pick.effort_rationale} (
            {pick.effort_rationale})
          </p>
        </div>
      )}
      <p className="sb-live-hint">
        <span data-testid="live-recommendation-basis">
          Basis: {BASIS_TEXT[record.basis] ?? record.basis} ({record.basis})
        </span>{' '}
        ·{' '}
        <span data-testid="live-recommendation-evidence">
          Evidence: {EVIDENCE_TEXT[record.evidence_class] ?? record.evidence_class} (
          {record.evidence_class})
        </span>{' '}
        · <span data-testid="live-recommendation-route-mode">Route mode: {record.route_mode}</span>
      </p>
      <p className="sb-live-hint">
        <span data-testid="live-recommendation-selection-source">
          Selection source:{' '}
          {SELECTION_SOURCE_TEXT[record.selection_source] ?? record.selection_source} (
          {record.selection_source})
        </span>{' '}
        ·{' '}
        <span data-testid="live-recommendation-manual-selection-wins">
          Manual selection wins: yes
        </span>
      </p>
      {record.manual_selection !== null ? (
        <p className="sb-live-hint" data-testid="live-recommendation-manual">
          Manual selection: <code>{record.manual_selection.provider}</code>/
          <code>{record.manual_selection.model}</code> · effort{' '}
          {effortText(record.manual_selection.effort)}
        </p>
      ) : null}
      <p className="sb-live-hint">
        <span data-testid="live-recommendation-cost">
          Estimated cost: {estimateText(record.estimated_cost_micros)}
        </span>{' '}
        ·{' '}
        <span data-testid="live-recommendation-tokens">
          Estimated tokens: {estimateText(record.estimated_tokens)}
        </span>{' '}
        ·{' '}
        <span data-testid="live-recommendation-estimate-evidence">
          Estimate evidence:{' '}
          {EVIDENCE_TEXT[record.estimate_evidence_class] ?? record.estimate_evidence_class} (
          {record.estimate_evidence_class})
        </span>
      </p>
      <section className="sb-an-section" aria-label="Ranked alternates">
        <h4>Ranked alternates ({record.alternates.length})</h4>
        {record.alternates.length === 0 ? (
          <p className="sb-empty" data-testid="live-recommendation-alternates-empty">
            No ranked alternates.
          </p>
        ) : (
          <ul className="sb-live-approvals" data-testid="live-recommendation-alternates">
            {record.alternates.map((alternate) => (
              <li
                key={alternate.rank}
                className="sb-live-task-meta"
                data-testid={`live-recommendation-alternate-${alternate.rank}`}
              >
                #{alternate.rank} {alternate.provider}/{alternate.model} (version{' '}
                {alternate.model_version}) · effort {effortText(alternate.effort)} · route class{' '}
                {alternate.route_class} · quality tier {alternate.quality_tier} · cost{' '}
                {alternate.cost_micros} micros · quota stage {alternate.quota_stage}
              </li>
            ))}
          </ul>
        )}
      </section>
      <section className="sb-an-section" aria-label="Excluded routes">
        <h4>Excluded routes ({record.excluded.length})</h4>
        {record.excluded.length === 0 ? (
          <p className="sb-empty" data-testid="live-recommendation-excluded-empty">
            No excluded routes.
          </p>
        ) : (
          <ul className="sb-live-approvals" data-testid="live-recommendation-excluded">
            {record.excluded.map((route) => (
              <li
                key={`${route.provider}/${route.account_id}/${route.model}/${route.model_version}/${route.effort ?? ''}/${route.route_class}`}
                className="sb-live-task-meta"
                data-testid="live-recommendation-excluded-row"
              >
                {route.provider}/{route.model} (version {route.model_version}) · effort{' '}
                {effortText(route.effort)} · route class {route.route_class} · reasons:{' '}
                {route.reasons.join(', ')}
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}

/**
 * Composer recommendation binding (beta U6 continued): advisory display of the
 * accepted D11 recommendation preview with composer provider/model/effort
 * selection fields, explicit preview and accept, manual override winning, an
 * ineligible manual selection refused and surfaced, unknown estimates rendered
 * Unknown (never 0) and no model change without an explicit user action. The
 * selection is local composer selection only; task submission keeps its exact
 * `{task_id, goal}` body and never transmits it.
 */
export function LiveRecommendation({
  apiBase,
  project,
  taskId,
  csrfToken,
  fetchImpl,
}: LiveRecommendationProps) {
  const [previewInputs, setPreviewInputs] = useState('');
  const [provider, setProvider] = useState('');
  const [model, setModel] = useState('');
  const [effort, setEffort] = useState('');
  const [response, setResponse] = useState<LiveRecommendationResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [stale, setStale] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);

  // A shown recommendation belongs to the composer task id it was previewed
  // for: editing the task id clears the record, status, error and stale marker
  // so an old task's record is never shown or accepted for a new task id.
  const shownTaskIdRef = useRef(taskId);
  const taskIdRef = useRef(taskId);
  taskIdRef.current = taskId;
  useEffect(() => {
    if (shownTaskIdRef.current === taskId) {
      return;
    }
    shownTaskIdRef.current = taskId;
    setResponse(null);
    setError(null);
    setStatus(null);
    setStale(false);
  }, [taskId]);

  const runPreview = async () => {
    if (busyRef.current) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setError(null);
    setStatus(null);
    const previewedTaskId = taskId;
    try {
      const built = buildLiveRecommendationPreviewRequest({
        taskId,
        previewInputsText: previewInputs,
        selection: { provider, model, effort },
      });
      if (!built.ok) {
        setError(errorText(built.label));
        if (response !== null) {
          setStale(true);
        }
        return;
      }
      const result = await previewLiveRecommendation({
        apiBase,
        projectId: project,
        taskId,
        body: built.body,
        csrfToken,
        fetchImpl,
      });
      // A completion for a task id that has since changed is ignored.
      if (taskIdRef.current !== previewedTaskId) {
        return;
      }
      if (!result.ok) {
        setError(errorText(result.label));
        if (response !== null) {
          setStale(true);
        }
        return;
      }
      setResponse(result.value);
      setStale(false);
      const record = result.value.recommendation;
      setStatus(
        record.recommended === null
          ? 'Recommendation preview loaded: no candidate is eligible. Nothing was selected or sent.'
          : `Recommendation preview loaded: ${record.recommended.provider}/${record.recommended.model}. Nothing was selected or sent.`,
      );
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const acceptRecommendation = () => {
    const pick = response?.recommendation.recommended ?? null;
    if (pick === null) {
      return;
    }
    setProvider(pick.provider);
    setModel(pick.model);
    setEffort(pick.effort ?? '');
    setError(null);
    setStatus(
      `Composer selection filled with ${pick.provider}/${pick.model} (effort ${effortText(pick.effort)}). No request was sent.`,
    );
  };

  const acceptDisabled = busy || response === null || response.recommendation.recommended === null;

  return (
    <section
      className="sb-live-card"
      aria-label="Composer recommendation"
      data-testid="live-recommendation"
      data-live-source="live"
    >
      <h2>Composer recommendation</h2>
      <p className="sb-live-hint" data-testid="live-recommendation-note">
        Advisory recommendation preview for the composer task id over the product API
        contract-version-32 recommendation preview route. Previewing sends one preview request that
        writes nothing, makes no provider call and never changes the composer selection or the task
        submission. The selection fields are composer selection only and are never transmitted by
        task submission.
      </p>
      <div className="sb-live-form">
        <label className="sb-live-field" htmlFor="live-recommendation-inputs">
          <span>Preview inputs (route candidates and requirements JSON)</span>
        </label>
        <textarea
          id="live-recommendation-inputs"
          data-testid="live-recommendation-inputs"
          value={previewInputs}
          rows={4}
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => setPreviewInputs(event.target.value)}
        />
        <p className="sb-live-hint" data-testid="live-recommendation-inputs-note">
          Bounded JSON object with exact keys candidates, requirements and strategy_enabled and
          optional workload_class and estimate (at most 64 candidates and 32768 bytes). No product
          API route lists route candidates yet, so the preview inputs are supplied here; the service
          stays authoritative for the per-candidate field rules.
        </p>
        <label className="sb-live-field" htmlFor="live-recommendation-provider">
          <span>Provider (composer selection)</span>
        </label>
        <input
          id="live-recommendation-provider"
          data-testid="live-recommendation-provider"
          value={provider}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => setProvider(event.target.value)}
        />
        <label className="sb-live-field" htmlFor="live-recommendation-model">
          <span>Model (composer selection)</span>
        </label>
        <input
          id="live-recommendation-model"
          data-testid="live-recommendation-model"
          value={model}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => setModel(event.target.value)}
        />
        <label className="sb-live-field" htmlFor="live-recommendation-effort">
          <span>Effort (composer selection)</span>
        </label>
        <select
          id="live-recommendation-effort"
          data-testid="live-recommendation-effort"
          value={effort}
          onChange={(event) => setEffort(event.target.value)}
        >
          <option value="">Not set</option>
          {LIVE_RECOMMENDATION_EFFORT_LABELS.map((label) => (
            <option key={label} value={label}>
              {label}
            </option>
          ))}
        </select>
        <p className="sb-live-hint" data-testid="live-recommendation-selection-note">
          Composer selection only: filled by Accept recommendation or typed as a manual override. A
          preview with a provider and model sends that manual selection; task submission still sends
          only the task id and goal and never transmits this selection.
        </p>
      </div>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-primary"
          data-testid="live-recommendation-preview"
          disabled={busy}
          onClick={() => void runPreview()}
        >
          Preview recommendation
        </button>
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-recommendation-accept"
          disabled={acceptDisabled}
          onClick={acceptRecommendation}
        >
          Accept recommendation
        </button>
      </div>
      {busy ? (
        <p className="sb-live-empty" role="status" data-testid="live-recommendation-loading">
          Requesting recommendation preview…
        </p>
      ) : null}
      {response === null ? (
        <p className="sb-live-empty" data-testid="live-recommendation-empty">
          No recommendation preview loaded.
        </p>
      ) : (
        <RecordView record={response.recommendation} />
      )}
      {stale ? (
        <p className="sb-live-hint" role="status" data-testid="live-recommendation-stale">
          The last preview failed; the recommendation shown may be stale.
        </p>
      ) : null}
      {error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-recommendation-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : null}
      {status !== null ? (
        <p className="sb-live-status" role="status" data-testid="live-recommendation-status">
          {status}
        </p>
      ) : null}
    </section>
  );
}
