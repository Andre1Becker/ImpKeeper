import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { LiveDevices } from '@impkeeper/design-system';

const device = (session_id: string, name: string, current: boolean) => ({
  session_id,
  name,
  role: 'owner',
  created_at: 1_767_225_600,
  expires_at: 1_769_817_600,
  current,
});
const worker = (worker_id: string, state: 'pending' | 'confirmed') => ({
  worker_id,
  name: 'build box',
  type: 'agent',
  source_address: '192.0.2.7',
  created_at: 1_767_225_600,
  state,
  last_status: null,
  last_seen_at: null,
});
const LIST = {
  devices_truncated: false,
  workers_truncated: false,
  can_pair_phone: true,
  can_confirm_workers: true,
  devices: [device('session-2', 'laptop', true), device('session-3', 'phone', false)],
  workers: [worker('node-1', 'pending'), worker('node-2', 'confirmed')],
};
const LINK = {
  origin: 'https://impkeeper.example',
  expires_at: 1_767_226_200,
  expires_in_seconds: 600,
  modules: Array.from({ length: 21 }, (_, row) => (row % 2 === 0 ? '1' : '0').repeat(21)),
};

type Call = { url: string; init: RequestInit };

const reply = (status: number, body: unknown) => ({
  ok: status < 300,
  status,
  text: async () => JSON.stringify(body),
});

function open(answer: (call: Call) => unknown = () => undefined) {
  const calls: Call[] = [];
  const onRevokedSelf = vi.fn();
  const fetchImpl = (async (url: string, init: RequestInit = {}) => {
    const call = { url, init };
    calls.push(call);
    const override = answer(call);
    if (override !== undefined) {
      return override;
    }
    if (url.endsWith('/admin/devices')) {
      return reply(200, LIST);
    }
    if (url.endsWith('/admin/pairing-link')) {
      return reply(200, LINK);
    }
    return reply(200, { ok: true });
  }) as unknown as typeof fetch;
  const view = render(
    <LiveDevices
      apiBase=""
      project="project-a"
      csrfToken="csrf-2-abcdef0123456789"
      fetchImpl={fetchImpl}
      onRevokedSelf={onRevokedSelf}
    />,
  );
  const posts = () => calls.filter((call) => call.init.method === 'POST');
  return { calls, posts, onRevokedSelf, view };
}

async function click(testId: string) {
  await act(async () => {
    fireEvent.click(screen.getByTestId(testId));
  });
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('live devices', () => {
  it('loads on demand and marks the current device and the waiting worker', async () => {
    const { calls } = open();
    expect(calls).toHaveLength(0);
    await click('live-devices-load');
    expect(screen.getByTestId('live-device-session-2').textContent).toContain('This device');
    expect(screen.getByTestId('live-device-session-3').textContent).not.toContain('This device');
    const pending = screen.getByTestId('live-worker-node-1').textContent;
    for (const text of ['node-1', 'build box', 'agent', '192.0.2.7', 'waiting']) {
      expect(pending).toContain(text);
    }
    expect(screen.queryByTestId('live-worker-confirm-node-2')).toBeNull();
  });

  it('revokes a device only after the second action', async () => {
    const { posts, onRevokedSelf } = open();
    await click('live-devices-load');
    await click('live-device-revoke-session-3');
    expect(posts()).toHaveLength(0);
    await click('live-devices-action-close');
    expect(screen.queryByTestId('live-devices-action-confirm')).toBeNull();
    await click('live-device-revoke-session-3');
    await click('live-devices-action-confirm');
    expect(posts().map((call) => [call.url, call.init.body])).toEqual([
      ['/api/v1/auth/revoke-session', '{"session_id":"session-3"}'],
    ]);
    expect(posts()[0]!.init.headers).toMatchObject({
      'X-CSRF-Token': 'csrf-2-abcdef0123456789',
    });
    expect(onRevokedSelf).not.toHaveBeenCalled();
  });

  it('warns before revoking the current device and then ends the view', async () => {
    const { onRevokedSelf } = open();
    await click('live-devices-load');
    await click('live-device-revoke-session-2');
    expect(screen.getByRole('group', { name: 'Confirm device action' }).textContent).toContain(
      'this browser',
    );
    await click('live-devices-action-confirm');
    expect(onRevokedSelf).toHaveBeenCalledOnce();
  });

  it('confirms and revokes workers in two actions', async () => {
    const { posts } = open();
    await click('live-devices-load');
    await click('live-worker-confirm-node-1');
    expect(posts()).toHaveLength(0);
    await click('live-devices-action-confirm');
    await click('live-worker-revoke-node-2');
    await click('live-devices-action-confirm');
    expect(posts().map((call) => [call.url, call.init.body])).toEqual([
      ['/api/v1/admin/workers/confirm', '{"worker_id":"node-1"}'],
      ['/api/v1/admin/workers/revoke', '{"worker_id":"node-2"}'],
    ]);
  });

  it('keeps a refused action visible and does not retry it', async () => {
    const { posts } = open((call) =>
      call.url.endsWith('/workers/confirm') ? reply(409, { error: 'not_waiting' }) : undefined,
    );
    await click('live-devices-load');
    await click('live-worker-confirm-node-1');
    await click('live-devices-action-confirm');
    expect(screen.getByTestId('live-devices-error').textContent).toContain('no longer waiting');
    expect(posts()).toHaveLength(1);
  });

  it('reports a vanished device, loads the list again and does not retry', async () => {
    const { calls, posts } = open((call) =>
      call.url.endsWith('/auth/revoke-session')
        ? reply(404, { error: 'session not found' })
        : undefined,
    );
    await click('live-devices-load');
    await click('live-device-revoke-session-3');
    await click('live-devices-action-confirm');
    expect(screen.getByTestId('live-devices-error').textContent).toContain('no longer exists');
    expect(posts()).toHaveLength(1);
    expect(calls.filter((call) => call.url.endsWith('/admin/devices'))).toHaveLength(2);
  });

  it('names type and address before confirming and keeps focus on the card', async () => {
    open();
    await click('live-devices-load');
    await click('live-worker-confirm-node-1');
    const text = screen.getByRole('group', { name: 'Confirm device action' }).textContent;
    expect(text).toContain('type agent, from 192.0.2.7');
    await click('live-devices-action-confirm');
    expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Devices' }));
    await click('live-pair-phone');
    expect(screen.getByRole('status').textContent).toContain('QR code shown');
    await click('live-pair-hide');
    expect(document.activeElement).toBe(screen.getByTestId('live-pair-phone'));
  });

  it('shows the QR code until it expires or is hidden', async () => {
    vi.useFakeTimers();
    const { posts, view } = open();
    await click('live-devices-load');
    await click('live-pair-phone');
    expect(posts()[0]!.init.body).toBe('{"project_id":"project-a"}');
    expect(screen.getByRole('img', { name: /pairing QR code/i })).toBeTruthy();
    expect(screen.getByTestId('live-pair-panel').textContent).toContain(LINK.origin);
    expect(view.container.innerHTML).not.toContain('enroll-');
    await act(async () => {
      vi.advanceTimersByTime(599_000);
    });
    expect(screen.queryByTestId('live-pair-qr')).not.toBeNull();
    await act(async () => {
      vi.advanceTimersByTime(1_000);
    });
    expect(screen.queryByTestId('live-pair-qr')).toBeNull();
    expect(screen.getByTestId('live-pair-panel').textContent).toContain('expired');
    expect(screen.getByRole('status').textContent).toContain('expired');
    await click('live-pair-phone');
    await click('live-pair-hide');
    expect(screen.queryByTestId('live-pair-panel')).toBeNull();
  });

  it('explains unavailable pairing and refuses an unexpected payload', async () => {
    let body: unknown = { ...LIST, can_pair_phone: false, can_confirm_workers: false };
    open((call) => (call.url.endsWith('/admin/devices') ? reply(200, body) : undefined));
    await click('live-devices-load');
    expect(screen.queryByTestId('live-pair-phone')).toBeNull();
    expect(screen.queryByTestId('live-worker-confirm-node-1')).toBeNull();
    expect(screen.getByTestId('live-pair-unavailable').textContent).toContain('not available');
    body = { ...LIST, token_hash: 'x' };
    await click('live-devices-load');
    expect(screen.getByTestId('live-devices-error').textContent).toContain('unexpected');
    expect(screen.queryByTestId('live-device-session-2')).toBeNull();
  });
});
