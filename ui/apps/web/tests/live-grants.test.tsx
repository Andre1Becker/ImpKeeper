import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  LIVE_GRANT_KEYS,
  LIVE_GRANT_SCOPES,
  LIVE_GRANTS_LIMIT,
  LIVE_GRANTS_RESPONSE_KEYS,
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  LiveGrants,
  fetchLiveGrants,
  parseLiveGrant,
  parseLiveGrantsResponse,
  revokeLiveGrant,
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
const GET_BODY = golden.write.project_interactive_grants!.body;
const REVOKED_BODY = golden.write.project_interactive_grants_revoked!.body;
const CSRF = 'csrf-grants-token';
const SECRET_CANARY = 'grants-secret-canary-do-not-echo';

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
  let reads = 0;
  const fetchImpl = (async (url: string, init: RequestInit = {}) => {
    const call = { url, init };
    calls.push(call);
    const override = handler(call);
    if (override !== undefined) {
      return override;
    }
    if (url === `/api/v1/projects/${PROJECT}/interactive-grants`) {
      reads += 1;
      return reply(200, reads > 1 ? REVOKED_BODY : GET_BODY);
    }
    if (url === '/api/v1/admin/interactive-grants/revoke') {
      return reply(200, { revoked: true });
    }
    return reply(404, { error: 'not_found' });
  }) as unknown as typeof fetch;
  render(<LiveGrants apiBase="" project={PROJECT} csrfToken={CSRF} fetchImpl={fetchImpl} />);
  return { calls };
}

function grant(over: Record<string, unknown> = {}) {
  return { session_id: 'session-2', scope: 'terminal', revoked: false, ...over };
}

function readBody(over: Record<string, unknown> = {}) {
  return {
    contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
    project_id: PROJECT,
    grants: [grant()],
    truncated: false,
    ...over,
  };
}

afterEach(() => {
  cleanup();
});

describe('live interactive grants client', () => {
  it('mirrors the constant vocabularies and parses the Rust golden bodies', () => {
    expect([...LIVE_GRANT_SCOPES]).toEqual(['terminal', 'browser']);
    expect([...LIVE_GRANT_KEYS]).toEqual(['session_id', 'scope', 'revoked']);
    expect([...LIVE_GRANTS_RESPONSE_KEYS]).toEqual([
      'contract_version',
      'project_id',
      'grants',
      'truncated',
    ]);
    expect(LIVE_GRANTS_LIMIT).toBe(256);
    const parsed = parseLiveGrantsResponse(GET_BODY, PROJECT);
    expect(parsed.ok).toBe(true);
    if (parsed.ok) {
      expect(parsed.value.contract_version).toBe(LIVE_PRODUCT_API_CONTRACT_VERSION);
      expect(parsed.value.project_id).toBe(PROJECT);
      expect(parsed.value.grants).toEqual([grant({ session_id: 'session-2' })]);
      expect(parsed.value.truncated).toBe(false);
    }
    const revoked = parseLiveGrantsResponse(REVOKED_BODY, PROJECT);
    expect(revoked.ok).toBe(true);
    if (revoked.ok) {
      expect(revoked.value.grants[0]!.revoked).toBe(true);
    }
  });

  it('fails closed on a drifted grant row or wrapper', () => {
    expect(parseLiveGrant(grant())).toEqual(grant());
    for (const bad of [
      { ...grant(), extra: 1 },
      { session_id: 'session-2', scope: 'terminal' },
      grant({ session_id: 'bad session' }),
      grant({ session_id: '' }),
      grant({ session_id: 'x'.repeat(129) }),
      grant({ scope: 'shell' }),
      grant({ revoked: 'no' }),
      null,
      [],
    ]) {
      expect(parseLiveGrant(bad), JSON.stringify(bad)).toBeNull();
    }
    expect(parseLiveGrantsResponse(readBody(), 'other-project').ok).toBe(false);
    expect(parseLiveGrantsResponse(readBody({ contract_version: 34 }), PROJECT).ok).toBe(false);
    expect(parseLiveGrantsResponse(readBody({ extra: 1 }), PROJECT).ok).toBe(false);
    expect(parseLiveGrantsResponse(readBody({ grants: [grant(), grant()] }), PROJECT).ok).toBe(
      false,
    );
    expect(
      parseLiveGrantsResponse(
        readBody({
          grants: [grant({ session_id: 'session-3' }), grant({ session_id: 'session-2' })],
        }),
        PROJECT,
      ).ok,
    ).toBe(false);
    expect(parseLiveGrantsResponse(readBody({ truncated: true }), PROJECT).ok).toBe(false);
    expect(
      parseLiveGrantsResponse(
        readBody({
          grants: Array.from({ length: LIVE_GRANTS_LIMIT }, (_, index) =>
            grant({ session_id: `session-${String(index).padStart(3, '0')}` }),
          ),
        }),
        PROJECT,
      ).ok,
    ).toBe(true);
    expect(
      parseLiveGrantsResponse(
        readBody({
          grants: Array.from({ length: LIVE_GRANTS_LIMIT }, (_, index) =>
            grant({ session_id: `session-${String(index).padStart(3, '0')}` }),
          ),
          truncated: true,
        }),
        PROJECT,
      ).ok,
    ).toBe(true);
    expect(
      parseLiveGrantsResponse(
        readBody({
          grants: Array.from({ length: LIVE_GRANTS_LIMIT + 1 }, (_, index) =>
            grant({ session_id: `session-${String(index).padStart(3, '0')}` }),
          ),
        }),
        PROJECT,
      ).ok,
    ).toBe(false);
    expect(parseLiveGrantsResponse(readBody({ grants: 'no' }), PROJECT).ok).toBe(false);
  });

  it('sends one explicit read and one validated revoke request without retry', async () => {
    const calls: Call[] = [];
    const fetchImpl = (async (url: string, init: RequestInit = {}) => {
      calls.push({ url, init });
      if (url === `/api/v1/projects/${PROJECT}/interactive-grants`) {
        return reply(200, GET_BODY);
      }
      if (url === '/api/v1/admin/interactive-grants/revoke') {
        return reply(200, { revoked: true });
      }
      return reply(404, { error: 'not_found' });
    }) as unknown as typeof fetch;
    const read = await fetchLiveGrants({ apiBase: '', projectId: PROJECT, fetchImpl });
    expect(read.ok).toBe(true);
    expect(calls).toHaveLength(1);
    expect(calls[0]!.init.method).toBe('GET');
    expect(calls[0]!.init.headers).toEqual({ Accept: 'application/json' });
    expect(await fetchLiveGrants({ apiBase: '', projectId: 'bad project', fetchImpl })).toEqual({
      ok: false,
      label: 'payload_invalid',
    });
    expect(calls).toHaveLength(1);
    const revoked = await revokeLiveGrant({
      apiBase: '',
      csrfToken: CSRF,
      sessionId: 'session-2',
      fetchImpl,
    });
    expect(revoked).toEqual({ ok: true, value: { revoked: true } });
    expect(calls).toHaveLength(2);
    expect(calls[1]!.url).toBe('/api/v1/admin/interactive-grants/revoke');
    expect(calls[1]!.init.method).toBe('POST');
    expect(calls[1]!.init.headers).toEqual({
      Accept: 'application/json',
      'Content-Type': 'application/json',
      'X-CSRF-Token': CSRF,
    });
    expect(calls[1]!.init.body).toBe(JSON.stringify({ session_id: 'session-2' }));
    expect(
      await revokeLiveGrant({
        apiBase: '',
        csrfToken: '',
        sessionId: 'session-2',
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    expect(
      await revokeLiveGrant({
        apiBase: '',
        csrfToken: CSRF,
        sessionId: 'bad session',
        fetchImpl,
      }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    expect(calls).toHaveLength(2);
  });

  it('fails closed on a drifted revoke acknowledgement or service refusal', async () => {
    const drifted = (async () =>
      reply(200, { revoked: true, extra: 1 })) as unknown as typeof fetch;
    expect(
      await revokeLiveGrant({
        apiBase: '',
        csrfToken: CSRF,
        sessionId: 'session-2',
        fetchImpl: drifted,
      }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
    const refused = (async () =>
      reply(404, { error: 'grant not found' })) as unknown as typeof fetch;
    expect(
      await revokeLiveGrant({
        apiBase: '',
        csrfToken: CSRF,
        sessionId: 'session-2',
        fetchImpl: refused,
      }),
    ).toEqual({ ok: false, label: 'grant not found' });
    const broken = (async () => reply(200, { revoked: false })) as unknown as typeof fetch;
    expect(
      await revokeLiveGrant({
        apiBase: '',
        csrfToken: CSRF,
        sessionId: 'session-2',
        fetchImpl: broken,
      }),
    ).toEqual({ ok: false, label: 'payload_invalid' });
  });
});

describe('live interactive grants panel', () => {
  it('loads on demand, renders the golden rows and echoes no secret material', async () => {
    const { calls } = open();
    expect(calls).toHaveLength(0);
    expect(screen.getByTestId('live-grants-empty').textContent).toBe('No grants loaded.');
    await click('live-grants-load');
    expect(calls).toHaveLength(1);
    expect(calls[0]!.init.method).toBe('GET');
    expect(screen.getByTestId('live-grants-state')).toBeTruthy();
    expect(screen.getByTestId('live-grants-row-session-2').textContent).toContain('session-2');
    expect(screen.getByTestId('live-grants-row-session-2').textContent).toContain('Terminal');
    expect(screen.getByTestId('live-grants-row-state-session-2').textContent).toBe('Active');
    const html = document.body.innerHTML;
    expect(html).not.toContain(CSRF);
    expect(html).not.toContain('password');
    expect(document.querySelectorAll('input')).toHaveLength(0);
    // A response carrying a secret-shaped extra key fails closed before any
    // row renders.
    cleanup();
    open(() => reply(200, readBody({ grants: [grant({ secret: SECRET_CANARY })] })));
    await click('live-grants-load');
    expect(screen.queryByTestId('live-grants-state')).toBeNull();
    expect(screen.getByTestId('live-grants-error').textContent).toContain(
      'The service sent an unexpected answer.',
    );
    expect(document.body.innerHTML).not.toContain(SECRET_CANARY);
  });

  it('renders an empty project, loading state and a stale mark on a failed refresh', async () => {
    let mode = 'empty';
    let resolveText: ((text: string) => void) | null = null;
    open((call) => {
      if (call.url !== `/api/v1/projects/${PROJECT}/interactive-grants`) {
        return undefined;
      }
      if (mode === 'empty') {
        return reply(200, readBody({ grants: [] }));
      }
      if (mode === 'loading') {
        return {
          ok: true,
          status: 200,
          text: () =>
            new Promise<string>((resolve) => {
              resolveText = resolve;
            }),
        };
      }
      return reply(403, { error: 'owner_required' });
    });
    await click('live-grants-load');
    expect(screen.getByTestId('live-grants-none').textContent).toBe(
      'No interactive grants for this project.',
    );
    mode = 'loading';
    await act(async () => {
      fireEvent.click(screen.getByTestId('live-grants-load'));
    });
    expect(screen.getByTestId('live-grants-loading').textContent).toContain('Loading grants');
    await act(async () => {
      resolveText?.(JSON.stringify(readBody()));
      await Promise.resolve();
    });
    expect(screen.getByTestId('live-grants-row-session-2')).toBeTruthy();
    mode = 'refused';
    await click('live-grants-load');
    expect(screen.getByTestId('live-grants-stale').textContent).toContain('may be stale');
    expect(screen.getByTestId('live-grants-error').textContent).toContain(
      'Only the owner session can read or revoke interactive grants',
    );
    expect(screen.getByTestId('live-grants-state')).toBeTruthy();
  });

  it('sends no revoke before the explicit confirmation and re-reads the authoritative list', async () => {
    const { calls } = open();
    expect(screen.getByTestId('live-grants-note').textContent).toContain('metadata only');
    await click('live-grants-load');
    await click('live-grants-revoke-session-2');
    expect(calls).toHaveLength(1);
    expect(screen.getByTestId('live-grants-confirm-text').textContent).toContain('session-2');
    expect(screen.getByTestId('live-grants-confirm-text').textContent).toContain(PROJECT);
    expect(screen.getByTestId('live-grants-row-state-session-2').textContent).toBe('Active');
    await click('live-grants-cancel');
    expect(calls).toHaveLength(1);
    expect(screen.queryByTestId('live-grants-confirm-panel')).toBeNull();
    await click('live-grants-revoke-session-2');
    await click('live-grants-confirm');
    expect(calls).toHaveLength(3);
    expect(calls[1]!.url).toBe('/api/v1/admin/interactive-grants/revoke');
    expect(calls[1]!.init.method).toBe('POST');
    expect(calls[1]!.init.body).toBe(JSON.stringify({ session_id: 'session-2' }));
    expect(calls[2]!.url).toBe(`/api/v1/projects/${PROJECT}/interactive-grants`);
    expect(calls[2]!.init.method).toBe('GET');
    expect(screen.getByTestId('live-grants-row-state-session-2').textContent).toBe('Revoked');
    expect(screen.queryByTestId('live-grants-revoke-session-2')).toBeNull();
    expect(screen.getByTestId('live-grants-status').textContent).toContain('revoked');
    expect(screen.getByTestId('live-grants-status').textContent).toContain('read back');
  });

  it('keeps the displayed state on a refused revoke and shows a fixed refusal', async () => {
    open((call) => {
      if (call.url === '/api/v1/admin/interactive-grants/revoke') {
        return reply(404, { error: 'grant not found' });
      }
      return undefined;
    });
    await click('live-grants-load');
    await click('live-grants-revoke-session-2');
    await click('live-grants-confirm');
    expect(screen.getByTestId('live-grants-error').textContent).toContain(
      'The service no longer holds that grant.',
    );
    expect(screen.getByTestId('live-grants-row-state-session-2').textContent).toBe('Active');
    expect(screen.queryByTestId('live-grants-confirm-panel')).toBeNull();
  });

  it('shows no revoke control before a load and sends no request', async () => {
    const { calls } = open();
    expect(calls).toHaveLength(0);
    expect(screen.queryByTestId('live-grants-revoke-session-2')).toBeNull();
    expect(screen.queryByTestId('live-grants-confirm')).toBeNull();
  });
});
