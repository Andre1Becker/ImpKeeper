import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  LIVE_ETA_COARSE_STAGES,
  LIVE_ETA_HISTORY_LIMIT,
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  LiveEta,
  etaLocalTimeZone,
  fetchLiveEta,
  liveEtaPrimaryText,
  liveEtaWindowText,
  parseLiveEtaResponse,
  type LiveEtaValue,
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
const ETA_BODY = golden.write.eta_report!.body as {
  contract_version: number;
  project_id: string;
  task_id: string;
  eta: Record<string, unknown>;
  history: Array<Record<string, unknown>>;
};
const TASK = ETA_BODY.task_id;
const NOW = 1767225600;

type Call = { url: string; init: RequestInit };

const reply = (status: number, body: unknown) => ({
  ok: status < 300,
  status,
  text: async () => JSON.stringify(body),
});

function open(answer: (call: Call) => unknown = () => undefined, initialTask = '') {
  const calls: Call[] = [];
  const fetchImpl = (async (url: string, init: RequestInit = {}) => {
    const call = { url, init };
    calls.push(call);
    const override = answer(call);
    if (override !== undefined) {
      return override;
    }
    if (url === `/api/v1/projects/${PROJECT}/tasks/${TASK}/eta`) {
      return reply(200, ETA_BODY);
    }
    return reply(404, { error: 'not_found' });
  }) as unknown as typeof fetch;
  render(<LiveEta apiBase="" project={PROJECT} fetchImpl={fetchImpl} />);
  if (initialTask !== '') {
    fireEvent.change(screen.getByTestId('live-eta-task'), { target: { value: initialTask } });
  }
  return { calls };
}

async function click(testId: string) {
  await act(async () => {
    fireEvent.click(screen.getByTestId(testId));
  });
}

function deadlineEta(over: Record<string, unknown> = {}) {
  return {
    project_id: PROJECT,
    task_id: TASK,
    scope: 'task',
    scope_ref: '',
    source: 'deadline',
    computed_at: NOW,
    estimated_at: NOW + 3600,
    rounded_estimated_at: NOW + 3600,
    remaining_seconds: 3600,
    earliest_at: null,
    latest_at: NOW + 3600,
    coarse_stage: 'under1_hour',
    agent_hint: null,
    sample_size: null,
    ...over,
  };
}

function historicalEta(over: Record<string, unknown> = {}) {
  return {
    project_id: PROJECT,
    task_id: TASK,
    scope: 'task',
    scope_ref: '',
    source: 'historical',
    computed_at: NOW,
    estimated_at: NOW + 3600,
    rounded_estimated_at: NOW + 3600,
    remaining_seconds: 3600,
    earliest_at: NOW + 1800,
    latest_at: NOW + 5400,
    coarse_stage: 'under1_hour',
    agent_hint: { remaining_seconds: 1800, model: 'model-a', attempt: 2 },
    sample_size: 5,
    ...over,
  };
}

function unknownEta() {
  return {
    project_id: PROJECT,
    task_id: TASK,
    scope: 'task',
    scope_ref: '',
    source: 'unknown',
    computed_at: 0,
    estimated_at: null,
    rounded_estimated_at: null,
    remaining_seconds: null,
    earliest_at: null,
    latest_at: null,
    coarse_stage: 'unknown',
    agent_hint: null,
    sample_size: null,
  };
}

function body(over: Record<string, unknown> = {}) {
  return {
    contract_version: ETA_BODY.contract_version,
    project_id: PROJECT,
    task_id: TASK,
    eta: deadlineEta(),
    history: [deadlineEta()],
    ...over,
  };
}

afterEach(() => {
  cleanup();
});

describe('live ETA client', () => {
  it('parses the Rust golden body and bounds', () => {
    expect(ETA_BODY.contract_version).toBe(LIVE_PRODUCT_API_CONTRACT_VERSION);
    expect(LIVE_ETA_HISTORY_LIMIT).toBe(64);
    const parsed = parseLiveEtaResponse(ETA_BODY, PROJECT, TASK);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.eta.source).toBe('deadline');
      expect(parsed.value.eta.coarse_stage).toBe('under1_hour');
      expect(parsed.value.history).toHaveLength(ETA_BODY.history.length);
      expect(parsed.value.eta.remaining_seconds).toBe(3600);
    }
    const unknown = parseLiveEtaResponse(
      body({ eta: unknownEta(), history: [unknownEta()] }),
      PROJECT,
      TASK,
    );
    expect(unknown.ok).toBe(true);
    const historical = parseLiveEtaResponse(
      body({ eta: historicalEta(), history: [historicalEta()] }),
      PROJECT,
      TASK,
    );
    expect(historical.ok).toBe(true);
  });

  it('fails closed on wrapper and row drift', () => {
    const fail = { ok: false, label: 'payload_invalid' };
    const tooMany = Array.from({ length: LIVE_ETA_HISTORY_LIMIT + 1 }, () => deadlineEta());
    const cases: Array<[string, unknown, string, string]> = [
      ['wrapper extra key', body({ extra: 1 }), PROJECT, TASK],
      ['wrong wrapper contract version', body({ contract_version: 32 }), PROJECT, TASK],
      ['foreign project echo', body({ project_id: 'project-b' }), PROJECT, TASK],
      ['foreign task echo', body({ task_id: 'task-beta' }), PROJECT, TASK],
      ['requested task differs from body', body(), PROJECT, 'task-beta'],
      [
        'row project echo drift',
        body({ eta: deadlineEta({ project_id: 'project-b' }) }),
        PROJECT,
        TASK,
      ],
      [
        'history row echo drift',
        body({ history: [deadlineEta({ task_id: 'task-beta' })] }),
        PROJECT,
        TASK,
      ],
      ['history over bound', body({ history: tooMany }), PROJECT, TASK],
      [
        'eta scope not task',
        body({ eta: deadlineEta({ scope: 'attempt', scope_ref: '1' }) }),
        PROJECT,
        TASK,
      ],
      ['task scope with ref', body({ eta: deadlineEta({ scope_ref: 'x' }) }), PROJECT, TASK],
      [
        'attempt ref padded',
        body({ eta: deadlineEta({ scope: 'attempt', scope_ref: '01' }) }),
        PROJECT,
        TASK,
      ],
      [
        'slot ref bad token',
        body({ eta: deadlineEta({ scope: 'slot', scope_ref: 'bad slot' }) }),
        PROJECT,
        TASK,
      ],
      ['unknown scope', body({ eta: deadlineEta({ scope: 'other' }) }), PROJECT, TASK],
      ['prototype scope label', body({ eta: deadlineEta({ scope: 'toString' }) }), PROJECT, TASK],
      ['prototype source label', body({ eta: deadlineEta({ source: 'toString' }) }), PROJECT, TASK],
      [
        'prototype stage label',
        body({ eta: deadlineEta({ coarse_stage: 'toString' }) }),
        PROJECT,
        TASK,
      ],
      [
        'event stage wording refused',
        body({ eta: deadlineEta({ coarse_stage: 'under_1_hour' }) }),
        PROJECT,
        TASK,
      ],
      [
        'unknown source with estimated',
        body({ eta: { ...unknownEta(), estimated_at: NOW } }),
        PROJECT,
        TASK,
      ],
      [
        'unknown source with remaining',
        body({ eta: { ...unknownEta(), remaining_seconds: 0 } }),
        PROJECT,
        TASK,
      ],
      [
        'unknown source with sample',
        body({ eta: { ...unknownEta(), sample_size: 5 } }),
        PROJECT,
        TASK,
      ],
      [
        'unknown source with stage',
        body({ eta: { ...unknownEta(), coarse_stage: 'under1_hour' } }),
        PROJECT,
        TASK,
      ],
      [
        'agent estimate without hint',
        body({ eta: { ...unknownEta(), source: 'agent estimate' } }),
        PROJECT,
        TASK,
      ],
      [
        'rounded off grid',
        body({ eta: deadlineEta({ rounded_estimated_at: NOW + 3601 }) }),
        PROJECT,
        TASK,
      ],
      ['remaining mismatch', body({ eta: deadlineEta({ remaining_seconds: 1 }) }), PROJECT, TASK],
      [
        'coarse stage mismatch',
        body({ eta: deadlineEta({ coarse_stage: 'under4_hours' }) }),
        PROJECT,
        TASK,
      ],
      [
        'deadline lower bound',
        body({ eta: deadlineEta({ earliest_at: NOW + 300 }) }),
        PROJECT,
        TASK,
      ],
      [
        'deadline latest mismatch',
        body({ eta: deadlineEta({ latest_at: NOW + 7200 }) }),
        PROJECT,
        TASK,
      ],
      ['deadline with sample', body({ eta: deadlineEta({ sample_size: 5 }) }), PROJECT, TASK],
      [
        'historical without window',
        body({ eta: historicalEta({ earliest_at: null }) }),
        PROJECT,
        TASK,
      ],
      [
        'historical below min samples',
        body({ eta: historicalEta({ sample_size: 4 }) }),
        PROJECT,
        TASK,
      ],
      [
        'historical inverted window',
        body({ eta: historicalEta({ earliest_at: NOW + 7200 }) }),
        PROJECT,
        TASK,
      ],
      ['sample zero', body({ eta: deadlineEta({ sample_size: 0 }) }), PROJECT, TASK],
      [
        'partial hint',
        body({ eta: historicalEta({ agent_hint: { remaining_seconds: 1800 } }) }),
        PROJECT,
        TASK,
      ],
      [
        'over-bound hint',
        body({
          eta: historicalEta({
            agent_hint: { remaining_seconds: 2_592_001, model: 'm', attempt: 1 },
          }),
        }),
        PROJECT,
        TASK,
      ],
      [
        'hint model bad token',
        body({
          eta: historicalEta({
            agent_hint: { remaining_seconds: 1, model: 'bad model', attempt: 1 },
          }),
        }),
        PROJECT,
        TASK,
      ],
      [
        'hint zero seconds',
        body({
          eta: historicalEta({ agent_hint: { remaining_seconds: 0, model: 'm', attempt: 1 } }),
        }),
        PROJECT,
        TASK,
      ],
      [
        'display bound exceeded',
        body({ eta: deadlineEta({ computed_at: 8_640_000_000_001, remaining_seconds: 0 }) }),
        PROJECT,
        TASK,
      ],
      ['extra eta key', body({ eta: { ...deadlineEta(), extra: 1 } }), PROJECT, TASK],
      [
        'missing hint key',
        body({ eta: historicalEta({ agent_hint: { remaining_seconds: 1, model: 'm' } }) }),
        PROJECT,
        TASK,
      ],
      [
        'wrong value type',
        body({ eta: deadlineEta({ remaining_seconds: '3600' }) }),
        PROJECT,
        TASK,
      ],
    ];
    for (const [name, input, project, task] of cases) {
      expect(parseLiveEtaResponse(input, project, task), name).toEqual(fail);
    }
  });

  it('validates the coarse stage vocabulary against the read-model labels', () => {
    expect([...LIVE_ETA_COARSE_STAGES]).toEqual([
      'unknown',
      'under15_min',
      'under1_hour',
      'under4_hours',
      'under1_day',
      'later',
    ]);
    for (const stage of LIVE_ETA_COARSE_STAGES) {
      if (stage === 'unknown' || stage === 'later') {
        continue;
      }
      expect(
        parseLiveEtaResponse(
          body({ eta: deadlineEta({ coarse_stage: stage }), history: [] }),
          PROJECT,
          TASK,
        ).ok,
      ).toBe(stage === 'under1_hour');
    }
  });

  it('refuses invalid project or task tokens before any request and sends one GET', async () => {
    const calls: Call[] = [];
    const fetchImpl = (async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      return reply(200, ETA_BODY);
    }) as unknown as typeof fetch;
    const badProject = await fetchLiveEta({
      apiBase: '',
      projectId: 'bad project',
      taskId: TASK,
      fetchImpl,
    });
    expect(badProject).toEqual({ ok: false, label: 'payload_invalid' });
    const badTask = await fetchLiveEta({
      apiBase: '',
      projectId: PROJECT,
      taskId: 'bad task',
      fetchImpl,
    });
    expect(badTask).toEqual({ ok: false, label: 'payload_invalid' });
    expect(calls).toHaveLength(0);
    const good = await fetchLiveEta({ apiBase: '', projectId: PROJECT, taskId: TASK, fetchImpl });
    expect(good.ok).toBe(true);
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(`/api/v1/projects/${PROJECT}/tasks/${TASK}/eta`);
    expect(calls[0]!.init.method).toBe('GET');
    expect(calls[0]!.init.credentials).toBe('same-origin');
    expect(calls[0]!.init.headers).toEqual({ Accept: 'application/json' });
    expect(calls[0]!.init.body).toBeUndefined();
  });

  it('maps malformed bodies, service labels and transport failures', async () => {
    const malformed = (async () => ({
      status: 200,
      ok: true,
      text: async () => 'not json',
    })) as unknown as typeof fetch;
    expect(
      await fetchLiveEta({ apiBase: '', projectId: PROJECT, taskId: TASK, fetchImpl: malformed }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    const refused = (async () => ({
      status: 503,
      ok: false,
      text: async () => JSON.stringify({ error: 'source_unavailable' }),
    })) as unknown as typeof fetch;
    expect(
      await fetchLiveEta({ apiBase: '', projectId: PROJECT, taskId: TASK, fetchImpl: refused }),
    ).toEqual({ ok: false, label: 'source_unavailable' });
    const offline = (async () => {
      throw new TypeError('network lost');
    }) as unknown as typeof fetch;
    expect(
      await fetchLiveEta({ apiBase: '', projectId: PROJECT, taskId: TASK, fetchImpl: offline }),
    ).toEqual({ ok: false, label: 'network_error' });
    const drifted = (async () => reply(200, body({ extra: 1 }))) as unknown as typeof fetch;
    expect(
      await fetchLiveEta({ apiBase: '', projectId: PROJECT, taskId: TASK, fetchImpl: drifted }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
  });

  it('formats the primary value and window from the read model', () => {
    const value = parseLiveEtaResponse(ETA_BODY, PROJECT, TASK);
    expect(value.ok).toBe(true);
    if (value.ok) {
      expect(liveEtaPrimaryText(value.value.eta, NOW, 'UTC')).toBe('ca. 01:00');
      expect(liveEtaWindowText(value.value.eta, NOW, 'UTC')).toBe(
        'Latest bound 01:00 · no lower bound recorded',
      );
    }
    const historical = parseLiveEtaResponse(
      body({ eta: historicalEta(), history: [historicalEta()] }),
      PROJECT,
      TASK,
    );
    expect(historical.ok).toBe(true);
    if (historical.ok) {
      expect(liveEtaWindowText(historical.value.eta, NOW, 'UTC')).toBe('00:30 to 01:30');
    }
    const unknown = parseLiveEtaResponse(body({ eta: unknownEta(), history: [] }), PROJECT, TASK);
    expect(unknown.ok).toBe(true);
    if (unknown.ok) {
      expect(liveEtaPrimaryText(unknown.value.eta, NOW, 'UTC')).toBeNull();
      expect(liveEtaWindowText(unknown.value.eta, NOW, 'UTC')).toBe('No window recorded');
    }
  });
});

describe('live ETA panel', () => {
  it('loads the report on demand, sends no mount request and renders the golden model', async () => {
    const { calls } = open(undefined, TASK);
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-eta-empty').textContent).toBe('No ETA loaded.');
    expect(screen.getByTestId('live-eta').getAttribute('data-live-source')).toBe('live');
    expect(screen.getByTestId('live-eta-note').textContent).toContain(
      'never estimates or recomputes a value',
    );
    await click('live-eta-load');
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(`/api/v1/projects/${PROJECT}/tasks/${TASK}/eta`);
    expect(calls[0]!.init.method).toBe('GET');
    expect(calls[0]!.init.credentials).toBe('same-origin');
    expect(calls[0]!.init.headers).toEqual({ Accept: 'application/json' });
    expect(calls[0]!.init.body).toBeUndefined();
    const expectedPrimary = liveEtaPrimaryText(
      ETA_BODY.eta as unknown as LiveEtaValue,
      ETA_BODY.eta.computed_at as number,
      etaLocalTimeZone(),
    );
    expect(screen.getByTestId('live-eta-value-primary').textContent).toBe(
      `${expectedPrimary} · Deadline`,
    );
    expect(screen.getByTestId('live-eta-value-source').textContent).toBe('Deadline');
    expect(screen.getByTestId('live-eta-value-stage').textContent).toBe('Under 1 hour');
    expect(screen.getByTestId('live-eta-value-zone').textContent).not.toBe('');
    expect(screen.getAllByTestId(/^live-eta-history-row-/)).toHaveLength(ETA_BODY.history.length);
  });

  it('shows the historical window, sample size and advisory agent hint', async () => {
    const historical = body({
      eta: historicalEta(),
      history: [historicalEta()],
    });
    open((call) => (call.url.endsWith('/eta') ? reply(200, historical) : undefined), TASK);
    await click('live-eta-load');
    expect(screen.getByTestId('live-eta-value-source').textContent).toBe('Historical');
    expect(screen.getByTestId('live-eta-value-sample').textContent).toBe('5');
    expect(screen.getByTestId('live-eta-value-window').textContent).toContain('to');
    expect(screen.getByTestId('live-eta-value-agent-hint').textContent).toContain(
      'does not replace the value above',
    );
    expect(screen.getByTestId('live-eta-value-remaining').textContent).toContain(
      'recorded remaining time',
    );
  });

  it('renders an unknown value as unknown and never as zero', async () => {
    const unknown = body({ eta: unknownEta(), history: [] });
    open((call) => (call.url.endsWith('/eta') ? reply(200, unknown) : undefined), TASK);
    await click('live-eta-load');
    expect(screen.getByTestId('live-eta-value-primary').textContent).toBe('ETA unknown');
    expect(screen.getByTestId('live-eta-value-basis').textContent).toContain('No recorded basis');
    const computed = screen.getByTestId('live-eta-value-computed');
    expect(computed.textContent).toBe('Not computed');
    expect(computed.textContent).not.toContain('1970');
    const detail = screen.getByTestId('live-eta-value');
    expect(detail.textContent).not.toContain('1970');
    expect(detail.textContent).not.toMatch(/(^|\D)0(\D|$)/);
    expect(screen.getByTestId('live-eta-history-empty').textContent).toBe('No recorded ETA rows.');
  });

  it('refuses an invalid task id locally without a request', async () => {
    const { calls } = open();
    await click('live-eta-load');
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-eta-input-error').textContent).toContain(
      'Enter a task id of the connected project',
    );
    fireEvent.change(screen.getByTestId('live-eta-task'), { target: { value: 'bad task' } });
    await click('live-eta-load');
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-eta-input-error').textContent).toContain(
      'Enter a task id of the connected project',
    );
  });

  it('shows a loading state while the request is in flight', async () => {
    let release: (value: unknown) => void = () => {};
    const pending = new Promise<unknown>((resolve) => {
      release = resolve;
    });
    const { calls } = open((call) => (call.url.endsWith('/eta') ? pending : undefined), TASK);
    await act(async () => {
      fireEvent.click(screen.getByTestId('live-eta-load'));
    });
    expect(calls).toHaveLength(1);
    expect(screen.getByTestId('live-eta-loading').textContent).toBe('Loading ETA…');
    expect(screen.getByTestId('live-eta-load').hasAttribute('disabled')).toBe(true);
    await act(async () => {
      release(reply(200, ETA_BODY));
      await pending;
    });
    expect(screen.queryByTestId('live-eta-loading')).toBeNull();
    expect(screen.getByTestId('live-eta-value')).toBeTruthy();
  });

  it('keeps loaded rows and marks them stale after a failed refresh', async () => {
    let fail = false;
    open((call) => {
      if (!call.url.endsWith('/eta')) {
        return undefined;
      }
      return fail ? reply(503, { error: 'source_unavailable' }) : reply(200, ETA_BODY);
    }, TASK);
    await click('live-eta-load');
    expect(screen.getByTestId('live-eta-value')).toBeTruthy();
    fail = true;
    await click('live-eta-load');
    expect(screen.getByTestId('live-eta-error').textContent).toContain('cannot answer the ETA now');
    expect(screen.getByTestId('live-eta-value')).toBeTruthy();
    expect(screen.getByTestId('live-eta-stale').textContent).toContain('may be stale');
    fail = false;
    await click('live-eta-load');
    expect(screen.queryByTestId('live-eta-stale')).toBeNull();
    expect(screen.queryByTestId('live-eta-error')).toBeNull();
  });

  it('renders not_found and payload_invalid labels', async () => {
    let status = 404;
    let payload: unknown = { error: 'not_found' };
    open((call) => (call.url.endsWith('/eta') ? reply(status, payload) : undefined), TASK);
    await click('live-eta-load');
    expect(screen.getByTestId('live-eta-error').textContent).toContain(
      'No task with that id exists',
    );
    status = 200;
    payload = body({ extra: 1 });
    await click('live-eta-load');
    expect(screen.getByTestId('live-eta-error').textContent).toContain('unexpected answer');
    expect(screen.queryByTestId('live-eta-value')).toBeNull();
  });
});
