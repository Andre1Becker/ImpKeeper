import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  LIVE_ANALYTICS_CONTRACT_VERSION,
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  LiveAnalytics,
  fetchLiveAnalytics,
  liveAnalyticsQuery,
  parseLiveAnalyticsResponse,
} from '@impkeeper/design-system';

const here = path.dirname(fileURLToPath(import.meta.url));
const golden = JSON.parse(
  readFileSync(
    path.resolve(here, '../../../packages/design-system/tests/fixtures/live-api-rust-golden.json'),
    'utf8',
  ),
) as {
  project_id: string;
  write: Record<string, { status: number; body: unknown }>;
};

const PROJECT = golden.project_id;
const ANALYTICS_BODY = golden.write.analytics_report!.body as {
  contract_version: number;
  project_id: string;
  report: {
    contract_version: number;
    project_id: string;
    captured_at: number;
    window: { start_at: number; end_at: number };
    comparison: { start_at: number; end_at: number } | null;
    filters: Array<{ dimension: string; value: string }>;
    categories: Array<{
      category: string;
      metrics: Array<Record<string, unknown>>;
      breakdown: Array<Record<string, unknown>>;
      truncated: boolean;
    }>;
  };
};

type Call = { url: string; init: RequestInit };

const reply = (status: number, body: unknown) => ({
  ok: status < 300,
  status,
  text: async () => JSON.stringify(body),
});

function open(answer: (call: Call) => unknown = () => undefined) {
  const calls: Call[] = [];
  const fetchImpl = (async (url: string, init: RequestInit = {}) => {
    const call = { url, init };
    calls.push(call);
    const override = answer(call);
    if (override !== undefined) {
      return override;
    }
    if (url.includes(`/api/v1/projects/${PROJECT}/analytics?`)) {
      return reply(200, ANALYTICS_BODY);
    }
    return reply(404, { error: 'not_found' });
  }) as unknown as typeof fetch;
  render(<LiveAnalytics apiBase="" project={PROJECT} fetchImpl={fetchImpl} />);
  return { calls };
}

function fill(testId: string, value: string) {
  fireEvent.change(screen.getByTestId(testId), { target: { value } });
}

async function click(testId: string) {
  await act(async () => {
    fireEvent.click(screen.getByTestId(testId));
  });
}

function withWindow() {
  fill('live-analytics-window-start', String(ANALYTICS_BODY.report.window.start_at));
  fill('live-analytics-window-end', String(ANALYTICS_BODY.report.window.end_at));
}

afterEach(() => {
  cleanup();
});

describe('live analytics panel', () => {
  it('loads the report on demand, sends no mount request and renders the golden model', async () => {
    const { calls } = open();
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-analytics-empty').textContent).toBe(
      'No analytics report loaded.',
    );
    expect(screen.getByTestId('live-analytics').getAttribute('data-live-source')).toBe('live');
    expect(screen.getByTestId('live-analytics-note').textContent).toContain(
      'impkeeper analytics-report --export',
    );
    withWindow();
    fill('live-analytics-comparison-start', String(ANALYTICS_BODY.report.comparison!.start_at));
    fill('live-analytics-comparison-end', String(ANALYTICS_BODY.report.comparison!.end_at));
    await click('live-analytics-load');
    expect(calls.map((call) => call.url)).toEqual([
      `/api/v1/projects/${PROJECT}/analytics?window_start=1767224400&window_end=1767224800&comparison_start=1767224100&comparison_end=1767224400`,
    ]);
    expect(calls[0]!.init.method).toBe('GET');
    expect(calls[0]!.init.credentials).toBe('same-origin');
    expect(calls[0]!.init.headers).toEqual({ Accept: 'application/json' });
    expect(calls[0]!.init.body).toBeUndefined();

    expect(screen.getByTestId('live-analytics-captured').textContent).toBe('Captured at 00:00 UTC');
    expect(screen.getByTestId('live-analytics-window').textContent).toBe(
      'Window: 2025-12-31 23:40–2025-12-31 23:46 UTC',
    );
    expect(screen.getByTestId('live-analytics-comparison').textContent).toBe(
      'Comparison: 2025-12-31 23:35–2025-12-31 23:40 UTC',
    );
    expect(screen.getByTestId('live-analytics-filters-empty').textContent).toBe(
      'No filters recorded.',
    );
    expect(screen.getAllByTestId(/^live-analytics-category-/)).not.toHaveLength(0);
    expect(screen.getByTestId('live-analytics-category-list').children).toHaveLength(11);
    expect(
      screen.getByTestId('live-analytics-total-overview-records-calculated').textContent,
    ).toContain('Calculated: 3 count');
    expect(
      screen.getByTestId('live-analytics-metric-comparison-overview-records').textContent,
    ).toContain('Comparison: Calculated 0 count');
    expect(
      screen.getByTestId('live-analytics-breakdown-tasks-task-analytics').textContent,
    ).toContain('task-analytics');
  });

  it('keeps labels and never renders an unknown entry as zero', async () => {
    open();
    withWindow();
    await click('live-analytics-load');
    const input = screen.getByTestId('live-analytics-total-financial-input_tokens-estimated');
    expect(input.textContent).toContain('Estimated: 12 tokens');
    const cost = screen.getByTestId('live-analytics-total-financial-cost_micros-unknown');
    expect(cost.textContent).toContain('Unknown: Unknown');
    expect(cost.textContent).not.toContain('0');
    expect(screen.getByTestId('live-analytics-category-overview').textContent).not.toContain(
      'Unknown: 0',
    );
  });

  it('refuses invalid window, comparison and filter input locally without a request', async () => {
    const { calls } = open();
    await click('live-analytics-load');
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-analytics-error').textContent).toContain(
      'Enter a window start and end in unix seconds',
    );
    fill('live-analytics-window-start', '100');
    fill('live-analytics-window-end', '100');
    await click('live-analytics-load');
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-analytics-error').textContent).toContain(
      'Enter a window start and end in unix seconds',
    );
    fill('live-analytics-window-start', '100');
    fill('live-analytics-window-end', '200');
    fill('live-analytics-comparison-start', '50');
    await click('live-analytics-load');
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-analytics-error').textContent).toContain(
      'Comparison needs both bounds',
    );
    fill('live-analytics-comparison-start', '');
    fill('live-analytics-filter', 'agent=ops');
    await click('live-analytics-load');
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-analytics-error').textContent).toContain(
      'Filters are comma-separated DIMENSION=VALUE pairs',
    );
    fill('live-analytics-filter', "task=a'b");
    await click('live-analytics-load');
    expect(calls).toHaveLength(0);
    fill('live-analytics-filter', 'task=task-a, task=task-a');
    await click('live-analytics-load');
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-analytics-error').textContent).toContain(
      'Filters are comma-separated DIMENSION=VALUE pairs',
    );
  });

  it('shows a loading state while the request is in flight', async () => {
    let release: (value: unknown) => void = () => {};
    const pending = new Promise<unknown>((resolve) => {
      release = resolve;
    });
    const { calls } = open((call) => (call.url.includes('/analytics?') ? pending : undefined));
    withWindow();
    await act(async () => {
      fireEvent.click(screen.getByTestId('live-analytics-load'));
    });
    expect(calls).toHaveLength(1);
    expect(screen.getByTestId('live-analytics-loading').textContent).toBe('Loading analytics…');
    expect(screen.getByTestId('live-analytics-load').hasAttribute('disabled')).toBe(true);
    await act(async () => {
      release(reply(200, ANALYTICS_BODY));
      await pending;
    });
    expect(screen.queryByTestId('live-analytics-loading')).toBeNull();
    expect(screen.getByTestId('live-analytics-report')).toBeTruthy();
  });

  it('renders the no-comparison branch', async () => {
    const noComparison = {
      ...ANALYTICS_BODY,
      report: {
        ...ANALYTICS_BODY.report,
        comparison: null,
        categories: ANALYTICS_BODY.report.categories.map((category) => ({
          ...category,
          metrics: category.metrics.map((metric) => ({ ...metric, comparison: [] })),
        })),
      },
    };
    const { calls } = open((call) =>
      call.url.includes('/analytics?') ? reply(200, noComparison) : undefined,
    );
    withWindow();
    await click('live-analytics-load');
    expect(calls[0]!.url).toBe(
      `/api/v1/projects/${PROJECT}/analytics?window_start=1767224400&window_end=1767224800`,
    );
    expect(screen.getByTestId('live-analytics-comparison').textContent).toBe(
      'No comparison period recorded.',
    );
    expect(screen.queryByTestId('live-analytics-metric-comparison-overview-records')).toBeNull();
  });

  it('sorts filters into the model order and echoes the recorded filter rows', async () => {
    const filteredBody = {
      ...ANALYTICS_BODY,
      report: {
        ...ANALYTICS_BODY.report,
        filters: [
          { dimension: 'provider', value: 'openai' },
          { dimension: 'task', value: 'task-analytics' },
        ],
      },
    };
    const { calls } = open((call) =>
      call.url.includes('/analytics?') ? reply(200, filteredBody) : undefined,
    );
    withWindow();
    fill('live-analytics-filter', 'task=task-analytics, provider=openai');
    await click('live-analytics-load');
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(
      `/api/v1/projects/${PROJECT}/analytics?window_start=1767224400&window_end=1767224800&filter=provider=openai&filter=task=task-analytics`,
    );
    const rows = screen.getAllByTestId('live-analytics-filter-row');
    expect(rows.map((row) => row.textContent)).toEqual(['provider=openai', 'task=task-analytics']);
  });

  it('shows the error and stale states', async () => {
    let response: () => unknown = () => reply(503, { error: 'source_unavailable' });
    open((call) => (call.url.includes('/analytics?') ? response() : undefined));
    withWindow();
    await click('live-analytics-load');
    expect(screen.getByTestId('live-analytics-error').textContent).toContain(
      'The service cannot answer analytics now',
    );
    expect(screen.queryByTestId('live-analytics-stale')).toBeNull();

    response = () => reply(200, ANALYTICS_BODY);
    await click('live-analytics-load');
    expect(screen.getByTestId('live-analytics-report')).toBeTruthy();
    expect(screen.queryByTestId('live-analytics-error')).toBeNull();

    response = () => reply(503, { error: 'source_unavailable' });
    await click('live-analytics-load');
    expect(screen.getByTestId('live-analytics-report')).toBeTruthy();
    expect(screen.getByTestId('live-analytics-stale').textContent).toContain('stale');
    expect(screen.getByTestId('live-analytics-error')).toBeTruthy();
  });

  it('maps the owner, project, session and network refusals to fixed labels', async () => {
    const cases: [number | string, string, string][] = [
      [403, 'owner_required', 'Only the owner session can read analytics'],
      [403, 'project not allowed', 'This session is not allowed to read that project'],
      [401, 'session expired or revoked', 'The session is no longer valid'],
      [403, 'route_not_allowed', 'This service does not allow that request'],
      [400, 'invalid_query', 'The service refused the analytics query'],
      ['throw', '', 'Not confirmed: the service did not answer'],
    ];
    for (const [status, label, text] of cases) {
      open((call) => {
        if (!call.url.includes('/analytics?')) {
          return undefined;
        }
        return status === 'throw'
          ? Promise.reject(new TypeError('network lost'))
          : reply(status, { error: label });
      });
      withWindow();
      await click('live-analytics-load');
      expect(screen.getByTestId('live-analytics-error').textContent).toContain(text);
      cleanup();
    }
  });

  it('fails closed on a foreign project echo, drifted shapes and wrong versions', async () => {
    const foreign = { ...ANALYTICS_BODY, project_id: 'other-project' };
    open((call) => (call.url.includes('/analytics?') ? reply(200, foreign) : undefined));
    withWindow();
    await click('live-analytics-load');
    expect(screen.getByTestId('live-analytics-error').textContent).toContain(
      'The service sent an unexpected answer',
    );
    expect(screen.queryByTestId('live-analytics-report')).toBeNull();
    expect(screen.getByTestId('live-analytics-empty').textContent).toBe(
      'No analytics report loaded.',
    );
    cleanup();

    expect(parseLiveAnalyticsResponse(ANALYTICS_BODY, PROJECT).ok).toBe(true);
    const fail = { ok: false, label: 'payload_invalid' };
    const body = ANALYTICS_BODY as unknown as {
      contract_version: number;
      project_id: string;
      report: Record<string, unknown> & {
        categories: Array<Record<string, unknown>>;
      };
    };
    expect(
      parseLiveAnalyticsResponse(
        { ...body, contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION - 1 },
        PROJECT,
      ),
    ).toEqual(fail);
    expect(parseLiveAnalyticsResponse(body, 'other-project')).toEqual(fail);
    expect(
      parseLiveAnalyticsResponse(
        {
          ...body,
          report: {
            ...body.report,
            contract_version: LIVE_ANALYTICS_CONTRACT_VERSION - 1,
          },
        },
        PROJECT,
      ),
    ).toEqual(fail);
    expect(
      parseLiveAnalyticsResponse(
        { ...body, report: { ...body.report, project_id: 'other-project' } },
        PROJECT,
      ),
    ).toEqual(fail);
    expect(
      parseLiveAnalyticsResponse({ ...body, report: { ...body.report, extra: true } }, PROJECT),
    ).toEqual(fail);

    const overview = body.report.categories[0]!;
    const records = (overview.metrics as Array<Record<string, unknown>>)[0]!;
    const unknownNumeric = {
      ...body,
      report: {
        ...body.report,
        categories: [
          {
            ...overview,
            metrics: [
              {
                ...records,
                totals: [{ label: 'unknown', value: 0 }],
              },
            ],
          },
          ...body.report.categories.slice(1),
        ],
      },
    };
    expect(parseLiveAnalyticsResponse(unknownNumeric, PROJECT)).toEqual(fail);
    const wrongUnit = {
      ...body,
      report: {
        ...body.report,
        categories: [
          { ...overview, metrics: [{ ...records, unit: 'tokens' }] },
          ...body.report.categories.slice(1),
        ],
      },
    };
    expect(parseLiveAnalyticsResponse(wrongUnit, PROJECT)).toEqual(fail);
    const outOfOrder = {
      ...body,
      report: {
        ...body.report,
        categories: [body.report.categories[1]!, body.report.categories[0]!],
      },
    };
    expect(parseLiveAnalyticsResponse(outOfOrder, PROJECT)).toEqual(fail);
    const badTruncation = {
      ...body,
      report: {
        ...body.report,
        categories: [{ ...overview, truncated: true }, ...body.report.categories.slice(1)],
      },
    };
    expect(parseLiveAnalyticsResponse(badTruncation, PROJECT)).toEqual(fail);
    const unsortedFilters = {
      ...body,
      report: {
        ...body.report,
        filters: [
          { dimension: 'model', value: 'model-a' },
          { dimension: 'provider', value: 'provider-a' },
        ],
      },
    };
    expect(parseLiveAnalyticsResponse(unsortedFilters, PROJECT)).toEqual(fail);
    const badFilterDimension = {
      ...body,
      report: {
        ...body.report,
        filters: [{ dimension: 'status', value: 'queued' }],
      },
    };
    expect(parseLiveAnalyticsResponse(badFilterDimension, PROJECT)).toEqual(fail);
  });

  it('refuses an invalid project token or request before any request', async () => {
    const calls: Call[] = [];
    const fetchImpl = (async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      return reply(200, ANALYTICS_BODY);
    }) as unknown as typeof fetch;
    expect(
      await fetchLiveAnalytics({
        apiBase: '',
        projectId: 'bad project',
        request: { windowStart: 100, windowEnd: 200 },
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    expect(
      await fetchLiveAnalytics({
        apiBase: '',
        projectId: PROJECT,
        request: { windowStart: 200, windowEnd: 100 },
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'request_invalid' });
    expect(
      await fetchLiveAnalytics({
        apiBase: '',
        projectId: PROJECT,
        request: {
          windowStart: 100,
          windowEnd: 200,
          comparisonStart: 10,
        },
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'request_invalid' });
    expect(
      await fetchLiveAnalytics({
        apiBase: '',
        projectId: PROJECT,
        request: {
          windowStart: 100,
          windowEnd: 200,
          filters: [
            { dimension: 'task', value: 'task-1' },
            { dimension: 'provider', value: 'provider-a' },
          ],
        },
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'request_invalid' });
    expect(
      await fetchLiveAnalytics({
        apiBase: '',
        projectId: PROJECT,
        request: {
          windowStart: 100,
          windowEnd: 200,
          filters: [{ dimension: 'task', value: 'bad value' }],
        },
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'request_invalid' });
    expect(calls).toHaveLength(0);
  });

  it('fails closed on prototype labels, out-of-order metric and label lists, duplicate filters and an over-bound unix second', () => {
    const fail = { ok: false, label: 'payload_invalid' };
    const overview = ANALYTICS_BODY.report.categories[0]!;
    const tasks = ANALYTICS_BODY.report.categories[1]!;
    const withCategories = (categories: unknown[]) => ({
      ...ANALYTICS_BODY,
      report: { ...ANALYTICS_BODY.report, categories },
    });
    for (const label of ['toString', 'constructor', '__proto__']) {
      expect(
        parseLiveAnalyticsResponse(
          withCategories([
            overview,
            { ...tasks, breakdown: [{ key: 'task-analytics', label, value: 3 }] },
            ...ANALYTICS_BODY.report.categories.slice(2),
          ]),
          PROJECT,
        ),
      ).toEqual(fail);
    }
    const reversedMetrics = {
      ...overview,
      metrics: [overview.metrics[1]!, overview.metrics[0]!],
    };
    expect(
      parseLiveAnalyticsResponse(
        withCategories([reversedMetrics, ...ANALYTICS_BODY.report.categories.slice(1)]),
        PROJECT,
      ),
    ).toEqual(fail);
    const reversedLabels = {
      ...overview,
      metrics: [
        {
          ...overview.metrics[0]!,
          totals: [
            { label: 'estimated', value: 1 },
            { label: 'calculated', value: 3 },
          ],
        },
      ],
    };
    expect(
      parseLiveAnalyticsResponse(
        withCategories([reversedLabels, ...ANALYTICS_BODY.report.categories.slice(1)]),
        PROJECT,
      ),
    ).toEqual(fail);
    const duplicateFilters = {
      ...ANALYTICS_BODY,
      report: {
        ...ANALYTICS_BODY.report,
        filters: [
          { dimension: 'task', value: 'task-analytics' },
          { dimension: 'task', value: 'task-analytics' },
        ],
      },
    };
    expect(parseLiveAnalyticsResponse(duplicateFilters, PROJECT)).toEqual(fail);
    const overBoundCaptured = {
      ...ANALYTICS_BODY,
      report: { ...ANALYTICS_BODY.report, captured_at: 1_000_000_000_000 },
    };
    expect(parseLiveAnalyticsResponse(overBoundCaptured, PROJECT)).toEqual(fail);
  });

  it('bounds unix seconds and duplicate filters in the query builder and maps a malformed 200 body to payload_invalid', async () => {
    expect(liveAnalyticsQuery({ windowStart: 0, windowEnd: 1_000_000_000_000 })).toEqual({
      ok: false,
      label: 'request_invalid',
    });
    expect(liveAnalyticsQuery({ windowStart: 0, windowEnd: 999_999_999_999 })).toEqual({
      ok: true,
      query: 'window_start=0&window_end=999999999999',
    });
    expect(
      liveAnalyticsQuery({
        windowStart: 100,
        windowEnd: 200,
        filters: [
          { dimension: 'task', value: 'task-a' },
          { dimension: 'task', value: 'task-a' },
        ],
      }),
    ).toEqual({ ok: false, label: 'request_invalid' });
    const calls: Call[] = [];
    const fetchImpl = (async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      return { ok: true, status: 200, text: async () => 'not json' };
    }) as unknown as typeof fetch;
    expect(
      await fetchLiveAnalytics({
        apiBase: '',
        projectId: PROJECT,
        request: { windowStart: 100, windowEnd: 200 },
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    expect(calls).toHaveLength(1);
    expect(
      await fetchLiveAnalytics({
        apiBase: '',
        projectId: PROJECT,
        request: { windowStart: 100, windowEnd: 1_000_000_000_000 },
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'request_invalid' });
    expect(calls).toHaveLength(1);
  });

  it('binds the live analytics contract version to the Rust telemetry contract', () => {
    const rust = readFileSync(
      path.resolve(here, '../../../../crates/impkeeper-core/src/lib.rs'),
      'utf8',
    );
    const match = rust.match(/pub const TELEMETRY_CONTRACT_VERSION: u32 = (\d+);/);
    expect(match).not.toBeNull();
    expect(Number(match![1])).toBe(LIVE_ANALYTICS_CONTRACT_VERSION);
    expect(LIVE_ANALYTICS_CONTRACT_VERSION).toBe(9);
  });
});
