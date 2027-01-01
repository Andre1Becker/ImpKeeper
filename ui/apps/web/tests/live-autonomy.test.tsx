import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  LIVE_AUTONOMY_ACTIONS,
  LIVE_AUTONOMY_CLEAR_BODY_KEYS,
  LIVE_AUTONOMY_CONFLICT,
  LIVE_AUTONOMY_LEVELS,
  LIVE_AUTONOMY_RESPONSE_KEYS,
  LIVE_AUTONOMY_SET_BODY_KEYS,
  LIVE_AUTONOMY_SOURCES,
  LIVE_AUTONOMY_STATE_KEYS,
  LIVE_AUTONOMY_WRITE_RESPONSE_KEYS,
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  LiveAutonomy,
  fetchLiveProjectAutonomy,
  parseLiveAutonomyResponse,
  parseLiveAutonomyState,
  parseLiveAutonomyWriteResponse,
  writeLiveProjectAutonomy,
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
const GET_BODY = golden.write.project_autonomy_get!.body as Record<string, unknown> & {
  contract_version: number;
  project_id: string;
  autonomy: Record<string, unknown>;
};
const SET_BODY = golden.write.project_autonomy_set!.body as Record<string, unknown> & {
  contract_version: number;
  project_id: string;
  action: string;
  autonomy: Record<string, unknown>;
  audit_recorded: boolean;
};
const CONFLICT_BODY = golden.write.project_autonomy_conflict!.body;
const CSRF = 'csrf-autonomy-token';

type Call = { url: string; init: RequestInit };
type Handler = (call: Call) => unknown;

const reply = (status: number, body: unknown) => ({
  ok: status < 300,
  status,
  text: async () => JSON.stringify(body),
});

async function click(testId: string) {
  await act(async () => {
    fireEvent.click(screen.getByTestId(testId));
  });
}

function open(handler: Handler = () => undefined) {
  const calls: Call[] = [];
  const fetchImpl = (async (url: string, init: RequestInit = {}) => {
    const call = { url, init };
    calls.push(call);
    const override = handler(call);
    if (override !== undefined) {
      return override;
    }
    if (url === `/api/v1/projects/${PROJECT}/autonomy`) {
      if (init.method === 'POST') {
        return reply(200, SET_BODY);
      }
      return reply(200, calls.length > 1 ? SET_BODY : GET_BODY);
    }
    return reply(404, { error: 'not_found' });
  }) as unknown as typeof fetch;
  render(<LiveAutonomy apiBase="" project={PROJECT} csrfToken={CSRF} fetchImpl={fetchImpl} />);
  return { calls };
}

function state(over: Record<string, unknown> = {}) {
  return {
    scope: 'project',
    slug: PROJECT,
    override: null,
    effective: 'developer',
    source: 'profile',
    ...over,
  };
}

function readBody(over: Record<string, unknown> = {}) {
  return {
    contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
    project_id: PROJECT,
    autonomy: state(),
    ...over,
  };
}

function writeBody(over: Record<string, unknown> = {}) {
  return {
    contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
    project_id: PROJECT,
    action: 'set',
    autonomy: state({ override: 'operator', effective: 'operator', source: 'project_override' }),
    audit_recorded: true,
    ...over,
  };
}

afterEach(() => {
  cleanup();
});

describe('live project autonomy client', () => {
  it('mirrors the constant vocabularies and parses the Rust golden bodies', () => {
    expect([...LIVE_AUTONOMY_LEVELS]).toEqual([
      'observer',
      'assistant',
      'developer',
      'operator',
      'autonomous',
    ]);
    expect([...LIVE_AUTONOMY_SOURCES]).toEqual([
      'project_override',
      'profile_override',
      'profile',
      'default',
    ]);
    expect([...LIVE_AUTONOMY_ACTIONS]).toEqual(['set', 'clear']);
    expect([...LIVE_AUTONOMY_STATE_KEYS]).toEqual([
      'scope',
      'slug',
      'override',
      'effective',
      'source',
    ]);
    expect([...LIVE_AUTONOMY_RESPONSE_KEYS]).toEqual([
      'contract_version',
      'project_id',
      'autonomy',
    ]);
    expect([...LIVE_AUTONOMY_WRITE_RESPONSE_KEYS]).toEqual([
      'contract_version',
      'project_id',
      'action',
      'autonomy',
      'audit_recorded',
    ]);
    expect([...LIVE_AUTONOMY_SET_BODY_KEYS]).toEqual(['action', 'level', 'expected_version']);
    expect([...LIVE_AUTONOMY_CLEAR_BODY_KEYS]).toEqual(['action', 'expected_version']);
    expect(LIVE_AUTONOMY_CONFLICT).toBe('autonomy_conflict');
    expect(golden.write.project_autonomy_get!.status).toBe(200);
    expect(golden.write.project_autonomy_set!.status).toBe(200);
    expect(golden.write.project_autonomy_conflict!.status).toBe(409);
    expect(CONFLICT_BODY).toEqual({ error: 'autonomy_conflict' });
    const parsed = parseLiveAutonomyResponse(GET_BODY, PROJECT);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.contract_version).toBe(LIVE_PRODUCT_API_CONTRACT_VERSION);
      expect(parsed.value.project_id).toBe(PROJECT);
      expect(parsed.value.autonomy.override).toBeNull();
      expect(parsed.value.autonomy.effective).toBe('developer');
      expect(parsed.value.autonomy.source).toBe('profile');
    }
    const written = parseLiveAutonomyWriteResponse(SET_BODY, PROJECT, 'set');
    expect(written.ok).toBe(true);
    if (written.ok) {
      expect(written.value.action).toBe('set');
      expect(written.value.audit_recorded).toBe(true);
      expect(written.value.autonomy.override).toBe('operator');
      expect(written.value.autonomy.effective).toBe('operator');
      expect(written.value.autonomy.source).toBe('project_override');
    }
    const cleared = parseLiveAutonomyWriteResponse(
      writeBody({ action: 'clear', autonomy: state() }),
      PROJECT,
      'clear',
    );
    expect(cleared.ok).toBe(true);
  });

  it('fails closed on state drift', () => {
    const cases: Array<[string, unknown]> = [
      ['not an object', null],
      ['array', []],
      ['missing key', { scope: 'project', slug: PROJECT, override: null, effective: 'developer' }],
      ['extra key', state({ extra: 1 })],
      ['wrong scope', state({ scope: 'profile' })],
      ['profile scope', state({ scope: 'agent_profile' })],
      ['empty slug', state({ slug: '' })],
      ['slug with space', state({ slug: 'bad slug' })],
      ['slug with colon', state({ slug: 'bad:slug' })],
      ['slug too long', state({ slug: 'a'.repeat(65) })],
      ['slug not a string', state({ slug: 7 })],
      ['unknown override', state({ override: 'commander' })],
      ['override prototype label', state({ override: 'toString' })],
      ['override number', state({ override: 1 })],
      ['override empty string', state({ override: '' })],
      [
        'missing override key',
        { scope: 'project', slug: PROJECT, effective: 'developer', source: 'profile' },
      ],
      ['unknown effective', state({ effective: 'commander' })],
      ['prototype effective', state({ effective: 'constructor' })],
      ['unknown source', state({ source: 'made_up' })],
      ['prototype source', state({ source: 'toString' })],
      [
        'missing source',
        { scope: 'project', slug: PROJECT, override: null, effective: 'developer' },
      ],
    ];
    for (const [name, input] of cases) {
      expect(parseLiveAutonomyState(input), name).toBeNull();
    }
    for (const level of LIVE_AUTONOMY_LEVELS) {
      expect(parseLiveAutonomyState(state({ override: level, effective: level }))).not.toBeNull();
    }
    for (const source of LIVE_AUTONOMY_SOURCES) {
      expect(parseLiveAutonomyState(state({ source }))).not.toBeNull();
    }
  });

  it('fails closed on wrapper drift, wrong versions and foreign echoes', () => {
    const fail = { ok: false, label: 'payload_invalid' };
    const readCases: Array<[string, unknown, string]> = [
      ['wrapper extra key', readBody({ extra: 1 }), PROJECT],
      ['wrapper missing key', { contract_version: 35, project_id: PROJECT }, PROJECT],
      ['old contract version', readBody({ contract_version: 33 }), PROJECT],
      ['future contract version', readBody({ contract_version: 36 }), PROJECT],
      ['string contract version', readBody({ contract_version: '34' }), PROJECT],
      ['foreign project echo', readBody({ project_id: 'project-b' }), PROJECT],
      ['foreign slug echo', readBody({ autonomy: state({ slug: 'project-b' }) }), PROJECT],
      ['invalid expected project', readBody(), 'bad project'],
      ['invalid state', readBody({ autonomy: state({ effective: 'commander' }) }), PROJECT],
      ['autonomy extra key', readBody({ autonomy: state({ extra: 1 }) }), PROJECT],
      ['autonomy not an object', readBody({ autonomy: [] }), PROJECT],
    ];
    for (const [name, input, expected] of readCases) {
      expect(parseLiveAutonomyResponse(input, expected), name).toEqual(fail);
    }
    const writeCases: Array<[string, unknown, string, 'set' | 'clear']> = [
      ['wrapper extra key', writeBody({ extra: 1 }), PROJECT, 'set'],
      [
        'wrapper missing key',
        { contract_version: 35, project_id: PROJECT, action: 'set', autonomy: state() },
        PROJECT,
        'set',
      ],
      ['old contract version', writeBody({ contract_version: 33 }), PROJECT, 'set'],
      ['foreign project echo', writeBody({ project_id: 'project-b' }), PROJECT, 'set'],
      ['foreign slug echo', writeBody({ autonomy: state({ slug: 'project-b' }) }), PROJECT, 'set'],
      ['action echo mismatch', writeBody({ action: 'clear' }), PROJECT, 'set'],
      ['unknown action echo', writeBody({ action: 'delete' }), PROJECT, 'set'],
      ['non-boolean audit_recorded', writeBody({ audit_recorded: 'true' }), PROJECT, 'set'],
      [
        'missing audit_recorded',
        { contract_version: 35, project_id: PROJECT, action: 'set', autonomy: state() },
        PROJECT,
        'set',
      ],
      ['invalid state', writeBody({ autonomy: state({ override: 'commander' }) }), PROJECT, 'set'],
      ['invalid expected project', writeBody(), 'bad project', 'set'],
    ];
    for (const [name, input, expected, action] of writeCases) {
      expect(parseLiveAutonomyWriteResponse(input, expected, action), name).toEqual(fail);
    }
  });

  it('refuses invalid input before any request and sends one GET', async () => {
    const calls: Call[] = [];
    const fetchImpl = (async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      return reply(200, GET_BODY);
    }) as unknown as typeof fetch;
    expect(
      await fetchLiveProjectAutonomy({ apiBase: '', projectId: 'bad project', fetchImpl }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    expect(calls).toHaveLength(0);
    const good = await fetchLiveProjectAutonomy({ apiBase: '', projectId: PROJECT, fetchImpl });
    expect(good.ok).toBe(true);
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(`/api/v1/projects/${PROJECT}/autonomy`);
    expect(calls[0]!.init.method).toBe('GET');
    expect(calls[0]!.init.credentials).toBe('same-origin');
    expect(calls[0]!.init.headers).toEqual({ Accept: 'application/json' });
    expect(calls[0]!.init.body).toBeUndefined();
  });

  it('sends one exact POST with the CSRF header and surfaces the conflict label', async () => {
    const calls: Call[] = [];
    let answer: unknown = reply(200, SET_BODY);
    const fetchImpl = (async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      return answer;
    }) as unknown as typeof fetch;
    const base = { apiBase: '', projectId: PROJECT, csrfToken: CSRF, fetchImpl };
    // Invalid requests are refused before any request is sent.
    for (const invalid of [
      { ...base, csrfToken: '' },
      { ...base, projectId: 'bad project' },
      { ...base, action: 'set' as const, level: undefined, expectedVersion: null },
      { ...base, action: 'set' as const, level: null, expectedVersion: null },
      { ...base, action: 'clear' as const, level: 'operator' as const, expectedVersion: null },
      {
        ...base,
        action: 'set' as const,
        level: 'commander' as unknown as 'operator',
        expectedVersion: null,
      },
      {
        ...base,
        action: 'set' as const,
        level: 'operator' as const,
        expectedVersion: 'commander' as unknown as 'operator',
      },
      {
        ...base,
        action: 'delete' as unknown as 'set',
        level: 'operator' as const,
        expectedVersion: null,
      },
    ]) {
      const refused = await writeLiveProjectAutonomy(invalid);
      expect(refused).toEqual({ ok: false, label: 'payload_invalid' });
    }
    expect(calls).toHaveLength(0);

    const set = await writeLiveProjectAutonomy({
      ...base,
      action: 'set',
      level: 'operator',
      expectedVersion: null,
    });
    expect(set.ok).toBe(true);
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(`/api/v1/projects/${PROJECT}/autonomy`);
    expect(calls[0]!.init.method).toBe('POST');
    expect(calls[0]!.init.credentials).toBe('same-origin');
    expect(calls[0]!.init.headers).toEqual({
      Accept: 'application/json',
      'Content-Type': 'application/json',
      'X-CSRF-Token': CSRF,
    });
    expect(JSON.parse(calls[0]!.init.body as string)).toEqual({
      action: 'set',
      level: 'operator',
      expected_version: null,
    });

    answer = reply(200, writeBody({ action: 'clear', autonomy: state() }));
    const clear = await writeLiveProjectAutonomy({
      ...base,
      action: 'clear',
      level: null,
      expectedVersion: 'operator',
    });
    expect(clear.ok).toBe(true);
    expect(calls).toHaveLength(2);
    expect(JSON.parse(calls[1]!.init.body as string)).toEqual({
      action: 'clear',
      expected_version: 'operator',
    });

    answer = reply(409, CONFLICT_BODY);
    const stale = await writeLiveProjectAutonomy({
      ...base,
      action: 'set',
      level: 'observer',
      expectedVersion: 'autonomous',
    });
    expect(stale).toEqual({ ok: false, label: 'autonomy_conflict' });

    answer = (async () => ({ status: 200, ok: true, text: async () => 'not json' }))();
    expect(
      await writeLiveProjectAutonomy({ ...base, action: 'clear', expectedVersion: null }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    answer = (async () => {
      throw new TypeError('offline');
    })();
    expect(
      await writeLiveProjectAutonomy({ ...base, action: 'clear', expectedVersion: null }),
    ).toEqual({ ok: false, label: 'network_error' });
    answer = reply(503, { error: 'source_unavailable' });
    expect(
      await writeLiveProjectAutonomy({ ...base, action: 'clear', expectedVersion: null }),
    ).toEqual({ ok: false, label: 'source_unavailable' });
  });

  it('maps malformed read bodies, service labels and transport failures', async () => {
    const malformed = (async () => ({
      status: 200,
      ok: true,
      text: async () => 'not json',
    })) as unknown as typeof fetch;
    expect(
      await fetchLiveProjectAutonomy({ apiBase: '', projectId: PROJECT, fetchImpl: malformed }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    const refused = (async () =>
      reply(503, { error: 'source_unavailable' })) as unknown as typeof fetch;
    expect(
      await fetchLiveProjectAutonomy({ apiBase: '', projectId: PROJECT, fetchImpl: refused }),
    ).toEqual({ ok: false, label: 'source_unavailable' });
    const offline = (async () => {
      throw new TypeError('network lost');
    }) as unknown as typeof fetch;
    expect(
      await fetchLiveProjectAutonomy({ apiBase: '', projectId: PROJECT, fetchImpl: offline }),
    ).toEqual({ ok: false, label: 'network_error' });
    const drifted = (async () => reply(200, readBody({ extra: 1 }))) as unknown as typeof fetch;
    expect(
      await fetchLiveProjectAutonomy({ apiBase: '', projectId: PROJECT, fetchImpl: drifted }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
  });
});

describe('live project autonomy panel', () => {
  it('makes no request on mount, reload or draft edit and refuses a change before a load', async () => {
    const { calls } = open();
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-autonomy').getAttribute('data-live-source')).toBe('live');
    expect(screen.getByTestId('live-autonomy-note').textContent).toContain(
      'There is no profile control, model or provider call.',
    );
    expect(screen.getByTestId('live-autonomy-empty').textContent).toBe('No autonomy state loaded.');
    fireEvent.change(screen.getByTestId('live-autonomy-action'), { target: { value: 'clear' } });
    fireEvent.change(screen.getByTestId('live-autonomy-action'), { target: { value: 'set' } });
    fireEvent.change(screen.getByTestId('live-autonomy-level'), { target: { value: 'operator' } });
    await click('live-autonomy-stage');
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-autonomy-input-error').textContent).toBe(
      'Load autonomy before changing the project override. No request was sent.',
    );
    expect(screen.queryByTestId('live-autonomy-confirm-panel')).toBeNull();
  });

  it('loads the golden state on demand and renders every field', async () => {
    const { calls } = open();
    await click('live-autonomy-load');
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(`/api/v1/projects/${PROJECT}/autonomy`);
    expect(calls[0]!.init.method).toBe('GET');
    expect(calls[0]!.init.headers).toEqual({ Accept: 'application/json' });
    expect(calls[0]!.init.body).toBeUndefined();
    expect(screen.getByTestId('live-autonomy-scope').textContent).toBe('project');
    expect(screen.getByTestId('live-autonomy-slug').textContent).toBe(PROJECT);
    expect(screen.getByTestId('live-autonomy-override').textContent).toBe('No override');
    expect(screen.getByTestId('live-autonomy-effective').textContent).toBe('Developer');
    expect(screen.getByTestId('live-autonomy-source').textContent).toBe('Profile creation level');
    expect(screen.getByTestId('live-autonomy-expected').textContent).toBe('none (no override)');
    expect(screen.queryByTestId('live-autonomy-input-error')).toBeNull();
  });

  it('stages a set behind a two-step confirmation, sends the loaded override and renders the GET read-back', async () => {
    const freshBody = readBody({
      autonomy: state({ override: 'observer', effective: 'observer', source: 'project_override' }),
    });
    let gets = 0;
    const { calls } = open((call) => {
      if (call.init.method === 'POST') {
        return reply(200, SET_BODY);
      }
      gets += 1;
      // The second GET answers a different authoritative state than the POST
      // response: the panel must render the GET read-back.
      return reply(200, gets === 1 ? GET_BODY : freshBody);
    });
    await click('live-autonomy-load');
    expect(calls).toHaveLength(1);
    fireEvent.change(screen.getByTestId('live-autonomy-level'), { target: { value: 'operator' } });
    await click('live-autonomy-stage');
    expect(calls).toHaveLength(1);
    expect(screen.getByTestId('live-autonomy-confirm-text').textContent).toContain(
      'Set the project override to Operator?',
    );
    expect(screen.getByTestId('live-autonomy-confirm-text').textContent).toContain(
      'expected version: none',
    );
    await click('live-autonomy-confirm');
    expect(calls).toHaveLength(3);
    expect(calls[1]!.init.method).toBe('POST');
    expect(calls[1]!.init.headers).toEqual({
      Accept: 'application/json',
      'Content-Type': 'application/json',
      'X-CSRF-Token': CSRF,
    });
    expect(JSON.parse(calls[1]!.init.body as string)).toEqual({
      action: 'set',
      level: 'operator',
      expected_version: null,
    });
    expect(calls[2]!.init.method).toBe('GET');
    expect(calls[2]!.url).toBe(`/api/v1/projects/${PROJECT}/autonomy`);
    expect(screen.queryByTestId('live-autonomy-confirm-panel')).toBeNull();
    expect(screen.getByTestId('live-autonomy-override').textContent).toBe('Observer');
    expect(screen.getByTestId('live-autonomy-effective').textContent).toBe('Observer');
    expect(screen.getByTestId('live-autonomy-source').textContent).toBe('Project override');
    expect(screen.getByTestId('live-autonomy-expected').textContent).toBe('Observer');
  });

  it('clears with the loaded override as expected_version after confirmation', async () => {
    const loadedBody = readBody({
      autonomy: state({ override: 'operator', effective: 'operator', source: 'project_override' }),
    });
    const clearedWrite = writeBody({ action: 'clear', autonomy: state() });
    const clearedRead = readBody({ autonomy: state() });
    let gets = 0;
    const { calls } = open((call) => {
      if (call.init.method === 'POST') {
        return reply(200, clearedWrite);
      }
      gets += 1;
      return reply(200, gets === 1 ? loadedBody : clearedRead);
    });
    await click('live-autonomy-load');
    expect(screen.getByTestId('live-autonomy-override').textContent).toBe('Operator');
    expect(screen.getByTestId('live-autonomy-expected').textContent).toBe('Operator');
    fireEvent.change(screen.getByTestId('live-autonomy-action'), { target: { value: 'clear' } });
    expect(screen.queryByTestId('live-autonomy-level')).toBeNull();
    await click('live-autonomy-stage');
    expect(calls).toHaveLength(1);
    expect(screen.getByTestId('live-autonomy-confirm-text').textContent).toContain(
      'Clear the project override?',
    );
    await click('live-autonomy-confirm');
    expect(calls).toHaveLength(3);
    expect(JSON.parse(calls[1]!.init.body as string)).toEqual({
      action: 'clear',
      expected_version: 'operator',
    });
    expect(screen.getByTestId('live-autonomy-override').textContent).toBe('No override');
    expect(screen.getByTestId('live-autonomy-effective').textContent).toBe('Developer');
    expect(screen.getByTestId('live-autonomy-source').textContent).toBe('Profile creation level');
    expect(screen.queryByTestId('live-autonomy-error')).toBeNull();
    expect(screen.queryByTestId('live-autonomy-stale')).toBeNull();
  });

  it('surfaces a 409 autonomy_conflict stale refusal, keeps the loaded state and marks it stale', async () => {
    const { calls } = open((call) => {
      if (call.init.method === 'POST') {
        return reply(409, CONFLICT_BODY);
      }
      return reply(200, GET_BODY);
    });
    await click('live-autonomy-load');
    expect(screen.getByTestId('live-autonomy-override').textContent).toBe('No override');
    fireEvent.change(screen.getByTestId('live-autonomy-level'), { target: { value: 'operator' } });
    await click('live-autonomy-stage');
    await click('live-autonomy-confirm');
    // Load plus the refused write; no optimistic change and no re-read.
    expect(calls).toHaveLength(2);
    expect(screen.getByTestId('live-autonomy-error').textContent).toContain('Stale write refused');
    expect(screen.getByTestId('live-autonomy-stale').textContent).toContain('may be stale');
    expect(screen.getByTestId('live-autonomy-override').textContent).toBe('No override');
    expect(screen.getByTestId('live-autonomy-state').getAttribute('data-autonomy-override')).toBe(
      'none',
    );
  });

  it('shows the audit note when audit_recorded is false and the write-response state when the refresh fails', async () => {
    const stalePost = writeBody({ audit_recorded: false });
    let gets = 0;
    const { calls } = open((call) => {
      if (call.init.method === 'POST') {
        return reply(200, stalePost);
      }
      gets += 1;
      if (gets === 1) {
        return reply(200, GET_BODY);
      }
      return reply(503, { error: 'source_unavailable' });
    });
    await click('live-autonomy-load');
    fireEvent.change(screen.getByTestId('live-autonomy-level'), { target: { value: 'operator' } });
    await click('live-autonomy-stage');
    await click('live-autonomy-confirm');
    expect(calls).toHaveLength(3);
    expect(screen.getByTestId('live-autonomy-audit-note').textContent).toContain(
      'audit entry could not be recorded',
    );
    expect(screen.getByTestId('live-autonomy-error').textContent).toContain(
      'could not be read back',
    );
    expect(screen.getByTestId('live-autonomy-stale').textContent).toContain('may be stale');
    expect(screen.getByTestId('live-autonomy-override').textContent).toBe('Operator');
    expect(screen.getByTestId('live-autonomy-source').textContent).toBe('Project override');
  });

  it('cancels a staged change without any request and renders fixed refusal texts', async () => {
    let answer: unknown = reply(200, GET_BODY);
    const { calls } = open(() => answer);
    await click('live-autonomy-load');
    await click('live-autonomy-stage');
    expect(screen.getByTestId('live-autonomy-confirm-panel')).toBeTruthy();
    await click('live-autonomy-cancel');
    expect(screen.queryByTestId('live-autonomy-confirm-panel')).toBeNull();
    expect(calls).toHaveLength(1);
    // A drifted refresh fails closed and marks the loaded state stale.
    answer = reply(200, readBody({ project_id: 'project-b' }));
    await click('live-autonomy-load');
    expect(screen.getByTestId('live-autonomy-error').textContent).toContain('unexpected answer');
    expect(screen.getByTestId('live-autonomy-stale').textContent).toContain('may be stale');
    expect(screen.getByTestId('live-autonomy-override').textContent).toBe('No override');
    // A refused first load renders the fixed label and no state.
    cleanup();
    const refused = open(() => reply(403, { error: 'owner_required' }));
    await click('live-autonomy-load');
    expect(refused.calls).toHaveLength(1);
    expect(screen.getByTestId('live-autonomy-error').textContent).toContain(
      'Only the owner session can change project autonomy',
    );
    expect(screen.queryByTestId('live-autonomy-state')).toBeNull();
  });
});
