import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  ANALYTICS_CATEGORY_LABELS,
  ANALYTICS_CATEGORY_ORDER,
  ANALYTICS_EVIDENCE_ICONS,
  ANALYTICS_EVIDENCE_LABELS,
  ANALYTICS_EVIDENCE_LABEL_ORDER,
  ANALYTICS_FILTER_DIMENSION_ORDER,
  ANALYTICS_MAX_BREAKDOWN_ROWS,
  ANALYTICS_MAX_FILTERS,
  ANALYTICS_MAX_METRICS_PER_CATEGORY,
  ANALYTICS_METRIC_LABELS,
  ANALYTICS_METRIC_ORDER,
  ANALYTICS_METRIC_UNITS,
  ANALYTICS_PAYLOAD_INVALID,
  ANALYTICS_REFERENCE_MAX_CHARS,
  ANALYTICS_TOKEN_MAX_CHARS,
  ANALYTICS_UNIT_ORDER,
  ANALYTICS_UNIX_SECONDS_MAX,
  ANALYTICS_VALUE_MAX,
  ANALYTICS_VIEW_CONTRACT_VERSION,
  analyticsValueText,
  buildAnalyticsView,
  parseAnalyticsReadModel,
  type AnalyticsCategory,
  type AnalyticsReadModel,
} from '../src/index';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '../../../..');
const quotaSource = readFileSync(
  path.join(repoRoot, 'crates/synapbench-core/src/quota.rs'),
  'utf8',
);

function quotaEnumArms(source: string, name: string): string[] {
  const marker = `quota_enum!(${name} {`;
  const start = source.indexOf(marker);
  if (start === -1) {
    throw new Error(`missing Rust enum ${name}`);
  }
  const end = source.indexOf('})', start);
  const section = source.slice(start, end === -1 ? undefined : end);
  return [...section.matchAll(/[A-Za-z0-9]+ => "([a-z_]+)"/g)].map((entry) => entry[1]!);
}

const CANARY = 'canary-analytics-content-secret-7c4e';

function validCategory(id: AnalyticsCategory['id']): AnalyticsCategory {
  if (id === 'overview') {
    return {
      id,
      metrics: [
        {
          id: 'records',
          label: 'measured',
          value: 10,
          comparison_value: 8,
          unit: 'count',
        },
        {
          id: 'input_tokens',
          label: 'provider_reported',
          value: 1000,
          comparison_value: 900,
          unit: 'tokens',
        },
        {
          id: 'cost_micros',
          label: 'unknown',
          value: null,
          comparison_value: null,
          unit: 'micros',
        },
      ],
      breakdown: [
        { key: 'agent:lead', label: 'measured', value: 5 },
        { key: 'agent:verifier', label: 'unknown', value: null },
      ],
      truncated: false,
    };
  }
  if (id === 'tasks') {
    return {
      id,
      metrics: [
        {
          id: 'records',
          label: 'calculated',
          value: 0,
          comparison_value: 0,
          unit: 'count',
        },
      ],
      breakdown: [],
      truncated: false,
    };
  }
  if (id === 'system_resources') {
    return {
      id,
      metrics: [],
      breakdown: Array.from({ length: ANALYTICS_MAX_BREAKDOWN_ROWS }, (_, rowIndex) => ({
        key: `resource:worker-${String(rowIndex + 1).padStart(2, '0')}`,
        label: rowIndex === 15 ? ('unknown' as const) : ('measured' as const),
        value: rowIndex === 15 ? null : 100 - rowIndex,
      })),
      truncated: true,
    };
  }
  return { id, metrics: [], breakdown: [], truncated: false };
}

function validModel(): AnalyticsReadModel {
  return {
    schema_version: 1,
    project_id: 'project-test',
    captured_at: 1_768_004_000,
    window: { start_at: 1_767_996_400, end_at: 1_768_003_600 },
    comparison: { start_at: 1_767_989_200, end_at: 1_767_996_400 },
    filters: [
      { dimension: 'provider', value: 'deepseek-api' },
      { dimension: 'model', value: 'deepseek-flash' },
      { dimension: 'agent', value: 'agent-builder' },
      { dimension: 'task_status', value: 'completed' },
    ],
    categories: ANALYTICS_CATEGORY_ORDER.map((id) => validCategory(id)),
  };
}

const FAIL = { ok: false as const, label: ANALYTICS_PAYLOAD_INVALID };

describe('analytics view contract binding', () => {
  it('binds the evidence-label order to the WP10 TelemetryLabel enum', () => {
    const labels = quotaEnumArms(quotaSource, 'TelemetryLabel');
    expect(labels).toEqual(['measured', 'provider_reported', 'calculated', 'estimated', 'unknown']);
    expect(labels).toHaveLength(5);
    expect([...ANALYTICS_EVIDENCE_LABEL_ORDER]).toEqual(labels);
    expect(Object.keys(ANALYTICS_EVIDENCE_LABELS).sort()).toEqual([...labels].sort());
    for (const label of ANALYTICS_EVIDENCE_LABEL_ORDER) {
      expect(ANALYTICS_EVIDENCE_LABELS[label].length).toBeGreaterThan(0);
      expect(ANALYTICS_EVIDENCE_ICONS[label].startsWith('ph-')).toBe(true);
    }
  });

  it('records the UI-defined Q156 category, metric, unit and filter-dimension vocabulary', () => {
    expect([...ANALYTICS_CATEGORY_ORDER]).toEqual([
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
    ]);
    expect(Object.keys(ANALYTICS_CATEGORY_LABELS).sort()).toEqual(
      [...ANALYTICS_CATEGORY_ORDER].sort(),
    );
    expect(ANALYTICS_CATEGORY_LABELS.system_resources).toBe('System resource use');
    expect([...ANALYTICS_METRIC_ORDER]).toEqual([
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
    ]);
    expect(ANALYTICS_METRIC_ORDER).toHaveLength(18);
    expect(Object.keys(ANALYTICS_METRIC_LABELS).sort()).toEqual([...ANALYTICS_METRIC_ORDER].sort());
    expect(Object.keys(ANALYTICS_METRIC_UNITS).sort()).toEqual([...ANALYTICS_METRIC_ORDER].sort());
    expect([...ANALYTICS_UNIT_ORDER]).toEqual(['count', 'tokens', 'micros', 'seconds', 'percent']);
    expect(ANALYTICS_METRIC_UNITS.records).toBe('count');
    expect(ANALYTICS_METRIC_UNITS.elapsed_seconds).toBe('seconds');
    expect(ANALYTICS_METRIC_UNITS.input_tokens).toBe('tokens');
    expect(ANALYTICS_METRIC_UNITS.cost_micros).toBe('micros');
    expect(ANALYTICS_METRIC_UNITS.cache_hit_rate_percent).toBe('percent');
    expect([...ANALYTICS_FILTER_DIMENSION_ORDER]).toEqual([
      'provider',
      'model',
      'agent',
      'tool',
      'extension',
      'task_status',
    ]);
    expect(ANALYTICS_VIEW_CONTRACT_VERSION).toBe(1);
    expect(ANALYTICS_PAYLOAD_INVALID).toBe('interface_analytics_payload');
    expect(ANALYTICS_MAX_FILTERS).toBe(8);
    expect(ANALYTICS_MAX_METRICS_PER_CATEGORY).toBe(8);
    expect(ANALYTICS_MAX_BREAKDOWN_ROWS).toBe(16);
    expect(ANALYTICS_VALUE_MAX).toBe(1_000_000_000_000_000);
    expect(ANALYTICS_TOKEN_MAX_CHARS).toBe(128);
    expect(ANALYTICS_REFERENCE_MAX_CHARS).toBe(128);
    expect(ANALYTICS_UNIX_SECONDS_MAX).toBe(8_640_000_000_000);
  });

  it('enforces the unknown-value-null invariant', () => {
    for (const label of ANALYTICS_EVIDENCE_LABEL_ORDER) {
      const model = validModel();
      const metric = model.categories[0]!.metrics[0]!;
      metric.label = label;
      if (label === 'unknown') {
        metric.value = null;
        metric.comparison_value = null;
        expect(parseAnalyticsReadModel(model).ok).toBe(true);
        const numericUnknown = validModel();
        numericUnknown.categories[0]!.metrics[0]!.label = 'unknown';
        numericUnknown.categories[0]!.metrics[0]!.value = 0;
        numericUnknown.categories[0]!.metrics[0]!.comparison_value = null;
        expect(parseAnalyticsReadModel(numericUnknown)).toEqual(FAIL);
      } else {
        metric.value = 1;
        metric.comparison_value = 1;
        expect(parseAnalyticsReadModel(model).ok).toBe(true);
        const nullKnown = validModel();
        nullKnown.categories[0]!.metrics[0]!.label = label;
        nullKnown.categories[0]!.metrics[0]!.value = null;
        nullKnown.categories[0]!.metrics[0]!.comparison_value = null;
        nullKnown.categories[0]!.metrics[0]!.unit = 'count';
        expect(parseAnalyticsReadModel(nullKnown)).toEqual(FAIL);
      }
    }
  });
});

describe('analytics read model validation', () => {
  it('accepts a valid payload and returns normalized values', () => {
    const parsed = parseAnalyticsReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.categories).toHaveLength(ANALYTICS_CATEGORY_ORDER.length);
      expect(parsed.value.filters).toHaveLength(4);
      expect(parsed.value.categories[0]!.metrics).toHaveLength(3);
      expect(parsed.value.categories[10]!.truncated).toBe(true);
    }
  });

  it('accepts empty filters, empty categories metrics/breakdown and a null comparison', () => {
    const model: AnalyticsReadModel = {
      schema_version: 1,
      project_id: 'project-test',
      captured_at: 1_768_004_000,
      window: { start_at: 1_767_996_400, end_at: 1_768_003_600 },
      comparison: null,
      filters: [],
      categories: ANALYTICS_CATEGORY_ORDER.map((id) => ({
        id,
        metrics: [],
        breakdown: [],
        truncated: false,
      })),
    };
    const parsed = parseAnalyticsReadModel(model);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.comparison).toBeNull();
      expect(parsed.value.filters).toEqual([]);
      expect(parsed.value.categories.every((category) => category.metrics.length === 0)).toBe(true);
      expect(parsed.value.categories.every((category) => category.breakdown.length === 0)).toBe(
        true,
      );
    }
  });

  it('fails closed on malformed top-level, window, comparison and filter variants', () => {
    expect(parseAnalyticsReadModel(null)).toEqual(FAIL);
    expect(parseAnalyticsReadModel([])).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), schema_version: 2 })).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), schema_version: '1' })).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), project_id: 'global' })).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), project_id: '' })).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), project_id: 'project/a' })).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), project_id: 'project@a' })).toEqual(FAIL);
    expect(
      parseAnalyticsReadModel({
        ...validModel(),
        project_id: 'x'.repeat(ANALYTICS_TOKEN_MAX_CHARS + 1),
      }),
    ).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), captured_at: -1 })).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), captured_at: 1.5 })).toEqual(FAIL);
    expect(
      parseAnalyticsReadModel({ ...validModel(), captured_at: ANALYTICS_UNIX_SECONDS_MAX + 1 }),
    ).toEqual(FAIL);
    expect(
      parseAnalyticsReadModel({ ...validModel(), captured_at: Number.MAX_SAFE_INTEGER }),
    ).toEqual(FAIL);

    const missingKey = validModel() as unknown as Record<string, unknown>;
    delete missingKey.captured_at;
    expect(parseAnalyticsReadModel(missingKey)).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), extra: true })).toEqual(FAIL);

    const badWindow = (mutate: (window: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as { window: Record<string, unknown> };
      mutate(model.window);
      expect(parseAnalyticsReadModel(model)).toEqual(FAIL);
    };
    badWindow((window) => {
      window.start_at = window.end_at;
    });
    badWindow((window) => {
      window.start_at = Number(window.end_at) + 1;
    });
    badWindow((window) => {
      window.end_at = 1_768_004_001;
    });
    badWindow((window) => {
      window.start_at = -1;
    });
    badWindow((window) => {
      window.end_at = 1.5;
    });
    badWindow((window) => {
      window.start_at = ANALYTICS_UNIX_SECONDS_MAX + 1;
    });
    badWindow((window) => {
      window.extra = true;
    });
    badWindow((window) => {
      delete window.end_at;
    });
    expect(parseAnalyticsReadModel({ ...validModel(), window: null })).toEqual(FAIL);

    const badComparison = (mutate: (comparison: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as { comparison: Record<string, unknown> };
      mutate(model.comparison);
      expect(parseAnalyticsReadModel(model)).toEqual(FAIL);
    };
    badComparison((comparison) => {
      comparison.end_at = 1_767_996_401;
    });
    badComparison((comparison) => {
      comparison.start_at = comparison.end_at;
    });
    badComparison((comparison) => {
      comparison.end_at = 1_768_004_001;
    });
    badComparison((comparison) => {
      comparison.start_at = -1;
    });
    badComparison((comparison) => {
      comparison.extra = true;
    });
    badComparison((comparison) => {
      delete comparison.start_at;
    });
    expect(parseAnalyticsReadModel({ ...validModel(), comparison: 'none' })).toEqual(FAIL);
    expect(parseAnalyticsReadModel({ ...validModel(), comparison: [] })).toEqual(FAIL);

    expect(parseAnalyticsReadModel({ ...validModel(), filters: 'none' })).toEqual(FAIL);
    const nineFilters = validModel();
    nineFilters.filters = Array.from({ length: ANALYTICS_MAX_FILTERS + 1 }, (_, index) => ({
      dimension: 'task_status' as const,
      value: `status-${index}`,
    }));
    expect(parseAnalyticsReadModel(nineFilters)).toEqual(FAIL);

    const badFilter = (mutate: (filter: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as { filters: Record<string, unknown>[] };
      mutate(model.filters[0]!);
      expect(parseAnalyticsReadModel(model)).toEqual(FAIL);
    };
    badFilter((filter) => {
      delete filter.value;
    });
    badFilter((filter) => {
      filter.extra = true;
    });
    badFilter((filter) => {
      filter.dimension = 'invented_dimension';
    });
    badFilter((filter) => {
      filter.value = '';
    });
    badFilter((filter) => {
      filter.value = 'bad value';
    });
    badFilter((filter) => {
      filter.value = 'bad*value';
    });
    badFilter((filter) => {
      filter.value = 'x'.repeat(ANALYTICS_REFERENCE_MAX_CHARS + 1);
    });
    const unorderedFilters = validModel();
    unorderedFilters.filters = [
      { dimension: 'model', value: 'deepseek-flash' },
      { dimension: 'provider', value: 'deepseek-api' },
    ];
    expect(parseAnalyticsReadModel(unorderedFilters)).toEqual(FAIL);
    const duplicateFilters = validModel();
    duplicateFilters.filters = [
      { dimension: 'provider', value: 'deepseek-api' },
      { dimension: 'provider', value: 'deepseek-api' },
    ];
    expect(parseAnalyticsReadModel(duplicateFilters)).toEqual(FAIL);
    const descendingValues = validModel();
    descendingValues.filters = [
      { dimension: 'provider', value: 'provider-b' },
      { dimension: 'provider', value: 'provider-a' },
    ];
    expect(parseAnalyticsReadModel(descendingValues)).toEqual(FAIL);
  });

  it('fails closed on malformed categories, metrics and breakdown rows', () => {
    expect(parseAnalyticsReadModel({ ...validModel(), categories: 'none' })).toEqual(FAIL);
    expect(
      parseAnalyticsReadModel({
        ...validModel(),
        categories: validModel().categories.slice(0, 10),
      }),
    ).toEqual(FAIL);
    expect(
      parseAnalyticsReadModel({
        ...validModel(),
        categories: [...validModel().categories, validModel().categories[0]!],
      }),
    ).toEqual(FAIL);

    const badCategory = (mutate: (category: Record<string, unknown>, index: number) => void) => {
      const model = validModel() as unknown as { categories: Record<string, unknown>[] };
      mutate(model.categories[0]!, 0);
      expect(parseAnalyticsReadModel(model)).toEqual(FAIL);
    };
    badCategory((category) => {
      delete category.metrics;
    });
    badCategory((category) => {
      category.extra = true;
    });
    badCategory((category) => {
      category.id = 'invented';
    });
    badCategory((category) => {
      category.metrics = 'none';
    });
    badCategory((category) => {
      category.breakdown = 'none';
    });
    badCategory((category) => {
      category.truncated = 'false';
    });

    const swapped = validModel();
    swapped.categories = [
      swapped.categories[1]!,
      swapped.categories[0]!,
      ...swapped.categories.slice(2),
    ];
    expect(parseAnalyticsReadModel(swapped)).toEqual(FAIL);

    const badMetric = (mutate: (metric: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as {
        categories: { metrics: Record<string, unknown>[] }[];
      };
      mutate(model.categories[0]!.metrics[0]!);
      expect(parseAnalyticsReadModel(model)).toEqual(FAIL);
    };
    badMetric((metric) => {
      delete metric.unit;
    });
    badMetric((metric) => {
      metric.extra = true;
    });
    badMetric((metric) => {
      metric.id = 'invented_metric';
    });
    badMetric((metric) => {
      metric.label = 'invented_label';
    });
    badMetric((metric) => {
      metric.unit = 'invented_unit';
    });
    badMetric((metric) => {
      metric.unit = 'tokens';
    });
    badMetric((metric) => {
      metric.value = -1;
    });
    badMetric((metric) => {
      metric.value = 1.5;
    });
    badMetric((metric) => {
      metric.value = ANALYTICS_VALUE_MAX + 1;
    });
    badMetric((metric) => {
      metric.value = Number.MAX_SAFE_INTEGER;
    });
    badMetric((metric) => {
      metric.label = 'unknown';
      metric.value = 0;
      metric.comparison_value = null;
    });
    badMetric((metric) => {
      metric.comparison_value = null;
    });
    badMetric((metric) => {
      metric.comparison_value = -1;
    });
    badMetric((metric) => {
      metric.comparison_value = ANALYTICS_VALUE_MAX + 1;
    });

    const badMetricOrder = validModel();
    badMetricOrder.categories[0]!.metrics = [
      badMetricOrder.categories[0]!.metrics[1]!,
      badMetricOrder.categories[0]!.metrics[0]!,
    ];
    expect(parseAnalyticsReadModel(badMetricOrder)).toEqual(FAIL);
    const duplicateMetric = validModel();
    duplicateMetric.categories[0]!.metrics = [
      duplicateMetric.categories[0]!.metrics[0]!,
      duplicateMetric.categories[0]!.metrics[0]!,
    ];
    expect(parseAnalyticsReadModel(duplicateMetric)).toEqual(FAIL);
    const tooManyMetrics = validModel();
    tooManyMetrics.categories[0]!.metrics = ANALYTICS_METRIC_ORDER.slice(
      0,
      ANALYTICS_MAX_METRICS_PER_CATEGORY + 1,
    ).map((id) => ({
      id,
      label: 'measured' as const,
      value: 1,
      comparison_value: 1,
      unit: ANALYTICS_METRIC_UNITS[id],
    }));
    expect(parseAnalyticsReadModel(tooManyMetrics)).toEqual(FAIL);

    const noComparison = validModel();
    noComparison.comparison = null;
    for (const category of noComparison.categories) {
      for (const metric of category.metrics) {
        if (metric.label !== 'unknown') {
          metric.comparison_value = null;
        }
      }
    }
    expect(parseAnalyticsReadModel(noComparison).ok).toBe(true);
    noComparison.categories[0]!.metrics[0]!.comparison_value = 8;
    expect(parseAnalyticsReadModel(noComparison)).toEqual(FAIL);

    const knownWithNullComparison = validModel();
    knownWithNullComparison.categories[0]!.metrics[2]!.comparison_value = 4;
    expect(parseAnalyticsReadModel(knownWithNullComparison)).toEqual(FAIL);

    const badBreakdown = (mutate: (row: Record<string, unknown>) => void) => {
      const model = validModel() as unknown as {
        categories: { breakdown: Record<string, unknown>[] }[];
      };
      mutate(model.categories[0]!.breakdown[0]!);
      expect(parseAnalyticsReadModel(model)).toEqual(FAIL);
    };
    badBreakdown((row) => {
      delete row.value;
    });
    badBreakdown((row) => {
      row.extra = true;
    });
    badBreakdown((row) => {
      row.key = '';
    });
    badBreakdown((row) => {
      row.key = 'bad key';
    });
    badBreakdown((row) => {
      row.key = 'bad/key';
    });
    badBreakdown((row) => {
      row.key = 'x'.repeat(ANALYTICS_TOKEN_MAX_CHARS + 1);
    });
    badBreakdown((row) => {
      row.label = 'invented_label';
    });
    badBreakdown((row) => {
      row.value = -1;
    });
    badBreakdown((row) => {
      row.value = 1.5;
    });
    badBreakdown((row) => {
      row.value = ANALYTICS_VALUE_MAX + 1;
    });
    badBreakdown((row) => {
      row.label = 'unknown';
      row.value = 0;
    });
    badBreakdown((row) => {
      row.value = null;
    });

    const unorderedBreakdown = validModel();
    unorderedBreakdown.categories[0]!.breakdown = [
      unorderedBreakdown.categories[0]!.breakdown[1]!,
      unorderedBreakdown.categories[0]!.breakdown[0]!,
    ];
    expect(parseAnalyticsReadModel(unorderedBreakdown)).toEqual(FAIL);
    const duplicateBreakdown = validModel();
    duplicateBreakdown.categories[0]!.breakdown = [
      duplicateBreakdown.categories[0]!.breakdown[0]!,
      duplicateBreakdown.categories[0]!.breakdown[0]!,
    ];
    expect(parseAnalyticsReadModel(duplicateBreakdown)).toEqual(FAIL);
    const tooMuchBreakdown = validModel();
    tooMuchBreakdown.categories[0]!.breakdown = Array.from(
      { length: ANALYTICS_MAX_BREAKDOWN_ROWS + 1 },
      (_, index) => ({
        key: `key-${String(index + 1).padStart(2, '0')}`,
        label: 'measured' as const,
        value: 1,
      }),
    );
    expect(parseAnalyticsReadModel(tooMuchBreakdown)).toEqual(FAIL);
  });

  it('enforces the truncated rule at sixteen breakdown rows', () => {
    const full = validModel();
    full.categories[2]!.breakdown = Array.from(
      { length: ANALYTICS_MAX_BREAKDOWN_ROWS },
      (_, index) => ({
        key: `row-${String(index + 1).padStart(2, '0')}`,
        label: 'measured' as const,
        value: index,
      }),
    );
    full.categories[2]!.truncated = true;
    expect(parseAnalyticsReadModel(full).ok).toBe(true);
    const wrongFlag = validModel();
    wrongFlag.categories[2]!.breakdown = [...full.categories[2]!.breakdown];
    wrongFlag.categories[2]!.truncated = false;
    expect(parseAnalyticsReadModel(wrongFlag)).toEqual(FAIL);
    const shortWithTrue = validModel();
    shortWithTrue.categories[2]!.truncated = true;
    expect(parseAnalyticsReadModel(shortWithTrue)).toEqual(FAIL);
  });

  it('refuses content-bearing and secret-shaped extra keys without echoing the canary', () => {
    for (const forbiddenKey of [
      'prompt',
      'goal',
      'output',
      'reasoning',
      'message',
      'secret',
      'token',
    ]) {
      const atTop = { ...validModel(), [forbiddenKey]: CANARY };
      const topResult = parseAnalyticsReadModel(atTop);
      expect(topResult).toEqual(FAIL);
      expect(JSON.stringify(topResult)).not.toContain(CANARY);

      const atCategory = validModel() as unknown as Record<string, unknown>;
      (atCategory.categories as Record<string, unknown>[])[0]![forbiddenKey] = CANARY;
      const categoryResult = parseAnalyticsReadModel(atCategory);
      expect(categoryResult).toEqual(FAIL);
      expect(JSON.stringify(categoryResult)).not.toContain(CANARY);

      const atMetric = validModel() as unknown as Record<string, unknown>;
      const metricCategories = atMetric.categories as {
        metrics: Record<string, unknown>[];
      }[];
      metricCategories[0]!.metrics[0]![forbiddenKey] = CANARY;
      const metricResult = parseAnalyticsReadModel(atMetric);
      expect(metricResult).toEqual(FAIL);
      expect(JSON.stringify(metricResult)).not.toContain(CANARY);

      const atBreakdown = validModel() as unknown as Record<string, unknown>;
      const breakdownCategories = atBreakdown.categories as {
        breakdown: Record<string, unknown>[];
      }[];
      breakdownCategories[0]!.breakdown[0]![forbiddenKey] = CANARY;
      const breakdownResult = parseAnalyticsReadModel(atBreakdown);
      expect(breakdownResult).toEqual(FAIL);
      expect(JSON.stringify(breakdownResult)).not.toContain(CANARY);

      const atFilter = validModel() as unknown as Record<string, unknown>;
      (atFilter.filters as Record<string, unknown>[])[0]![forbiddenKey] = CANARY;
      const filterResult = parseAnalyticsReadModel(atFilter);
      expect(filterResult).toEqual(FAIL);
      expect(JSON.stringify(filterResult)).not.toContain(CANARY);
    }
  });
});

describe('analytics view model', () => {
  it('derives category views, evidence labels, values and comparisons', () => {
    const parsed = parseAnalyticsReadModel(validModel());
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const view = buildAnalyticsView(parsed.value);
    expect(view.capturedAt).toBe(1_768_004_000);
    expect(view.window).toEqual({ startAt: 1_767_996_400, endAt: 1_768_003_600 });
    expect(view.comparison).toEqual({ startAt: 1_767_989_200, endAt: 1_767_996_400 });
    expect(view.filters.map((filter) => filter.text)).toEqual([
      'provider=deepseek-api',
      'model=deepseek-flash',
      'agent=agent-builder',
      'task_status=completed',
    ]);
    expect(view.categories.map((category) => category.id)).toEqual([...ANALYTICS_CATEGORY_ORDER]);
    expect(view.categories[0]!.label).toBe('Overview');
    expect(view.categories[10]!.label).toBe('System resource use');
    expect(view.categories[10]!.truncated).toBe(true);
    expect(view.categories[10]!.breakdown).toHaveLength(ANALYTICS_MAX_BREAKDOWN_ROWS);
    const overview = view.categories[0]!;
    expect(overview.metrics[0]).toMatchObject({
      id: 'records',
      metricLabel: 'Records',
      label: 'measured',
      labelText: 'Measured',
      value: 10,
      valueText: '10 count',
      comparisonValue: 8,
      comparisonText: '8 count',
      unit: 'count',
    });
    expect(overview.metrics[0]!.labelIcon.startsWith('ph-')).toBe(true);
    expect(overview.metrics[1]!.labelText).toBe('Provider reported');
    expect(overview.metrics[1]!.valueText).toBe('1000 tokens');
    expect(overview.metrics[1]!.comparisonText).toBe('900 tokens');
    expect(overview.metrics[2]!.labelText).toBe('Unknown');
    expect(overview.metrics[2]!.value).toBeNull();
    expect(overview.metrics[2]!.valueText).toBe('Unknown');
    expect(overview.metrics[2]!.valueText).not.toBe('0');
    expect(overview.metrics[2]!.comparisonValue).toBeNull();
    expect(overview.metrics[2]!.comparisonText).toBeNull();
    expect(overview.breakdown[0]!.valueText).toBe('5');
    expect(overview.breakdown[1]!.labelText).toBe('Unknown');
    expect(overview.breakdown[1]!.valueText).toBe('Unknown');
    expect(overview.breakdown[1]!.valueText).not.toBe('0');
    expect(view.categories[1]!.metrics[0]!.valueText).toBe('0 count');
  });

  it('keeps empty states and absent comparison explicit in the pure view', () => {
    const parsed = parseAnalyticsReadModel({
      schema_version: 1,
      project_id: 'project-test',
      captured_at: 1_768_004_000,
      window: { start_at: 1_767_996_400, end_at: 1_768_003_600 },
      comparison: null,
      filters: [],
      categories: ANALYTICS_CATEGORY_ORDER.map((id) => ({
        id,
        metrics: [],
        breakdown: [],
        truncated: false,
      })),
    });
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) {
      return;
    }
    const view = buildAnalyticsView(parsed.value);
    expect(view.comparison).toBeNull();
    expect(view.filters).toEqual([]);
    expect(view.categories.every((category) => category.metrics.length === 0)).toBe(true);
    expect(view.categories.every((category) => category.breakdown.length === 0)).toBe(true);
    expect(analyticsValueText(null)).toBe('Unknown');
    expect(analyticsValueText(0, 'count')).toBe('0 count');
    expect(analyticsValueText(42)).toBe('42');
  });
});
