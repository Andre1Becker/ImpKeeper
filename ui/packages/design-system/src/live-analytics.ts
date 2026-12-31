/**
 * Live analytics read of the workbench (beta U5): strict client over the
 * accepted product API `GET /api/v1/projects/{project}/analytics` read route
 * (analytics route contract version 31; responses report the current wrapper
 * `contract_version` 32), which serves the telemetry-contract-9 analytics read
 * model verbatim inside a three-key wrapper. The parser validates the exact
 * wrapper and model fail-closed and requires the project echo to equal the
 * requested project; the analytics-view contract v1 fixture model is separate.
 */
import { LIVE_PRODUCT_API_CONTRACT_VERSION, isLiveProjectToken, validateLiveApiBase } from './live';
import {
  ANALYTICS_CATEGORY_LABELS,
  ANALYTICS_CATEGORY_ORDER,
  ANALYTICS_EVIDENCE_LABEL_ORDER,
  ANALYTICS_FILTER_DIMENSION_ORDER,
  ANALYTICS_MAX_BREAKDOWN_ROWS,
  ANALYTICS_MAX_FILTERS,
  ANALYTICS_MAX_METRICS_PER_CATEGORY,
  ANALYTICS_METRIC_LABELS,
  ANALYTICS_METRIC_ORDER,
  ANALYTICS_METRIC_UNITS,
  ANALYTICS_TOKEN_MAX_CHARS,
  ANALYTICS_UNIT_ORDER,
  ANALYTICS_VALUE_MAX,
  type AnalyticsCategoryId,
  type AnalyticsEvidenceLabel,
  type AnalyticsMetricId,
  type AnalyticsUnit,
} from './analytics-view';

/** Telemetry contract version of the served read model (`TELEMETRY_CONTRACT_VERSION`). */
export const LIVE_ANALYTICS_CONTRACT_VERSION = 9;
export const LIVE_ANALYTICS_PAYLOAD_INVALID = 'payload_invalid';
export const LIVE_ANALYTICS_REQUEST_INVALID = 'request_invalid';
/** Mirrors `PRODUCT_ANALYTICS_QUERY_MAX_BYTES`. */
export const LIVE_ANALYTICS_QUERY_MAX_BYTES = 2048;
/**
 * Server unix-second bound of the contract-version-31 route: the query
 * grammar accepts canonical decimal unix seconds of at most 12 digits
 * (`product_analytics_seconds`), so the client refuses larger values before
 * any request and the parser refuses them in a report.
 */
export const LIVE_ANALYTICS_UNIX_SECONDS_MAX = 999_999_999_999;
export const LIVE_ANALYTICS_RESPONSE_KEYS = ['contract_version', 'project_id', 'report'] as const;
export const LIVE_ANALYTICS_REPORT_KEYS = [
  'contract_version',
  'project_id',
  'captured_at',
  'window',
  'comparison',
  'filters',
  'categories',
] as const;
export const LIVE_ANALYTICS_WINDOW_KEYS = ['start_at', 'end_at'] as const;
export const LIVE_ANALYTICS_FILTER_KEYS = ['dimension', 'value'] as const;
export const LIVE_ANALYTICS_CATEGORY_KEYS = [
  'category',
  'metrics',
  'breakdown',
  'truncated',
] as const;
export const LIVE_ANALYTICS_METRIC_KEYS = ['id', 'unit', 'totals', 'comparison'] as const;
export const LIVE_ANALYTICS_LABELLED_COUNT_KEYS = ['label', 'value'] as const;
export const LIVE_ANALYTICS_BREAKDOWN_KEYS = ['key', 'label', 'value'] as const;
/** Model filter dimension order (`provider`, `model`, `agent`, `tool`, `extension`, `task_status`, `task`). */
export const LIVE_ANALYTICS_FILTER_DIMENSION_ORDER = [
  ...ANALYTICS_FILTER_DIMENSION_ORDER,
  'task',
] as const;
export type LiveAnalyticsFilterDimension = (typeof LIVE_ANALYTICS_FILTER_DIMENSION_ORDER)[number];
/** Dimensions the served model supports (`telemetry_analytics_filter` refuses the rest). */
export const LIVE_ANALYTICS_SUPPORTED_FILTER_DIMENSIONS = [
  'provider',
  'model',
  'task_status',
  'task',
] as const;

export interface LiveAnalyticsWindow {
  start_at: number;
  end_at: number;
}

export interface LiveAnalyticsFilter {
  dimension: LiveAnalyticsFilterDimension;
  value: string;
}

export interface LiveAnalyticsLabelledCount {
  label: AnalyticsEvidenceLabel;
  value: number | null;
}

export interface LiveAnalyticsMetric {
  id: AnalyticsMetricId;
  unit: AnalyticsUnit;
  totals: LiveAnalyticsLabelledCount[];
  comparison: LiveAnalyticsLabelledCount[];
}

export interface LiveAnalyticsBreakdownRow {
  key: string;
  label: AnalyticsEvidenceLabel;
  value: number | null;
}

export interface LiveAnalyticsCategory {
  category: AnalyticsCategoryId;
  metrics: LiveAnalyticsMetric[];
  breakdown: LiveAnalyticsBreakdownRow[];
  truncated: boolean;
}

export interface LiveAnalyticsReport {
  contract_version: number;
  project_id: string;
  captured_at: number;
  window: LiveAnalyticsWindow;
  comparison: LiveAnalyticsWindow | null;
  filters: LiveAnalyticsFilter[];
  categories: LiveAnalyticsCategory[];
}

export interface LiveAnalyticsResponse {
  contract_version: number;
  project_id: string;
  report: LiveAnalyticsReport;
}

export interface LiveAnalyticsRequestInput {
  windowStart: number;
  windowEnd: number;
  comparisonStart?: number;
  comparisonEnd?: number;
  filters?: LiveAnalyticsFilter[];
}

export type LiveAnalyticsResult<T> = { ok: true; value: T } | { ok: false; label: string };

export interface LiveAnalyticsViewMetricRow {
  id: AnalyticsMetricId;
  metricLabel: string;
  unit: AnalyticsUnit;
  totals: LiveAnalyticsLabelledCount[];
  comparison: LiveAnalyticsLabelledCount[];
}

export interface LiveAnalyticsViewCategoryRow {
  id: AnalyticsCategoryId;
  label: string;
  metrics: LiveAnalyticsViewMetricRow[];
  breakdown: LiveAnalyticsBreakdownRow[];
  truncated: boolean;
}

function isRecord(input: unknown): input is Record<string, unknown> {
  return typeof input === 'object' && input !== null && !Array.isArray(input);
}

function exactKeys(input: Record<string, unknown>, keys: readonly string[]): boolean {
  const own = Object.keys(input);
  return own.length === keys.length && keys.every((key) => Object.hasOwn(input, key));
}

function isWithinValueMax(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isSafeInteger(value) &&
    value >= 0 &&
    value <= ANALYTICS_VALUE_MAX
  );
}

function isUnixSeconds(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isSafeInteger(value) &&
    value >= 0 &&
    value <= LIVE_ANALYTICS_UNIX_SECONDS_MAX
  );
}

function isEvidenceLabel(value: unknown): value is AnalyticsEvidenceLabel {
  return (
    typeof value === 'string' &&
    ANALYTICS_EVIDENCE_LABEL_ORDER.includes(value as AnalyticsEvidenceLabel)
  );
}

function isFilterValue(value: string): boolean {
  return (
    value.length >= 1 &&
    value.length <= ANALYTICS_TOKEN_MAX_CHARS &&
    /^[A-Za-z0-9_.:/@-]+$/.test(value)
  );
}

function isBreakdownKey(value: string): boolean {
  return (
    value.length >= 1 &&
    value.length <= ANALYTICS_TOKEN_MAX_CHARS &&
    /^[A-Za-z0-9_.:-]+$/.test(value)
  );
}

function parseWindow(input: unknown): LiveAnalyticsWindow | null {
  if (!isRecord(input) || !exactKeys(input, LIVE_ANALYTICS_WINDOW_KEYS)) {
    return null;
  }
  if (!isUnixSeconds(input.start_at) || !isUnixSeconds(input.end_at)) {
    return null;
  }
  if (!(input.start_at < input.end_at)) {
    return null;
  }
  return { start_at: input.start_at, end_at: input.end_at };
}

function parseLabelledCounts(input: unknown): LiveAnalyticsLabelledCount[] | null {
  if (!Array.isArray(input) || input.length > ANALYTICS_EVIDENCE_LABEL_ORDER.length) {
    return null;
  }
  const counts: LiveAnalyticsLabelledCount[] = [];
  let previousRank = -1;
  for (const row of input) {
    if (!isRecord(row) || !exactKeys(row, LIVE_ANALYTICS_LABELLED_COUNT_KEYS)) {
      return null;
    }
    if (!isEvidenceLabel(row.label)) {
      return null;
    }
    const label = row.label;
    const rank = ANALYTICS_EVIDENCE_LABEL_ORDER.indexOf(label);
    if (rank <= previousRank) {
      return null;
    }
    previousRank = rank;
    if (label === 'unknown') {
      if (row.value !== null) {
        return null;
      }
      counts.push({ label, value: null });
    } else {
      if (!isWithinValueMax(row.value)) {
        return null;
      }
      counts.push({ label, value: row.value });
    }
  }
  return counts;
}

function parseMetrics(input: unknown, hasComparison: boolean): LiveAnalyticsMetric[] | null {
  if (!Array.isArray(input) || input.length > ANALYTICS_MAX_METRICS_PER_CATEGORY) {
    return null;
  }
  const metrics: LiveAnalyticsMetric[] = [];
  let previousRank = -1;
  for (const row of input) {
    if (!isRecord(row) || !exactKeys(row, LIVE_ANALYTICS_METRIC_KEYS)) {
      return null;
    }
    if (typeof row.id !== 'string') {
      return null;
    }
    const id = row.id as AnalyticsMetricId;
    const rank = ANALYTICS_METRIC_ORDER.indexOf(id);
    if (rank <= previousRank) {
      return null;
    }
    previousRank = rank;
    if (
      typeof row.unit !== 'string' ||
      !ANALYTICS_UNIT_ORDER.includes(row.unit as AnalyticsUnit) ||
      ANALYTICS_METRIC_UNITS[id] !== row.unit
    ) {
      return null;
    }
    const totals = parseLabelledCounts(row.totals);
    const comparison = parseLabelledCounts(row.comparison);
    if (totals === null || comparison === null) {
      return null;
    }
    if (!hasComparison && comparison.length > 0) {
      return null;
    }
    if (totals.length === 0 && comparison.length === 0) {
      return null;
    }
    metrics.push({ id, unit: row.unit as AnalyticsUnit, totals, comparison });
  }
  return metrics;
}

function parseBreakdown(input: unknown): LiveAnalyticsBreakdownRow[] | null {
  if (!Array.isArray(input) || input.length > ANALYTICS_MAX_BREAKDOWN_ROWS) {
    return null;
  }
  const rows: LiveAnalyticsBreakdownRow[] = [];
  let previousKey: string | null = null;
  for (const row of input) {
    if (!isRecord(row) || !exactKeys(row, LIVE_ANALYTICS_BREAKDOWN_KEYS)) {
      return null;
    }
    if (typeof row.key !== 'string' || !isBreakdownKey(row.key)) {
      return null;
    }
    if (previousKey !== null && !(row.key > previousKey)) {
      return null;
    }
    previousKey = row.key;
    if (!isEvidenceLabel(row.label)) {
      return null;
    }
    const label = row.label;
    if (label === 'unknown') {
      if (row.value !== null) {
        return null;
      }
      rows.push({ key: row.key, label, value: null });
    } else {
      if (!isWithinValueMax(row.value)) {
        return null;
      }
      rows.push({ key: row.key, label, value: row.value });
    }
  }
  return rows;
}

/**
 * Parses the `200` analytics read response (`{contract_version, project_id,
 * report}`): exact keys, current wrapper `contract_version` 32 (analytics
 * route contract version 31), project echo equal to the requested project, and
 * the telemetry-contract-9 report with its exact keys and accepted model
 * rules. Any drift fails closed as `payload_invalid`.
 */
export function parseLiveAnalyticsResponse(
  input: unknown,
  expectedProjectId: string,
): LiveAnalyticsResult<LiveAnalyticsResponse> {
  const fail = { ok: false as const, label: LIVE_ANALYTICS_PAYLOAD_INVALID };
  if (!isLiveProjectToken(expectedProjectId)) {
    return fail;
  }
  if (!isRecord(input) || !exactKeys(input, LIVE_ANALYTICS_RESPONSE_KEYS)) {
    return fail;
  }
  if (input.contract_version !== LIVE_PRODUCT_API_CONTRACT_VERSION) {
    return fail;
  }
  if (typeof input.project_id !== 'string' || input.project_id !== expectedProjectId) {
    return fail;
  }
  const report = input.report;
  if (!isRecord(report) || !exactKeys(report, LIVE_ANALYTICS_REPORT_KEYS)) {
    return fail;
  }
  if (report.contract_version !== LIVE_ANALYTICS_CONTRACT_VERSION) {
    return fail;
  }
  if (typeof report.project_id !== 'string' || report.project_id !== expectedProjectId) {
    return fail;
  }
  if (!isUnixSeconds(report.captured_at)) {
    return fail;
  }
  const capturedAt = report.captured_at;
  const window = parseWindow(report.window);
  if (window === null || window.end_at > capturedAt) {
    return fail;
  }
  let comparison: LiveAnalyticsWindow | null = null;
  if (report.comparison !== null) {
    const parsedComparison = parseWindow(report.comparison);
    if (parsedComparison === null || parsedComparison.end_at > window.start_at) {
      return fail;
    }
    comparison = parsedComparison;
  }
  if (!Array.isArray(report.filters) || report.filters.length > ANALYTICS_MAX_FILTERS) {
    return fail;
  }
  const filters: LiveAnalyticsFilter[] = [];
  let previousRank = -1;
  let previousValue = '';
  let hasPrevious = false;
  for (const row of report.filters) {
    if (!isRecord(row) || !exactKeys(row, LIVE_ANALYTICS_FILTER_KEYS)) {
      return fail;
    }
    if (
      typeof row.dimension !== 'string' ||
      !LIVE_ANALYTICS_FILTER_DIMENSION_ORDER.includes(row.dimension as LiveAnalyticsFilterDimension)
    ) {
      return fail;
    }
    const dimension = row.dimension as LiveAnalyticsFilterDimension;
    if (typeof row.value !== 'string' || !isFilterValue(row.value)) {
      return fail;
    }
    const rank = LIVE_ANALYTICS_FILTER_DIMENSION_ORDER.indexOf(dimension);
    if (hasPrevious) {
      if (rank < previousRank || (rank === previousRank && !(row.value > previousValue))) {
        return fail;
      }
    }
    previousRank = rank;
    previousValue = row.value;
    hasPrevious = true;
    filters.push({ dimension, value: row.value });
  }
  if (
    !Array.isArray(report.categories) ||
    report.categories.length !== ANALYTICS_CATEGORY_ORDER.length
  ) {
    return fail;
  }
  const categories: LiveAnalyticsCategory[] = [];
  for (let index = 0; index < report.categories.length; index += 1) {
    const row = report.categories[index];
    if (!isRecord(row) || !exactKeys(row, LIVE_ANALYTICS_CATEGORY_KEYS)) {
      return fail;
    }
    if (row.category !== ANALYTICS_CATEGORY_ORDER[index]) {
      return fail;
    }
    const metrics = parseMetrics(row.metrics, comparison !== null);
    const breakdown = parseBreakdown(row.breakdown);
    if (metrics === null || breakdown === null) {
      return fail;
    }
    if (typeof row.truncated !== 'boolean') {
      return fail;
    }
    if (row.truncated !== (breakdown.length === ANALYTICS_MAX_BREAKDOWN_ROWS)) {
      return fail;
    }
    categories.push({
      category: row.category as AnalyticsCategoryId,
      metrics,
      breakdown,
      truncated: row.truncated,
    });
  }
  return {
    ok: true,
    value: {
      contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
      project_id: input.project_id,
      report: {
        contract_version: LIVE_ANALYTICS_CONTRACT_VERSION,
        project_id: report.project_id,
        captured_at: capturedAt,
        window,
        comparison,
        filters,
        categories,
      },
    },
  };
}

/**
 * Builds the fixed analytics query for a request: required window bounds, an
 * optional comparison pair, at most eight filters strictly ascending by
 * dimension order and value, raw ASCII only (the server rejects
 * percent-encoding and unknown parameters).
 */
export function liveAnalyticsQuery(
  input: LiveAnalyticsRequestInput,
): { ok: true; query: string } | { ok: false; label: string } {
  const invalid = { ok: false as const, label: LIVE_ANALYTICS_REQUEST_INVALID };
  if (!isUnixSeconds(input.windowStart) || !isUnixSeconds(input.windowEnd)) {
    return invalid;
  }
  if (!(input.windowStart < input.windowEnd)) {
    return invalid;
  }
  const hasComparisonStart = input.comparisonStart !== undefined;
  const hasComparisonEnd = input.comparisonEnd !== undefined;
  if (hasComparisonStart !== hasComparisonEnd) {
    return invalid;
  }
  let query = `window_start=${input.windowStart}&window_end=${input.windowEnd}`;
  if (input.comparisonStart !== undefined && input.comparisonEnd !== undefined) {
    if (
      !isUnixSeconds(input.comparisonStart) ||
      !isUnixSeconds(input.comparisonEnd) ||
      !(input.comparisonStart < input.comparisonEnd) ||
      input.comparisonEnd > input.windowStart
    ) {
      return invalid;
    }
    query += `&comparison_start=${input.comparisonStart}&comparison_end=${input.comparisonEnd}`;
  }
  const filters = input.filters ?? [];
  if (filters.length > ANALYTICS_MAX_FILTERS) {
    return invalid;
  }
  let previousRank = -1;
  let previousValue = '';
  let hasPrevious = false;
  for (const filter of filters) {
    const rank = LIVE_ANALYTICS_FILTER_DIMENSION_ORDER.indexOf(filter.dimension);
    if (rank < 0 || !isFilterValue(filter.value)) {
      return invalid;
    }
    if (hasPrevious) {
      if (rank < previousRank || (rank === previousRank && !(filter.value > previousValue))) {
        return invalid;
      }
    }
    previousRank = rank;
    previousValue = filter.value;
    hasPrevious = true;
    query += `&filter=${filter.dimension}=${filter.value}`;
  }
  if (query.length > LIVE_ANALYTICS_QUERY_MAX_BYTES) {
    return invalid;
  }
  return { ok: true, query };
}

/**
 * Reads one project analytics read model (`GET
 * /api/v1/projects/{project}/analytics?...`) with same-origin credentials,
 * `Accept: application/json` and one request per explicit call; the project
 * token and request are validated before any request and it never retries
 * automatically. A non-200 answer returns the service's fixed error label.
 */
export async function fetchLiveAnalytics(input: {
  apiBase: string;
  projectId: string;
  request: LiveAnalyticsRequestInput;
  fetchImpl?: typeof fetch;
}): Promise<LiveAnalyticsResult<LiveAnalyticsResponse>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return base;
  }
  if (!isLiveProjectToken(input.projectId)) {
    return { ok: false, label: LIVE_ANALYTICS_PAYLOAD_INVALID };
  }
  const built = liveAnalyticsQuery(input.request);
  if (!built.ok) {
    return built;
  }
  let response: Response;
  let text: string;
  try {
    response = await (input.fetchImpl ?? fetch)(
      `${base.value}/api/v1/projects/${input.projectId}/analytics?${built.query}`,
      {
        method: 'GET',
        credentials: 'same-origin',
        cache: 'no-store',
        headers: { Accept: 'application/json' },
      },
    );
    text = await response.text();
  } catch {
    return { ok: false, label: 'network_error' };
  }
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return { ok: false, label: LIVE_ANALYTICS_PAYLOAD_INVALID };
  }
  if (response.status !== 200) {
    const error = (value as { error?: unknown } | null)?.error;
    return {
      ok: false,
      label: typeof error === 'string' ? error : LIVE_ANALYTICS_PAYLOAD_INVALID,
    };
  }
  return parseLiveAnalyticsResponse(value, input.projectId);
}

/** Pure view model rows for the inspector panel, built from a parsed report. */
export function buildLiveAnalyticsView(report: LiveAnalyticsReport): {
  categories: LiveAnalyticsViewCategoryRow[];
} {
  return {
    categories: report.categories.map((category) => ({
      id: category.category,
      label: ANALYTICS_CATEGORY_LABELS[category.category],
      metrics: category.metrics.map((metric) => ({
        id: metric.id,
        metricLabel: ANALYTICS_METRIC_LABELS[metric.id],
        unit: metric.unit,
        totals: metric.totals,
        comparison: metric.comparison,
      })),
      breakdown: category.breakdown,
      truncated: category.truncated,
    })),
  };
}
