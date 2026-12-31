import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  LiveVault,
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  parseLiveVaultStatus,
} from '@impkeeper/design-system';

const STATUS = (locked: boolean) => ({
  contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
  locked,
});

type Call = { url: string; init: RequestInit };

const reply = (status: number, body: unknown) => ({
  ok: status < 300,
  status,
  text: async () => JSON.stringify(body),
});

function open(answer: (call: Call) => unknown = () => undefined, startLocked = true) {
  const calls: Call[] = [];
  let locked = startLocked;
  const fetchImpl = (async (url: string, init: RequestInit = {}) => {
    const call = { url, init };
    calls.push(call);
    const override = answer(call);
    if (override !== undefined) {
      return override;
    }
    if (url.endsWith('/api/v1/vault')) {
      return reply(200, STATUS(locked));
    }
    if (url.endsWith('/api/v1/vault/lock')) {
      locked = true;
      return reply(200, STATUS(true));
    }
    if (url.endsWith('/api/v1/vault/unlock')) {
      locked = false;
      return reply(200, STATUS(false));
    }
    return reply(404, { error: 'not found' });
  }) as unknown as typeof fetch;
  render(<LiveVault apiBase="" csrfToken="csrf-2-abcdef0123456789" fetchImpl={fetchImpl} />);
  const posts = () => calls.filter((call) => call.init.method === 'POST');
  return { calls, posts };
}

async function click(testId: string) {
  await act(async () => {
    fireEvent.click(screen.getByTestId(testId));
  });
}

async function type(testId: string, value: string) {
  await act(async () => {
    fireEvent.change(screen.getByTestId(testId), { target: { value } });
  });
}

/** Every text node, attribute value and serialized string of the rendered DOM. */
function rendered(): string {
  const parts: string[] = [document.body.innerHTML, JSON.stringify(document.body.textContent)];
  for (const element of document.body.querySelectorAll('*')) {
    for (const attribute of element.attributes) {
      parts.push(attribute.value);
    }
  }
  return parts.join('\n');
}

afterEach(() => {
  cleanup();
});

describe('live vault controls', () => {
  it('loads the vault status on demand and sends no request on mount', async () => {
    const { calls } = open();
    expect(calls).toHaveLength(0);
    await click('live-vault-load');
    expect(calls.map((call) => call.url)).toEqual(['/api/v1/vault']);
    expect(calls[0]!.init.method).toBe('GET');
    expect(screen.getByTestId('live-vault-state').textContent).toContain('Locked');
    // The loaded state is announced through the status region.
    expect(screen.getByTestId('live-vault-status').textContent).toContain(
      'Vault status loaded. The vault is locked.',
    );
  });

  it('returns focus to the lock control on close and keeps it on the card after confirming', async () => {
    open(undefined, false);
    await click('live-vault-load');
    const lockButton = screen.getByTestId('live-vault-lock');
    await click('live-vault-lock');
    expect(screen.getByRole('group', { name: 'Confirm vault action' })).toBeTruthy();
    await click('live-vault-action-close');
    expect(document.activeElement).toBe(lockButton);
    await click('live-vault-lock');
    await click('live-vault-action-confirm');
    expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Vault' }));
    expect(screen.getByTestId('live-vault-state').textContent).toContain('Locked');
  });

  it('unlocks only after the explicit confirmation, masks and clears the passphrase', async () => {
    const PASS = 'canary-passphrase-4Z7Q';
    const { posts } = open();
    await click('live-vault-load');
    const input = screen.getByTestId('live-vault-passphrase') as HTMLInputElement;
    expect(input.type).toBe('password');
    await type('live-vault-passphrase', PASS);
    expect(posts()).toHaveLength(0);
    await click('live-vault-unlock');
    // The review step is shown and nothing has been sent yet.
    expect(posts()).toHaveLength(0);
    expect(screen.getByRole('group', { name: 'Confirm vault action' }).textContent).toContain(
      'Unlock the vault',
    );
    await click('live-vault-action-confirm');
    expect(posts().map((call) => [call.url, call.init.body])).toEqual([
      ['/api/v1/vault/unlock', JSON.stringify({ passphrase: PASS })],
    ]);
    expect(posts()[0]!.init.headers).toMatchObject({
      'X-CSRF-Token': 'csrf-2-abcdef0123456789',
    });
    expect(screen.getByTestId('live-vault-state').textContent).toContain('Unlocked');
    expect(rendered()).not.toContain(PASS);
  });

  it('clears the passphrase on close and locks only after the confirmation', async () => {
    const PASS = 'canary-passphrase-5B2X';
    const { posts } = open();
    await click('live-vault-load');
    await type('live-vault-passphrase', PASS);
    await click('live-vault-unlock');
    await click('live-vault-action-close');
    const input = screen.getByTestId('live-vault-passphrase') as HTMLInputElement;
    expect(input.value).toBe('');
    expect(posts()).toHaveLength(0);

    // Unlock first so the lock control appears.
    await type('live-vault-passphrase', PASS);
    await click('live-vault-unlock');
    await click('live-vault-action-confirm');
    expect(screen.getByTestId('live-vault-state').textContent).toContain('Unlocked');
    const before = posts().length;
    await click('live-vault-lock');
    expect(posts()).toHaveLength(before);
    await click('live-vault-action-confirm');
    expect(
      posts()
        .slice(before)
        .map((call) => [call.url, call.init.body]),
    ).toEqual([['/api/v1/vault/lock', '{}']]);
    expect(screen.getByTestId('live-vault-state').textContent).toContain('Locked');
  });

  it('shows the fixed refusal text for a wrong passphrase and keeps the vault locked', async () => {
    const { posts } = open((call) =>
      call.url.endsWith('/api/v1/vault/unlock')
        ? reply(400, { error: 'vault_unlock_failed' })
        : undefined,
    );
    await click('live-vault-load');
    await type('live-vault-passphrase', 'wrong-pass');
    await click('live-vault-unlock');
    await click('live-vault-action-confirm');
    expect(posts()).toHaveLength(1);
    expect(screen.getByTestId('live-vault-error').textContent).toContain(
      'The passphrase did not unlock the vault',
    );
    expect(screen.getByTestId('live-vault-state').textContent).toContain('Locked');
    expect((screen.getByTestId('live-vault-passphrase') as HTMLInputElement).value).toBe('');
  });

  it('maps the owner, session and read-only refusals to fixed labels', async () => {
    const cases: [number, string, string][] = [
      [403, 'owner_required', 'Only the owner session can change the vault'],
      [403, 'route_not_allowed', 'This service does not allow vault changes'],
      [401, 'session expired or revoked', 'The session is no longer valid'],
      [503, 'source_unavailable', 'The service cannot do this now'],
    ];
    for (const [status, label, text] of cases) {
      const { posts } = open(
        (call) =>
          call.url.endsWith('/api/v1/vault/lock') ? reply(status, { error: label }) : undefined,
        false,
      );
      await click('live-vault-load');
      await click('live-vault-lock');
      await click('live-vault-action-confirm');
      expect(posts()).toHaveLength(1);
      expect(screen.getByTestId('live-vault-error').textContent).toContain(text);
      cleanup();
    }
  });

  it('fails closed on a drifted status shape and a wrong contract version', async () => {
    const { calls } = open((call) =>
      call.url.endsWith('/api/v1/vault')
        ? reply(200, { contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION, locked: 'no' })
        : undefined,
    );
    await click('live-vault-load');
    expect(calls).toHaveLength(1);
    expect(screen.getByTestId('live-vault-error').textContent).toContain(
      'The service sent an unexpected answer',
    );
    expect(screen.queryByTestId('live-vault-state')).toBeNull();
    cleanup();

    const drifted = open((call) =>
      call.url.endsWith('/api/v1/vault')
        ? reply(200, { contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION - 1, locked: true })
        : undefined,
    );
    await click('live-vault-load');
    expect(drifted.calls).toHaveLength(1);
    expect(screen.queryByTestId('live-vault-state')).toBeNull();
    expect(parseLiveVaultStatus({ contract_version: 30, locked: true, extra: 1 })).toBeNull();
    expect(parseLiveVaultStatus({ contract_version: 30, locked: true })).toEqual({
      contract_version: LIVE_PRODUCT_API_CONTRACT_VERSION,
      locked: true,
    });
  });
});
