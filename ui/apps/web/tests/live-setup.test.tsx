import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';
import { LiveSetupNotice, parseLiveSetup } from '@impkeeper/design-system';
import golden from '../../../packages/design-system/tests/fixtures/live-api-rust-golden.json';

const body = (phase: string, done: string[], missing: string[]) => ({
  contract_version: 26,
  phase,
  done_steps: done,
  missing_steps: missing,
});
const ALL = ['deployment_mode', 'owner_authentication', 'vault', 'agent_profiles', 'projects'];

async function open(status: number, answer: unknown) {
  const fetchImpl = (async () => ({
    status,
    text: async () => JSON.stringify(answer),
  })) as unknown as typeof fetch;
  await act(async () => {
    render(<LiveSetupNotice apiBase="" fetchImpl={fetchImpl} />);
  });
  return screen.queryByTestId('live-setup-notice')?.textContent ?? null;
}

afterEach(cleanup);

describe('live setup notice', () => {
  it('shows only unfinished or unreadable setup and parses strictly', async () => {
    const partial = body('partial', ALL.slice(0, 2), ALL.slice(2));
    const text = await open(200, partial);
    expect(text).toContain('VaultAgent profilesProjects');
    expect(text).toContain('impkeeper setup --db <state database> --audit-db <audit database>');
    expect(parseLiveSetup(golden.write.setup!.body).ok).toBe(true);
    cleanup();
    expect(await open(200, body('awaiting_activation', ALL, []))).toContain('activation');
    cleanup();
    expect(await open(200, body('activated', ALL, []))).toBeNull();
    cleanup();
    expect(await open(200, body('not_started', [], ALL))).toBeNull();
    cleanup();
    expect(await open(503, { error: 'source_unavailable' })).toContain(
      'impkeeper doctor --db <state database>',
    );
    cleanup();

    let calls = 0;
    const flaky = (async () => {
      if (calls++ > 0) {
        throw new Error('offline');
      }
      return { status: 200, text: async () => JSON.stringify(partial) };
    }) as unknown as typeof fetch;
    await act(async () => {
      render(<LiveSetupNotice apiBase="" fetchImpl={flaky} />);
    });
    await act(async () => {
      screen.getByRole('button', { name: 'Check again' }).click();
    });
    expect(screen.getByTestId('live-setup-notice').textContent).toContain('last check failed');

    for (const invalid of [
      { ...partial, detail: 'x' },
      { ...partial, contract_version: 23 },
      { ...partial, phase: 'activated' },
      body('partial', ['vault'], ['vault', ...ALL.slice(3)]),
      body('partial', [], ['unknown']),
    ]) {
      expect(parseLiveSetup(invalid)).toEqual({ ok: false, label: 'payload_invalid' });
    }
  });
});
