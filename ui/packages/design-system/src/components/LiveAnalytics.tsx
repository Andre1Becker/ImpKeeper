import { useRef, useState } from 'react';
import { formatRecordedUtc, formatRecordedUtcDateTime } from '../views';
import {
  ANALYTICS_EVIDENCE_ICONS,
  ANALYTICS_EVIDENCE_LABELS,
  ANALYTICS_MAX_BREAKDOWN_ROWS,
  analyticsValueText,
} from '../analytics-view';
import {
  buildLiveAnalyticsView,
  fetchLiveAnalytics,
  liveAnalyticsQuery,
  LIVE_ANALYTICS_FILTER_DIMENSION_ORDER,
  LIVE_ANALYTICS_SUPPORTED_FILTER_DIMENSIONS,
  LIVE_ANALYTICS_UNIX_SECONDS_MAX,
  type LiveAnalyticsFilter,
  type LiveAnalyticsRequestInput,
  type LiveAnalyticsResponse,
} from '../live-analytics';

export interface LiveAnalyticsProps {
  apiBase: string;
  /** The project this view is connected to. */
  project: string;
  fetchImpl?: typeof fetch;
}

function errorText(label: string): string {
  switch (label) {
    case 'owner_required':
      return 'Only the owner session can read analytics. Load analytics again with an owner session.';
    case 'project not allowed':
      return 'This session is not allowed to read that project. Load analytics again after reconnecting.';
    case 'route_not_allowed':
      return 'This service does not allow that request. Load analytics again.';
    case 'source_unavailable':
      return 'The service cannot answer analytics now. Load analytics again before retrying.';
    case 'invalid_query':
      return 'The service refused the analytics query. Check the window, comparison and filters and load again.';
    case 'session expired or revoked':
    case 'authentication required':
      return 'The session is no longer valid. Load analytics again.';
    case 'network_error':
      return 'Not confirmed: the service did not answer. Load analytics again before retrying.';
    case 'payload_invalid':
      return 'The service sent an unexpected answer. Load analytics again before retrying.';
    default:
      return 'The service refused the request. Load analytics again before retrying.';
  }
}

const WINDOW_INVALID = 'Enter a window start and end in unix seconds, with start before end.';
const COMPARISON_INVALID =
  'Comparison needs both bounds, with start before end and the end not after the window start.';
const FILTER_INVALID =
  'Filters are comma-separated DIMENSION=VALUE pairs (provider, model, task_status or task) with values from A-Z a-z 0-9 _ . : / @ -, at most 8 and unique.';
const REQUEST_INVALID =
  'The analytics request is not valid for the service query grammar. Check the window, comparison and filters.';

function parseSeconds(text: string): number | null {
  const trimmed = text.trim();
  if (!/^[0-9]{1,12}$/.test(trimmed)) {
    return null;
  }
  const value = Number(trimmed);
  return value <= LIVE_ANALYTICS_UNIX_SECONDS_MAX ? value : null;
}

function parseFilters(text: string): LiveAnalyticsFilter[] | null {
  const tokens = text
    .split(',')
    .map((token) => token.trim())
    .filter((token) => token !== '');
  if (tokens.length > 8) {
    return null;
  }
  const filters: LiveAnalyticsFilter[] = [];
  for (const token of tokens) {
    const separator = token.indexOf('=');
    if (separator < 0) {
      return null;
    }
    const dimension = token.slice(0, separator);
    const value = token.slice(separator + 1);
    if (
      !LIVE_ANALYTICS_SUPPORTED_FILTER_DIMENSIONS.includes(
        dimension as (typeof LIVE_ANALYTICS_SUPPORTED_FILTER_DIMENSIONS)[number],
      ) ||
      !/^[A-Za-z0-9_.:/@-]{1,128}$/.test(value)
    ) {
      return null;
    }
    filters.push({
      dimension: dimension as LiveAnalyticsFilter['dimension'],
      value,
    });
  }
  filters.sort((left, right) => {
    const rank =
      LIVE_ANALYTICS_FILTER_DIMENSION_ORDER.indexOf(left.dimension) -
      LIVE_ANALYTICS_FILTER_DIMENSION_ORDER.indexOf(right.dimension);
    if (rank !== 0) {
      return rank;
    }
    return left.value < right.value ? -1 : left.value > right.value ? 1 : 0;
  });
  for (let index = 1; index < filters.length; index += 1) {
    if (
      filters[index - 1]!.dimension === filters[index]!.dimension &&
      filters[index - 1]!.value === filters[index]!.value
    ) {
      return null;
    }
  }
  return filters;
}

/**
 * Live analytics read of the workbench (beta U5): one project analytics read
 * model over the accepted product API contract-version-31 read route,
 * read-only. Loading is explicit and never polls; every value keeps its
 * recorded label and an unknown entry is never rendered as zero. There is no
 * analytics write, model, provider or export control.
 */
export function LiveAnalytics({ apiBase, project, fetchImpl }: LiveAnalyticsProps) {
  const [windowStart, setWindowStart] = useState('');
  const [windowEnd, setWindowEnd] = useState('');
  const [comparisonStart, setComparisonStart] = useState('');
  const [comparisonEnd, setComparisonEnd] = useState('');
  const [filterText, setFilterText] = useState('');
  const [response, setResponse] = useState<LiveAnalyticsResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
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

  const buildRequest = ():
    { ok: true; request: LiveAnalyticsRequestInput } | { ok: false; message: string } => {
    const start = parseSeconds(windowStart);
    const end = parseSeconds(windowEnd);
    if (start === null || end === null || !(start < end)) {
      return { ok: false, message: WINDOW_INVALID };
    }
    const request: LiveAnalyticsRequestInput = { windowStart: start, windowEnd: end };
    const comparisonStartText = comparisonStart.trim();
    const comparisonEndText = comparisonEnd.trim();
    if (comparisonStartText !== '' || comparisonEndText !== '') {
      const cStart = parseSeconds(comparisonStartText);
      const cEnd = parseSeconds(comparisonEndText);
      if (cStart === null || cEnd === null || !(cStart < cEnd) || cEnd > start) {
        return { ok: false, message: COMPARISON_INVALID };
      }
      request.comparisonStart = cStart;
      request.comparisonEnd = cEnd;
    }
    const filters = parseFilters(filterText);
    if (filters === null) {
      return { ok: false, message: FILTER_INVALID };
    }
    request.filters = filters;
    // The form checks above already enforce the window, comparison and
    // filter rules, so a query-build refusal here is a remaining request
    // error (for example the bounded query size) and not a window error.
    const query = liveAnalyticsQuery(request);
    if (!query.ok) {
      return { ok: false, message: REQUEST_INVALID };
    }
    return { ok: true, request };
  };

  const load = async () => {
    const built = buildRequest();
    if (!built.ok) {
      setError(built.message);
      return;
    }
    const hadRows = response !== null && response.report.categories.length > 0;
    const result = await fetchLiveAnalytics({
      apiBase,
      projectId: project,
      request: built.request,
      fetchImpl,
    });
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

  const view = response === null ? null : buildLiveAnalyticsView(response.report);

  return (
    <section
      className="sb-live-card"
      aria-label="Analytics"
      data-testid="live-analytics"
      data-live-source="live"
    >
      <h2>Analytics</h2>
      <p className="sb-live-hint" data-testid="live-analytics-note">
        Live read-only project analytics derived from recorded telemetry for the connected project,
        separate from the fixture Analytics view. Loading is explicit and never polls. Values keep
        their recorded labels (measured, provider reported, calculated, estimated or unknown) and an
        unknown entry is never shown as zero; the view makes no model or provider call and export
        stays the impkeeper analytics-report --export command.
      </p>
      <div className="sb-live-form">
        <label htmlFor="live-analytics-window-start">Window start (unix seconds)</label>
        <input
          id="live-analytics-window-start"
          data-testid="live-analytics-window-start"
          value={windowStart}
          onChange={(event) => setWindowStart(event.target.value)}
          inputMode="numeric"
        />
        <label htmlFor="live-analytics-window-end">Window end (unix seconds)</label>
        <input
          id="live-analytics-window-end"
          data-testid="live-analytics-window-end"
          value={windowEnd}
          onChange={(event) => setWindowEnd(event.target.value)}
          inputMode="numeric"
        />
        <label htmlFor="live-analytics-comparison-start">
          Comparison start (optional, unix seconds)
        </label>
        <input
          id="live-analytics-comparison-start"
          data-testid="live-analytics-comparison-start"
          value={comparisonStart}
          onChange={(event) => setComparisonStart(event.target.value)}
          inputMode="numeric"
        />
        <label htmlFor="live-analytics-comparison-end">
          Comparison end (optional, unix seconds)
        </label>
        <input
          id="live-analytics-comparison-end"
          data-testid="live-analytics-comparison-end"
          value={comparisonEnd}
          onChange={(event) => setComparisonEnd(event.target.value)}
          inputMode="numeric"
        />
        <label htmlFor="live-analytics-filter">Filters (optional)</label>
        <input
          id="live-analytics-filter"
          data-testid="live-analytics-filter"
          value={filterText}
          onChange={(event) => setFilterText(event.target.value)}
          placeholder="provider=openai,task=task-1"
        />
      </div>
      <div className="sb-live-actions">
        <button
          type="button"
          className="sb-live-button"
          data-testid="live-analytics-load"
          disabled={busy}
          onClick={() => void run(load)}
        >
          Load analytics
        </button>
      </div>
      {busy ? (
        <p className="sb-live-empty" role="status" data-testid="live-analytics-loading">
          Loading analytics…
        </p>
      ) : null}
      {response === null || view === null ? (
        <p className="sb-live-empty" data-testid="live-analytics-empty">
          No analytics report loaded.
        </p>
      ) : (
        <div data-testid="live-analytics-report">
          <section className="sb-an-section" aria-label="Analytics summary">
            <p className="sb-muted-note" data-testid="live-analytics-captured">
              Captured at {formatRecordedUtc(response.report.captured_at)} UTC
            </p>
            <p className="sb-muted-note" data-testid="live-analytics-window">
              {`Window: ${formatRecordedUtcDateTime(response.report.window.start_at)}–${formatRecordedUtcDateTime(response.report.window.end_at)} UTC`}
            </p>
            <p className="sb-muted-note" data-testid="live-analytics-comparison">
              {response.report.comparison === null
                ? 'No comparison period recorded.'
                : `Comparison: ${formatRecordedUtcDateTime(response.report.comparison.start_at)}–${formatRecordedUtcDateTime(response.report.comparison.end_at)} UTC`}
            </p>
            {response.report.filters.length === 0 ? (
              <p className="sb-empty" data-testid="live-analytics-filters-empty">
                No filters recorded.
              </p>
            ) : (
              <ul className="sb-an-filter-list" data-testid="live-analytics-filters">
                {response.report.filters.map((filter) => (
                  <li
                    key={`${filter.dimension}=${filter.value}`}
                    className="sb-an-filter"
                    data-testid="live-analytics-filter-row"
                    data-dimension={filter.dimension}
                  >
                    {filter.dimension}={filter.value}
                  </li>
                ))}
              </ul>
            )}
          </section>
          <section className="sb-an-section" aria-label="Analytics categories">
            <h4>Categories ({view.categories.length})</h4>
            <p className="sb-muted-note" data-testid="live-analytics-evidence-legend">
              Values are labelled Measured / Provider reported / Calculated / Estimated / Unknown;
              Unknown is never rendered as 0.
            </p>
            <ul className="sb-an-category-list" data-testid="live-analytics-category-list">
              {view.categories.map((category) => (
                <li
                  key={category.id}
                  className="sb-an-category"
                  data-testid={`live-analytics-category-${category.id}`}
                  data-category={category.id}
                >
                  <h5 className="sb-an-category-label">{category.label}</h5>
                  {category.metrics.length === 0 ? (
                    <span
                      className="sb-empty"
                      data-testid={`live-analytics-category-metrics-empty-${category.id}`}
                    >
                      No recorded metrics in this category.
                    </span>
                  ) : (
                    <ul
                      className="sb-an-metric-list"
                      data-testid={`live-analytics-category-metrics-${category.id}`}
                    >
                      {category.metrics.map((metric) => (
                        <li
                          key={metric.id}
                          className="sb-an-metric"
                          data-testid={`live-analytics-metric-${category.id}-${metric.id}`}
                          data-metric={metric.id}
                        >
                          <span className="sb-task-title">{metric.metricLabel}</span>
                          <span className="sb-an-metric-totals">
                            {metric.totals.map((total) => (
                              <span
                                key={total.label}
                                className="sb-an-pill"
                                data-label={total.label}
                                data-testid={`live-analytics-total-${category.id}-${metric.id}-${total.label}`}
                              >
                                <span
                                  className={`ph ${ANALYTICS_EVIDENCE_ICONS[total.label]}`}
                                  aria-hidden="true"
                                />
                                {ANALYTICS_EVIDENCE_LABELS[total.label]}:{' '}
                                {analyticsValueText(total.value, metric.unit)}
                              </span>
                            ))}
                          </span>
                          {metric.comparison.length > 0 ? (
                            <span
                              className="sb-muted-note sb-an-comparison"
                              data-testid={`live-analytics-metric-comparison-${category.id}-${metric.id}`}
                            >
                              Comparison:{' '}
                              {metric.comparison
                                .map(
                                  (total) =>
                                    `${ANALYTICS_EVIDENCE_LABELS[total.label]} ${analyticsValueText(total.value, metric.unit)}`,
                                )
                                .join(', ')}
                            </span>
                          ) : null}
                        </li>
                      ))}
                    </ul>
                  )}
                  {category.breakdown.length === 0 ? (
                    <span
                      className="sb-empty"
                      data-testid={`live-analytics-category-breakdown-empty-${category.id}`}
                    >
                      No recorded breakdown rows in this category.
                    </span>
                  ) : (
                    <ul
                      className="sb-an-breakdown-list"
                      data-testid={`live-analytics-category-breakdown-${category.id}`}
                    >
                      {category.breakdown.map((row) => (
                        <li
                          key={row.key}
                          className="sb-an-breakdown-row"
                          data-testid={`live-analytics-breakdown-${category.id}-${row.key}`}
                          data-label={row.label}
                        >
                          <code>{row.key}</code>
                          <span className="sb-an-pill" data-label={row.label}>
                            <span
                              className={`ph ${ANALYTICS_EVIDENCE_ICONS[row.label]}`}
                              aria-hidden="true"
                            />
                            {ANALYTICS_EVIDENCE_LABELS[row.label]}
                          </span>
                          <span className="sb-an-value">{analyticsValueText(row.value)}</span>
                        </li>
                      ))}
                    </ul>
                  )}
                  <p
                    className="sb-muted-note"
                    data-testid={`live-analytics-truncated-${category.id}`}
                    data-truncated={category.truncated ? 'true' : 'false'}
                  >
                    {category.truncated
                      ? `Showing the first ${ANALYTICS_MAX_BREAKDOWN_ROWS} breakdown rows; further rows are not included.`
                      : 'Not truncated: all recorded breakdown rows are included.'}
                  </p>
                </li>
              ))}
            </ul>
          </section>
        </div>
      )}
      {stale ? (
        <p className="sb-live-hint" role="status" data-testid="live-analytics-stale">
          The last refresh failed; the analytics report shown may be stale.
        </p>
      ) : null}
      {error !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="live-analytics-error">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{error}</span>
        </div>
      ) : null}
    </section>
  );
}
