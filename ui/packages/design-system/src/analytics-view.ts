/**
 * WP10/WP12 analytics dashboard management read-only view model.
 *
 * The model reads only the strict, fail-closed read-model payload defined by
 * `docs/contracts/analytics-view-contracts.md` (contract 1, ADR 0147) and the
 * WP10 five-label evidence vocabulary. It never calls an analytics, model or
 * network API, never filters, compares, drills down, exports, edits or deletes
 * anything, never carries a prompt, goal text, raw output, reasoning content,
 * message body or tool output and never reads hidden reasoning. A malformed
 * read model fails closed with a fixed reason label before anything renders.
 */

import type { ParseResult } from './events';

export const ANALYTICS_VIEW_CONTRACT_VERSION = 1;
export const ANALYTICS_PAYLOAD_INVALID = 'interface_analytics_payload';

/** Fixed WP10 `TelemetryLabel` order (`crates/synapbench-core/src/quota.rs`, 5 labels). */
export const ANALYTICS_EVIDENCE_LABEL_ORDER = [
  'measured',
  'provider_reported',
  'calculated',
  'estimated',
  'unknown',
] as const;
export type AnalyticsEvidenceLabel = (typeof ANALYTICS_EVIDENCE_LABEL_ORDER)[number];
export const ANALYTICS_EVIDENCE_LABELS: Record<AnalyticsEvidenceLabel, string> = {
  measured: 'Measured',
  provider_reported: 'Provider reported',
  calculated: 'Calculated',
  estimated: 'Estimated',
  unknown: 'Unknown',
};
export const ANALYTICS_EVIDENCE_ICONS: Record<AnalyticsEvidenceLabel, string> = {
  measured: 'ph-gauge',
  provider_reported: 'ph-broadcast',
  calculated: 'ph-arrows-clockwise',
  estimated: 'ph-hourglass',
  unknown: 'ph-question',
};

/**
 * UI-defined Q156 analytics category order (Round 9 Q156: overview, tasks,
 * models, providers, agents, context, skills, tools, financial, optimization
 * and system resource use). The WP10 telemetry contract defines no category
 * enum, so the fixed order and labels are fixture vocabulary bound in the
 * contract test.
 */
export const ANALYTICS_CATEGORY_ORDER = [
  'overview',
  'tasks',
  'models',
  'providers',
  'agents',
  'context',
  'skills',
  'tools',
  'financial',
  'optimization',
  'system_resources',
] as const;
export type AnalyticsCategoryId = (typeof ANALYTICS_CATEGORY_ORDER)[number];
export const ANALYTICS_CATEGORY_LABELS: Record<AnalyticsCategoryId, string> = {
  overview: 'Overview',
  tasks: 'Tasks',
  models: 'Models',
  providers: 'Providers',
  agents: 'Agents',
  context: 'Context',
  skills: 'Skills',
  tools: 'Tools',
  financial: 'Financial',
  optimization: 'Optimization',
  system_resources: 'System resource use',
};

/**
 * UI-defined fixed analytics metric vocabulary and order. Each metric id has
 * one fixed unit in `ANALYTICS_METRIC_UNITS`; a payload unit that differs from
 * the documented unit fails closed.
 */
export const ANALYTICS_METRIC_ORDER = [
  'records',
  'tasks_completed',
  'tasks_failed',
  'attempts',
  'retries',
  'elapsed_seconds',
  'waiting_seconds',
  'input_tokens',
  'output_tokens',
  'cache_read_tokens',
  'tool_calls',
  'errors',
  'cost_micros',
  'cache_hit_rate_percent',
  'context_rotations',
  'worker_runs',
  'optimization_proposals',
  'resource_seconds',
] as const;
export type AnalyticsMetricId = (typeof ANALYTICS_METRIC_ORDER)[number];
export const ANALYTICS_METRIC_LABELS: Record<AnalyticsMetricId, string> = {
  records: 'Records',
  tasks_completed: 'Tasks completed',
  tasks_failed: 'Tasks failed',
  attempts: 'Attempts',
  retries: 'Retries',
  elapsed_seconds: 'Elapsed seconds',
  waiting_seconds: 'Waiting seconds',
  input_tokens: 'Input tokens',
  output_tokens: 'Output tokens',
  cache_read_tokens: 'Cache read tokens',
  tool_calls: 'Tool calls',
  errors: 'Errors',
  cost_micros: 'Cost (micros)',
  cache_hit_rate_percent: 'Cache hit rate',
  context_rotations: 'Context rotations',
  worker_runs: 'Worker runs',
  optimization_proposals: 'Optimization proposals',
  resource_seconds: 'Resource seconds',
};

export const ANALYTICS_UNIT_ORDER = ['count', 'tokens', 'micros', 'seconds', 'percent'] as const;
export type AnalyticsUnit = (typeof ANALYTICS_UNIT_ORDER)[number];
export const ANALYTICS_METRIC_UNITS: Record<AnalyticsMetricId, AnalyticsUnit> = {
  records: 'count',
  tasks_completed: 'count',
  tasks_failed: 'count',
  attempts: 'count',
  retries: 'count',
  elapsed_seconds: 'seconds',
  waiting_seconds: 'seconds',
  input_tokens: 'tokens',
  output_tokens: 'tokens',
  cache_read_tokens: 'tokens',
  tool_calls: 'count',
  errors: 'count',
  cost_micros: 'micros',
  cache_hit_rate_percent: 'percent',
  context_rotations: 'count',
  worker_runs: 'count',
  optimization_proposals: 'count',
  resource_seconds: 'seconds',
};

/** UI-defined fixed analytics filter dimension order. */
export const ANALYTICS_FILTER_DIMENSION_ORDER = [
  'provider',
  'model',
  'agent',
  'tool',
  'extension',
  'task_status',
] as const;
export type AnalyticsFilterDimension = (typeof ANALYTICS_FILTER_DIMENSION_ORDER)[number];

export const ANALYTICS_TOKEN_MAX_CHARS = 128;
export const ANALYTICS_REFERENCE_MAX_CHARS = 128;
export const ANALYTICS_MAX_FILTERS = 8;
export const ANALYTICS_MAX_METRICS_PER_CATEGORY = 8;
export const ANALYTICS_MAX_BREAKDOWN_ROWS = 16;
export const ANALYTICS_VALUE_MAX = 1_000_000_000_000_000;
/** JavaScript Date displayable range in unix seconds (captured_at, window). */
export const ANALYTICS_UNIX_SECONDS_MAX = 8_640_000_000_000;

export interface AnalyticsWindow {
  start_at: number;
  end_at: number;
}

export interface AnalyticsFilter {
  dimension: AnalyticsFilterDimension;
  value: string;
}

export interface AnalyticsMetric {
  id: AnalyticsMetricId;
  label: AnalyticsEvidenceLabel;
  value: number | null;
  comparison_value: number | null;
  unit: AnalyticsUnit;
}

export interface AnalyticsBreakdownRow {
  key: string;
  label: AnalyticsEvidenceLabel;
  value: number | null;
}

export interface AnalyticsCategory {
  id: AnalyticsCategoryId;
  metrics: AnalyticsMetric[];
  breakdown: AnalyticsBreakdownRow[];
  truncated: boolean;
}

export interface AnalyticsReadModel {
  schema_version: 1;
  project_id: string;
  captured_at: number;
  window: AnalyticsWindow;
  comparison: AnalyticsWindow | null;
  filters: AnalyticsFilter[];
  categories: AnalyticsCategory[];
}

const HOST_TOKEN_PATTERN = /^[A-Za-z0-9_.:-]+$/;
const REFERENCE_PATTERN = /^[A-Za-z0-9_.:/@-]+$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function exactKeys(value: Record<string, unknown>, keys: readonly string[]): boolean {
  const actual = Object.keys(value);
  return actual.length === keys.length && keys.every((key) => Object.hasOwn(value, key));
}

/** Unicode code-point count, matching Rust `chars().count()`. */
function charCount(value: string): number {
  return Array.from(value).length;
}

function isNonNegativeInt(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

function isUnixSeconds(value: unknown): value is number {
  return isNonNegativeInt(value) && value <= ANALYTICS_UNIX_SECONDS_MAX;
}

function isValueWithinMax(value: unknown): value is number {
  return isNonNegativeInt(value) && value <= ANALYTICS_VALUE_MAX;
}

function isBoundedHostToken(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= max &&
    HOST_TOKEN_PATTERN.test(value)
  );
}

function isBoundedReference(value: unknown, max: number): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    charCount(value) <= max &&
    REFERENCE_PATTERN.test(value)
  );
}

function isLabelList(value: unknown, list: readonly string[]): value is string {
  return typeof value === 'string' && list.includes(value);
}

function rankOf(value: string, list: readonly string[]): number {
  return list.indexOf(value);
}

const TOP_LEVEL_KEYS = [
  'schema_version',
  'project_id',
  'captured_at',
  'window',
  'comparison',
  'filters',
  'categories',
] as const;
const WINDOW_KEYS = ['start_at', 'end_at'] as const;
const FILTER_KEYS = ['dimension', 'value'] as const;
const CATEGORY_KEYS = ['id', 'metrics', 'breakdown', 'truncated'] as const;
const METRIC_KEYS = ['id', 'label', 'value', 'comparison_value', 'unit'] as const;
const BREAKDOWN_KEYS = ['key', 'label', 'value'] as const;

function parseWindowValue(raw: unknown): AnalyticsWindow | null {
  if (!isRecord(raw) || !exactKeys(raw, WINDOW_KEYS)) {
    return null;
  }
  if (!isUnixSeconds(raw.start_at) || !isUnixSeconds(raw.end_at)) {
    return null;
  }
  if (!(raw.start_at < raw.end_at)) {
    return null;
  }
  return { start_at: raw.start_at, end_at: raw.end_at };
}

function parseMetricRows(raw: unknown, hasComparison: boolean): AnalyticsMetric[] | null {
  if (!Array.isArray(raw) || raw.length > ANALYTICS_MAX_METRICS_PER_CATEGORY) {
    return null;
  }
  const metrics: AnalyticsMetric[] = [];
  let previousRank = -1;
  for (const row of raw) {
    if (!isRecord(row) || !exactKeys(row, METRIC_KEYS)) {
      return null;
    }
    if (!isLabelList(row.id, ANALYTICS_METRIC_ORDER)) {
      return null;
    }
    const metricId = row.id as AnalyticsMetricId;
    const rank = rankOf(metricId, ANALYTICS_METRIC_ORDER);
    if (rank <= previousRank) {
      return null;
    }
    previousRank = rank;
    if (!isLabelList(row.label, ANALYTICS_EVIDENCE_LABEL_ORDER)) {
      return null;
    }
    const label = row.label as AnalyticsEvidenceLabel;
    if (!isLabelList(row.unit, ANALYTICS_UNIT_ORDER)) {
      return null;
    }
    const unit = row.unit as AnalyticsUnit;
    if (ANALYTICS_METRIC_UNITS[metricId] !== unit) {
      return null;
    }
    if (label === 'unknown') {
      if (row.value !== null) {
        return null;
      }
    } else if (!isValueWithinMax(row.value)) {
      return null;
    }
    const expectsComparison = hasComparison && label !== 'unknown';
    if (expectsComparison) {
      if (!isValueWithinMax(row.comparison_value)) {
        return null;
      }
    } else if (row.comparison_value !== null) {
      return null;
    }
    metrics.push({
      id: metricId,
      label,
      value: row.value as number | null,
      comparison_value: row.comparison_value as number | null,
      unit,
    });
  }
  return metrics;
}

function parseBreakdownRows(raw: unknown): AnalyticsBreakdownRow[] | null {
  if (!Array.isArray(raw) || raw.length > ANALYTICS_MAX_BREAKDOWN_ROWS) {
    return null;
  }
  const breakdown: AnalyticsBreakdownRow[] = [];
  let previousKey: string | null = null;
  for (const row of raw) {
    if (!isRecord(row) || !exactKeys(row, BREAKDOWN_KEYS)) {
      return null;
    }
    if (!isBoundedHostToken(row.key, ANALYTICS_TOKEN_MAX_CHARS)) {
      return null;
    }
    const key = row.key;
    if (previousKey !== null && !(key > previousKey)) {
      return null;
    }
    previousKey = key;
    if (!isLabelList(row.label, ANALYTICS_EVIDENCE_LABEL_ORDER)) {
      return null;
    }
    const label = row.label as AnalyticsEvidenceLabel;
    if (label === 'unknown') {
      if (row.value !== null) {
        return null;
      }
    } else if (!isValueWithinMax(row.value)) {
      return null;
    }
    breakdown.push({ key, label, value: row.value as number | null });
  }
  return breakdown;
}

/**
 * Strict fail-closed validation of the WP10/WP12 analytics read model. Any
 * missing or extra key (including content-bearing or secret-shaped fields),
 * out-of-range or unsafe value, duplicate or out-of-order category, metric,
 * breakdown key or filter, unknown label or dimension, wrong unit for a metric
 * id, unknown/value or unknown/comparison inconsistency, comparison period not
 * earlier than the window or inconsistent truncation flag fails with
 * `interface_analytics_payload` before render.
 */
export function parseAnalyticsReadModel(input: unknown): ParseResult<AnalyticsReadModel> {
  const fail = { ok: false as const, label: ANALYTICS_PAYLOAD_INVALID };
  if (!isRecord(input) || !exactKeys(input, TOP_LEVEL_KEYS)) {
    return fail;
  }
  if (input.schema_version !== ANALYTICS_VIEW_CONTRACT_VERSION) {
    return fail;
  }
  if (
    !isBoundedHostToken(input.project_id, ANALYTICS_TOKEN_MAX_CHARS) ||
    input.project_id === 'global'
  ) {
    return fail;
  }
  const capturedAt = input.captured_at;
  if (!isUnixSeconds(capturedAt)) {
    return fail;
  }
  const window = parseWindowValue(input.window);
  if (window === null || window.end_at > capturedAt) {
    return fail;
  }
  let comparison: AnalyticsWindow | null = null;
  if (input.comparison !== null) {
    const parsedComparison = parseWindowValue(input.comparison);
    if (
      parsedComparison === null ||
      parsedComparison.end_at > capturedAt ||
      parsedComparison.end_at > window.start_at
    ) {
      return fail;
    }
    comparison = parsedComparison;
  }
  if (!Array.isArray(input.filters) || input.filters.length > ANALYTICS_MAX_FILTERS) {
    return fail;
  }
  const filters: AnalyticsFilter[] = [];
  let previousRank = -1;
  let previousValue = '';
  let hasPreviousFilter = false;
  for (const row of input.filters) {
    if (!isRecord(row) || !exactKeys(row, FILTER_KEYS)) {
      return fail;
    }
    if (!isLabelList(row.dimension, ANALYTICS_FILTER_DIMENSION_ORDER)) {
      return fail;
    }
    const dimension = row.dimension as AnalyticsFilterDimension;
    if (!isBoundedReference(row.value, ANALYTICS_REFERENCE_MAX_CHARS)) {
      return fail;
    }
    const rank = rankOf(dimension, ANALYTICS_FILTER_DIMENSION_ORDER);
    if (hasPreviousFilter) {
      if (rank < previousRank || (rank === previousRank && !(row.value > previousValue))) {
        return fail;
      }
    }
    previousRank = rank;
    previousValue = row.value;
    hasPreviousFilter = true;
    filters.push({ dimension, value: row.value });
  }
  if (
    !Array.isArray(input.categories) ||
    input.categories.length !== ANALYTICS_CATEGORY_ORDER.length
  ) {
    return fail;
  }
  const categories: AnalyticsCategory[] = [];
  for (let index = 0; index < input.categories.length; index += 1) {
    const row = input.categories[index];
    if (!isRecord(row) || !exactKeys(row, CATEGORY_KEYS)) {
      return fail;
    }
    if (row.id !== ANALYTICS_CATEGORY_ORDER[index]) {
      return fail;
    }
    const metrics = parseMetricRows(row.metrics, comparison !== null);
    if (metrics === null) {
      return fail;
    }
    const breakdown = parseBreakdownRows(row.breakdown);
    if (breakdown === null) {
      return fail;
    }
    if (typeof row.truncated !== 'boolean') {
      return fail;
    }
    if (row.truncated !== (breakdown.length === ANALYTICS_MAX_BREAKDOWN_ROWS)) {
      return fail;
    }
    categories.push({
      id: row.id as AnalyticsCategoryId,
      metrics,
      breakdown,
      truncated: row.truncated,
    });
  }
  return {
    ok: true,
    value: {
      schema_version: ANALYTICS_VIEW_CONTRACT_VERSION,
      project_id: input.project_id,
      captured_at: capturedAt,
      window,
      comparison,
      filters,
      categories,
    },
  };
}

export interface AnalyticsWindowView {
  startAt: number;
  endAt: number;
}

export interface AnalyticsFilterRow {
  dimension: AnalyticsFilterDimension;
  value: string;
  text: string;
}

export interface AnalyticsMetricRow {
  id: AnalyticsMetricId;
  metricLabel: string;
  label: AnalyticsEvidenceLabel;
  labelText: string;
  labelIcon: string;
  value: number | null;
  valueText: string;
  comparisonValue: number | null;
  comparisonText: string | null;
  unit: AnalyticsUnit;
}

export interface AnalyticsBreakdownRowView {
  key: string;
  label: AnalyticsEvidenceLabel;
  labelText: string;
  labelIcon: string;
  value: number | null;
  valueText: string;
}

export interface AnalyticsCategoryRow {
  id: AnalyticsCategoryId;
  label: string;
  metrics: AnalyticsMetricRow[];
  breakdown: AnalyticsBreakdownRowView[];
  truncated: boolean;
}

export interface AnalyticsView {
  capturedAt: number;
  window: AnalyticsWindowView;
  comparison: AnalyticsWindowView | null;
  filters: AnalyticsFilterRow[];
  categories: AnalyticsCategoryRow[];
}

/** `Unknown` for an absent value; a known value with its unit when one is given. */
export function analyticsValueText(value: number | null, unit?: AnalyticsUnit): string {
  if (value === null) {
    return 'Unknown';
  }
  return unit === undefined ? String(value) : `${value} ${unit}`;
}

function metricViewRow(metric: AnalyticsMetric): AnalyticsMetricRow {
  return {
    id: metric.id,
    metricLabel: ANALYTICS_METRIC_LABELS[metric.id],
    label: metric.label,
    labelText: ANALYTICS_EVIDENCE_LABELS[metric.label],
    labelIcon: ANALYTICS_EVIDENCE_ICONS[metric.label],
    value: metric.value,
    valueText: analyticsValueText(metric.value, metric.unit),
    comparisonValue: metric.comparison_value,
    comparisonText:
      metric.comparison_value === null ? null : `${metric.comparison_value} ${metric.unit}`,
    unit: metric.unit,
  };
}

function breakdownViewRow(row: AnalyticsBreakdownRow): AnalyticsBreakdownRowView {
  return {
    key: row.key,
    label: row.label,
    labelText: ANALYTICS_EVIDENCE_LABELS[row.label],
    labelIcon: ANALYTICS_EVIDENCE_ICONS[row.label],
    value: row.value,
    valueText: analyticsValueText(row.value),
  };
}

export function buildAnalyticsView(model: AnalyticsReadModel): AnalyticsView {
  return {
    capturedAt: model.captured_at,
    window: { startAt: model.window.start_at, endAt: model.window.end_at },
    comparison:
      model.comparison === null
        ? null
        : { startAt: model.comparison.start_at, endAt: model.comparison.end_at },
    filters: model.filters.map((filter) => ({
      dimension: filter.dimension,
      value: filter.value,
      text: `${filter.dimension}=${filter.value}`,
    })),
    categories: model.categories.map((category) => ({
      id: category.id,
      label: ANALYTICS_CATEGORY_LABELS[category.id],
      metrics: category.metrics.map(metricViewRow),
      breakdown: category.breakdown.map(breakdownViewRow),
      truncated: category.truncated,
    })),
  };
}
