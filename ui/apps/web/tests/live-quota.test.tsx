import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  LiveQuotaUsage,
  QUOTA_USAGE_LIMIT,
  listLiveQuotaUsage,
  parseLiveQuotaResponse,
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
const QUOTA_BODY = golden.write.quota_usage_list!.body as {
  contract_version: number;
  project_id: string;
  snapshots: Array<Record<string, unknown>>;
  truncated: boolean;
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
    if (url.endsWith(`/api/v1/projects/${PROJECT}/quota-usage`)) {
      return reply(200, QUOTA_BODY);
    }
    return reply(404, { error: 'not_found' });
  }) as unknown as typeof fetch;
  render(<LiveQuotaUsage apiBase="" project={PROJECT} fetchImpl={fetchImpl} />);
  return { calls };
}

async function click(testId: string) {
  await act(async () => {
    fireEvent.click(screen.getByTestId(testId));
  });
}

afterEach(() => {
  cleanup();
});

describe('live quota usage panel', () => {
  it('loads the recorded snapshots on demand and sends no request on mount', async () => {
    const { calls } = open();
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-quota-usage-empty').textContent).toBe(
      'No quota snapshots loaded.',
    );
    await click('live-quota-usage-load');
    expect(calls.map((call) => call.url)).toEqual([`/api/v1/projects/${PROJECT}/quota-usage`]);
    expect(calls[0]!.init.method).toBe('GET');
    expect(calls[0]!.init.credentials).toBe('same-origin');
    expect(calls[0]!.init.headers).toEqual({ Accept: 'application/json' });
    expect(calls[0]!.init.body).toBeUndefined();
    expect(screen.getByTestId('live-quota-usage').getAttribute('data-live-source')).toBe('live');
    expect(screen.getByTestId('live-quota-usage-note').textContent).toContain('never probes');

    // All five Rust-seeded rows render, in the server order, with labels.
    const rows = screen.getAllByTestId(/^live-quota-snapshot-/);
    expect(rows).toHaveLength(5);
    expect(rows.map((row) => row.getAttribute('data-quota-label'))).toEqual([
      'calculated',
      'unknown',
      'estimated',
      'reported',
      'reported',
    ]);

    const calculated = screen.getByTestId('live-quota-snapshot-account-anthropic:acct-2-session');
    expect(calculated.textContent).toContain('Calculated');
    expect(calculated.textContent).toContain('Calculated from local token accounting');
    expect(calculated.textContent).toContain('Window session');
    expect(calculated.textContent).toContain('Used 50 · Limit 10000');
    expect(calculated.textContent).toContain('Reset Not recorded');

    const reported = screen.getByTestId('live-quota-snapshot-account-openai:acct-1-session');
    expect(reported.textContent).toContain('Reported');
    expect(reported.textContent).toContain('Window 5h');
    expect(reported.textContent).toContain('recorded window label 5h');
    expect(reported.textContent).toContain('Used 300 · Limit 10000 · 3% used');
    expect(reported.textContent).toContain('Recorded 2026-01-01 00:00 UTC');

    const weekly = screen.getByTestId('live-quota-snapshot-account-openai:acct-1-weekly');
    expect(weekly.textContent).toContain('Window Weekly');
    expect(weekly.textContent).toContain('Used 20 · Limit 10000');
    expect(weekly.textContent).toContain('Reset Not recorded');

    const estimated = screen.getByTestId('live-quota-snapshot-account-local:acct-3-weekly');
    expect(estimated.textContent).toContain('Estimated');
    expect(estimated.textContent).toContain('Window weekly');
    expect(estimated.textContent).toContain('Reset 2026-01-01 02:00 UTC');
  });

  it('never renders an unknown row as zero', async () => {
    open();
    await click('live-quota-usage-load');
    const unknown = screen.getByTestId('live-quota-snapshot-account-gemini:acct-4-session');
    expect(unknown.textContent).toContain('Unknown');
    expect(unknown.textContent).toContain('Used Unknown · Limit Unknown');
    expect(unknown.textContent).toContain('Percent Unknown');
    expect(unknown.textContent).toContain('Reset Not recorded');
    expect(unknown.textContent).not.toContain('Used 0');
    expect(unknown.textContent).not.toContain('Limit 0');
    expect(unknown.textContent).not.toContain('0%');
  });

  it('shows the empty, error, stale and truncated states', async () => {
    let response: () => unknown = () => reply(200, { ...QUOTA_BODY, snapshots: [] });
    open((call) => (call.url.endsWith('/quota-usage') ? response() : undefined));
    await click('live-quota-usage-load');
    expect(screen.getByTestId('live-quota-usage-empty').textContent).toBe(
      'No quota snapshots recorded for this project.',
    );

    // A refusal with no loaded rows shows the fixed label and no stale note.
    response = () => reply(503, { error: 'source_unavailable' });
    await click('live-quota-usage-load');
    expect(screen.getByTestId('live-quota-usage-error').textContent).toContain(
      'The service cannot answer quota usage now',
    );
    expect(screen.queryByTestId('live-quota-usage-stale')).toBeNull();

    // Load rows, then fail a refresh: rows stay visible and are marked stale.
    response = () => reply(200, QUOTA_BODY);
    await click('live-quota-usage-load');
    expect(screen.getAllByTestId(/^live-quota-snapshot-/)).toHaveLength(5);
    response = () => reply(503, { error: 'source_unavailable' });
    await click('live-quota-usage-load');
    expect(screen.getAllByTestId(/^live-quota-snapshot-/)).toHaveLength(5);
    expect(screen.getByTestId('live-quota-usage-stale').textContent).toContain('stale');
    expect(screen.getByTestId('live-quota-usage-error')).toBeTruthy();

    // A truncated listing at the 256-row cap shows the truncation note and
    // clears the stale marker.
    const capped = Array.from({ length: QUOTA_USAGE_LIMIT }, (_, index) => ({
      ...QUOTA_BODY.snapshots[1]!,
      scope_ref: `gemini:acct-${index}`,
    }));
    response = () => reply(200, { ...QUOTA_BODY, snapshots: capped, truncated: true });
    await click('live-quota-usage-load');
    expect(screen.getByTestId('live-quota-usage-truncated').textContent).toContain('256');
    expect(screen.queryByTestId('live-quota-usage-stale')).toBeNull();
    expect(screen.queryByTestId('live-quota-usage-error')).toBeNull();
  });

  it('maps the owner, project, session and network refusals to fixed labels', async () => {
    const cases: [number | string, string, string][] = [
      [403, 'owner_required', 'Only the owner session can read quota usage'],
      [403, 'project not allowed', 'This session is not allowed to read that project'],
      [401, 'session expired or revoked', 'The session is no longer valid'],
      [403, 'route_not_allowed', 'This service does not allow that request'],
      [400, 'invalid_query', 'The service refused the request query'],
      ['throw', '', 'Not confirmed: the service did not answer'],
    ];
    for (const [status, label, text] of cases) {
      const { calls } = open((call) => {
        if (!call.url.endsWith('/quota-usage')) {
          return undefined;
        }
        return status === 'throw'
          ? Promise.reject(new TypeError('network lost'))
          : reply(status, { error: label });
      });
      await click('live-quota-usage-load');
      expect(calls).toHaveLength(1);
      expect(screen.getByTestId('live-quota-usage-error').textContent).toContain(text);
      cleanup();
    }
  });

  it('fails closed on a foreign project echo, a drifted shape and a wrong version', async () => {
    const foreign = { ...QUOTA_BODY, project_id: 'other-project' };
    open((call) => (call.url.endsWith('/quota-usage') ? reply(200, foreign) : undefined));
    await click('live-quota-usage-load');
    expect(screen.getByTestId('live-quota-usage-error').textContent).toContain(
      'The service sent an unexpected answer',
    );
    expect(screen.queryAllByTestId(/^live-quota-snapshot-/)).toHaveLength(0);
    expect(screen.getByTestId('live-quota-usage-empty').textContent).toBe(
      'No quota snapshots loaded.',
    );
    cleanup();

    const drifted = {
      ...QUOTA_BODY,
      snapshots: [{ ...QUOTA_BODY.snapshots[0]!, extra: true }],
    };
    open((call) => (call.url.endsWith('/quota-usage') ? reply(200, drifted) : undefined));
    await click('live-quota-usage-load');
    expect(screen.queryAllByTestId(/^live-quota-snapshot-/)).toHaveLength(0);
    cleanup();

    // The Rust golden wire body parses; a wrong contract version, an unknown
    // row carrying a number and a duplicate identity all fail closed.
    expect(parseLiveQuotaResponse(QUOTA_BODY, PROJECT).ok).toBe(true);
    expect(
      parseLiveQuotaResponse(
        { ...QUOTA_BODY, contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION - 1 },
        PROJECT,
      ),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    expect(parseLiveQuotaResponse(QUOTA_BODY, 'other-project')).toEqual({
      ok: false,
      label: 'payload_invalid',
    });
    expect(
      parseLiveQuotaResponse(
        {
          ...QUOTA_BODY,
          snapshots: [{ ...QUOTA_BODY.snapshots[1]!, used_value: 0 }],
        },
        PROJECT,
      ),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    expect(
      parseLiveQuotaResponse(
        { ...QUOTA_BODY, snapshots: [QUOTA_BODY.snapshots[0], QUOTA_BODY.snapshots[0]] },
        PROJECT,
      ),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    expect(parseLiveQuotaResponse({ ...QUOTA_BODY, truncated: true }, PROJECT)).toEqual({
      ok: false,
      label: 'payload_invalid',
    });
  });

  it('refuses an invalid project token before any request', async () => {
    const calls: Call[] = [];
    const fetchImpl = (async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      return reply(200, QUOTA_BODY);
    }) as unknown as typeof fetch;
    const answer = await listLiveQuotaUsage({
      apiBase: '',
      projectId: 'bad project',
      fetchImpl,
    });
    expect(answer).toEqual({ ok: false, label: 'payload_invalid' });
    expect(calls).toHaveLength(0);
  });
});
