import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  LiveSetupNotice,
  liveSetupRefusalText,
  parseLiveDoctor,
  parseLiveSetup,
} from '@impkeeper/design-system';
import golden from '../../../packages/design-system/tests/fixtures/live-api-rust-golden.json';
import captured from '../../../packages/design-system/tests/fixtures/live-setup-captured.json';

const body = (phase: string, done: string[], missing: string[]) => ({
  contract_version: 32,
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

type Answer = { status: number; body: unknown };
type Call = { method: string; path: string; body: unknown };

/** A service that answers from the captured loopback run; `script` overrides one request. */
function service(start: keyof typeof captured, script: Record<string, Answer[]> = {}) {
  const calls: Call[] = [];
  let progress = (captured[start] as { api: Answer }).api;
  const fetchImpl = (async (url: string, init: RequestInit) => {
    const call = {
      method: String(init.method),
      path: url.replace('/api/v1/', ''),
      body: init.body === undefined ? undefined : JSON.parse(String(init.body)),
    };
    calls.push(call);
    const key = `${call.method} ${call.path}`;
    let answer = script[key]?.shift();
    if (answer === undefined) {
      if (key === 'GET setup') {
        answer = progress;
      } else if (key === 'GET doctor') {
        answer = captured.doctor;
      } else if (key === 'GET projects') {
        answer = captured.projects;
      } else if (key === 'GET agent-profiles') {
        answer = captured.agent_profiles;
      } else if (key === 'POST setup/review') {
        const done = (progress.body as { done_steps: string[] }).done_steps.length;
        answer = { status: 200, body: { ...(captured.review.body as object), revision: done } };
      } else {
        const name = call.path === 'setup/activate' ? 'activate' : `step_${call.path.slice(12)}`;
        answer = captured[name as 'activate'];
        const body = answer.body as Record<string, unknown>;
        progress = {
          status: 200,
          body: {
            contract_version: body.contract_version,
            phase: body.phase,
            done_steps: body.done_steps,
            missing_steps: body.missing_steps,
          },
        };
      }
    }
    return { status: answer.status, text: async () => JSON.stringify(answer.body) };
  }) as unknown as typeof fetch;
  const writes = () =>
    calls.filter((call) => call.method === 'POST' && call.path !== 'setup/review');
  return { calls, writes, fetchImpl };
}

async function click(name: string) {
  await act(async () => {
    fireEvent.click(screen.getByRole('button', { name }));
  });
}

async function wizard(mock: ReturnType<typeof service>, open: string, onFirstTask?: () => void) {
  await act(async () => {
    render(
      <LiveSetupNotice
        apiBase=""
        fetchImpl={mock.fetchImpl}
        csrfToken="csrf"
        project="app"
        onFirstTask={onFirstTask}
      />,
    );
  });
  await click(open);
}

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe('live setup wizard', () => {
  it('renders the missing steps of the CLI status on captured installs', async () => {
    const names: Record<string, string> = {
      deployment_mode: 'Deployment mode',
      owner_authentication: 'Owner authentication',
      vault: 'Vault',
      agent_profiles: 'Agent profiles',
      projects: 'Projects',
    };
    for (const name of ['not_started', 'partial', 'awaiting_activation', 'activated'] as const) {
      const { api, cli } = captured[name];
      // The CLI reports a fully recorded, unactivated install as `partial`.
      expect(api.body.phase).toBe(name);
      expect(cli.state).toBe(name === 'awaiting_activation' ? 'partial' : name);
      const mock = service(name);
      await act(async () => {
        render(<LiveSetupNotice apiBase="" fetchImpl={mock.fetchImpl} csrfToken="csrf" />);
      });
      const report = screen.queryByTestId('live-doctor-report');
      expect(
        screen
          .queryAllByRole('listitem')
          .filter((item) => !report?.contains(item))
          .map((item) => item.textContent),
      ).toEqual(cli.missing_steps.map((step) => names[step]));
      // The report is read for an activated install only.
      expect(report !== null).toBe(name === 'activated');
      expect(mock.calls.some((call) => call.path === 'doctor')).toBe(name === 'activated');
      if (name === 'activated') {
        expect(screen.getByTestId('live-setup-status').textContent).toBe('Setup is activated.');
        expect(screen.getAllByRole('button')).toHaveLength(1);
        expect(screen.queryByTestId('live-setup-wizard')).toBeNull();
      }
      cleanup();
    }
  });

  it('writes only after review and confirmation, step by step, then activates', async () => {
    const mock = service('not_started');
    let firstTask = 0;
    await wizard(mock, 'Set up this installation', () => firstTask++);
    type('Agent profile name', 'Helper');
    type('Project name', 'App');
    type('Project root directory', 'app');
    expect(screen.queryByRole('button', { name: /^Write step/ })).toBeNull();
    await click('Review setup');
    expect(mock.writes()).toEqual([]);
    expect(screen.getByRole('region', { name: 'Setup review' }).textContent).toContain(
      'mode: local',
    );

    // An edit discards the review and with it the write control.
    type('Vault file', 'other.bin');
    expect(screen.queryByRole('button', { name: /^Write step/ })).toBeNull();
    type('Vault file', 'vault.bin');
    await click('Review setup');

    const steps = [
      'Deployment mode',
      'Owner authentication',
      'Vault',
      'Agent profiles',
      'Projects',
    ];
    for (const step of steps) {
      await click(`Write step: ${step}`);
      expect(mock.writes()).toHaveLength(steps.indexOf(step));
      await click('Confirm');
    }
    await click('Activate setup');
    expect(mock.writes()).toHaveLength(5);
    await click('Confirm');
    expect(mock.writes().map((call) => call.path)).toEqual([
      'setup/steps/deployment_mode',
      'setup/steps/owner_authentication',
      'setup/steps/vault',
      'setup/steps/agent_profiles',
      'setup/steps/projects',
      'setup/activate',
    ]);
    expect(
      mock.writes().map((call) => (call.body as { expected_revision: number }).expected_revision),
    ).toEqual([0, 1, 2, 3, 4, 5]);
    expect((mock.writes()[0]!.body as { manifest: unknown }).manifest).toEqual({
      version: 1,
      deployment_mode: 'local',
      activate: true,
      owner_authentication: { enrollment_token_file: 'owner.token' },
      vault: { file: 'vault.bin', passphrase_file: 'vault.pass', unlock_mode: 'manual' },
      agent_profiles: [{ name: 'Helper', slug: 'helper' }],
      projects: [
        {
          name: 'App',
          slug: 'app',
          root: 'app',
          policy_preset: 'standard',
          agent_profile: 'helper',
        },
      ],
    });
    expect(document.querySelector('input[type="password"]')).toBeNull();
    expect(screen.getByTestId('live-doctor-report').textContent).toContain('doctor.vault');
    expect(mock.calls.filter((call) => call.path === 'doctor')).toHaveLength(1);
    await click('Submit a first task (optional)');
    expect(firstTask).toBe(1);
  });

  it('resumes a partial install at the first missing step and keeps refusals readable', async () => {
    const mock = service('partial', {
      'POST setup/steps/vault': [
        captured.stale_revision,
        { status: 503, body: { error: 'source_unavailable' } },
        { status: 200, body: { unexpected: true } },
      ],
    });
    await wizard(mock, 'Resume setup');
    type('Project name', 'App');
    type('Project root directory', 'app');
    for (const [index, expected] of [
      'Setup moved on since the review. Review again. (version_conflict)',
      'The outcome is unknown and nothing is sent again.',
      'The outcome is unknown and nothing is sent again.',
    ].entries()) {
      await click('Review setup');
      await click('Write step: Vault');
      const reads = mock.calls.filter((call) => call.method === 'GET').length;
      await click('Confirm');
      expect(screen.getByRole('alert').textContent).toContain(expected);
      // Read back, not resent: the write control is gone until a new review.
      expect(mock.calls.filter((call) => call.method === 'GET').length).toBeGreaterThan(reads);
      expect(mock.writes()).toHaveLength(index + 1);
      expect(screen.queryByRole('button', { name: /^Write step/ })).toBeNull();
      expect(document.activeElement).toBe(screen.getByRole('alert'));
      expect(screen.getByLabelText<HTMLInputElement>('Project name').value).toBe('App');
    }
  });

  it('takes recorded profiles and projects from the registry and shows activation refusals', async () => {
    const mock = service('awaiting_activation', {
      'POST setup/activate': [{ status: 409, body: { error: 'setup_in_progress' } }],
    });
    await wizard(mock, 'Resume setup');
    expect(screen.queryByLabelText('Project name')).toBeNull();
    expect(screen.queryByLabelText('Agent profile name')).toBeNull();
    await click('Review setup');
    await click('Activate setup');
    await click('Confirm');
    expect(screen.getByRole('alert').textContent).toContain('Another setup run is writing');
    const sent = (mock.writes()[0]!.body as { manifest: Record<string, unknown> }).manifest;
    expect(sent.agent_profiles).toEqual([
      { name: 'Helper', slug: 'helper', instructions: '', autonomy_level: 'autonomous' },
    ]);
    expect(sent.projects).toMatchObject([{ slug: 'app', root: '/srv/impkeeper/app' }]);
  });

  it('reads back an activation by another run and reports a missed audit entry', async () => {
    const script: Record<string, Answer[]> = {
      'POST setup/activate': [captured.already_activated],
    };
    const mock = service('awaiting_activation', script);
    await wizard(mock, 'Resume setup');
    await click('Review setup');
    await click('Activate setup');
    script['GET setup'] = [captured.activated.api];
    await click('Confirm');
    expect(screen.queryByTestId('live-setup-wizard')).toBeNull();
    const status = screen.getByTestId('live-setup-status');
    expect(status.textContent).toBe('Setup is activated.');
    expect(document.activeElement).toBe(status);
    expect(mock.writes()).toHaveLength(1);
    cleanup();

    const missed = service('awaiting_activation', {
      'POST setup/activate': [
        { status: 200, body: { ...captured.activate.body, audit_incomplete: true } },
      ],
    });
    await wizard(missed, 'Resume setup');
    await click('Review setup');
    await click('Activate setup');
    await click('Confirm');
    expect(screen.getByTestId('live-setup-done').textContent).toContain('audit log missed');
    expect(document.activeElement).toBe(
      screen.getByRole('heading', { name: 'Setup is activated' }),
    );
  });

  it('keeps the wizard, warning and inputs when the read-back fails', async () => {
    const down = { status: 503, body: { error: 'source_unavailable' } };
    const script: Record<string, Answer[]> = { 'POST setup/steps/vault': [down] };
    const mock = service('partial', script);
    await wizard(mock, 'Resume setup');
    type('Project name', 'App');
    type('Project root directory', 'app');
    await click('Review setup');
    await click('Write step: Vault');
    script['GET setup'] = [down];
    await click('Confirm');
    expect(screen.getByRole('alert').textContent).toContain('outcome is unknown');
    expect(screen.getByTestId('live-setup-notice').textContent).toContain('last check failed');
    expect(screen.getByLabelText<HTMLInputElement>('Project name').value).toBe('App');

    // A refused review reads back too.
    script['POST setup/review'] = [down];
    script['GET setup'] = [{ status: 200, body: {} }];
    await click('Review setup');
    expect(screen.getByTestId('live-setup-wizard')).not.toBeNull();
    expect(screen.getByLabelText<HTMLInputElement>('Project name').value).toBe('App');

    // No write until a read succeeds.
    await click('Review setup');
    script['GET setup'] = [down];
    await click('Check again');
    const button = () => screen.getByRole<HTMLButtonElement>('button', { name: /^Write step/ });
    expect(button().disabled).toBe(true);
    await click('Check again');
    expect(button().disabled).toBe(false);

    await click('Close');
    expect(screen.queryByTestId('live-setup-wizard')).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Resume setup' }));
  });

  it('retries a failed registry read and drops an unchecked agent profile choice', async () => {
    const [helper] = captured.agent_profiles.body.agent_profiles;
    const two = {
      status: 200,
      body: {
        ...captured.agent_profiles.body,
        agent_profiles: [helper, { ...helper, slug: 'other', name: 'Other' }],
      },
    };
    const recorded = { status: 200, body: body('partial', ALL.slice(0, 4), ALL.slice(4)) };
    const mock = service('partial', {
      'GET agent-profiles': [{ status: 503, body: { error: 'source_unavailable' } }, two],
      'GET setup': [recorded, recorded],
    });
    await wizard(mock, 'Resume setup');
    const review = () => screen.getByRole<HTMLButtonElement>('button', { name: 'Review setup' });
    expect(review().disabled).toBe(true);
    await click('Retry');
    expect(review().disabled).toBe(false);
    type('Project name', 'App');
    type('Project root directory', 'app');
    type('Agent profile', 'other');
    await act(async () => {
      fireEvent.click(screen.getByRole('checkbox', { name: 'Other other' }));
    });
    await click('Review setup');
    const sent = mock.calls.find((call) => call.path === 'setup/review')!.body;
    expect(sent).toMatchObject({ manifest: { projects: [{ agent_profile: 'helper' }] } });
  });

  it('shows a completed install as status without a wizard', async () => {
    const mock = service('activated');
    await act(async () => {
      render(<LiveSetupNotice apiBase="" fetchImpl={mock.fetchImpl} csrfToken="csrf" />);
    });
    expect(screen.getByTestId('live-setup-status').textContent).toBe('Setup is activated.');
    expect(screen.getAllByRole('button').map((button) => button.textContent)).toEqual([
      'Read doctor report again',
    ]);
    expect(mock.calls.map((call) => `${call.method} ${call.path}`)).toEqual([
      'GET setup',
      'GET doctor',
    ]);
  });

  it('explains a refused token file', () => {
    expect(liveSetupRefusalText('invalid_path: enrollment_token_file')).toContain(
      'separate token file',
    );
  });
});

describe('live doctor report', () => {
  const report = captured.doctor.body;

  it('shows each check with its state and remedy', async () => {
    const mock = service('activated');
    await act(async () => {
      render(<LiveSetupNotice apiBase="" fetchImpl={mock.fetchImpl} />);
    });
    const section = screen.getByTestId('live-doctor-report');
    expect(section.querySelector('[role="status"]')?.textContent).toBe(
      `Checks failed: ${report.summary.ok} ok, ${report.summary.info} info, ${report.summary.warn} warning, ${report.summary.fail} failed.`,
    );
    expect(section.querySelector('details')?.open).toBe(true);
    const items = [...section.querySelectorAll('li')];
    expect(items.map((item) => item.querySelector('code')?.textContent)).toEqual(
      report.checks.map((check) => check.id),
    );
    const vault = items.find((item) => item.textContent?.includes('doctor.vault'))!;
    const check = report.checks.find((entry) => entry.id === 'doctor.vault')!;
    expect(vault.textContent).toContain('Failed');
    expect(vault.textContent).toContain(`Remedy: ${check.remediation}`);
  });

  it('reports a failed or invalid read as unavailable and retries by reading only', async () => {
    const mock = service('activated', {
      'GET doctor': [
        { status: 503, body: { error: 'source_unavailable' } },
        { status: 200, body: { ...report, passed: true } },
      ],
    });
    await act(async () => {
      render(<LiveSetupNotice apiBase="" fetchImpl={mock.fetchImpl} csrfToken="csrf" />);
    });
    for (let read = 0; read < 2; read++) {
      const section = screen.getByTestId('live-doctor-report');
      expect(section.textContent).toContain('Doctor report unavailable.');
      expect(section.textContent).toContain('impkeeper doctor --db <state database>');
      expect(section.querySelector('li')).toBeNull();
      await click('Retry doctor report');
    }
    expect(screen.getByTestId('live-doctor-report').textContent).toContain('doctor.vault');
    expect(mock.calls.map((call) => `${call.method} ${call.path}`)).toEqual([
      'GET setup',
      'GET doctor',
      'GET doctor',
      'GET doctor',
    ]);
  });

  it('reads a shown report again and warns before a database restore', async () => {
    const broken = {
      ...report,
      checks: report.checks.map((check) =>
        check.id === 'doctor.sqlite_integrity' ? { ...check, severity: 'fail' } : check,
      ),
      passed: false,
      summary: { ...report.summary, ok: report.summary.ok - 1, fail: report.summary.fail + 1 },
    };
    const mock = service('activated', { 'GET doctor': [{ status: 200, body: broken }] });
    await act(async () => {
      render(<LiveSetupNotice apiBase="" fetchImpl={mock.fetchImpl} csrfToken="csrf" />);
    });
    const section = () => screen.getByTestId('live-doctor-report').textContent;
    expect(section()).toContain('Read the report again before restoring from backup.');
    await click('Read doctor report again');
    expect(section()).not.toContain('before restoring from backup');
    expect(mock.calls.map((call) => `${call.method} ${call.path}`)).toEqual([
      'GET setup',
      'GET doctor',
      'GET doctor',
    ]);
  });

  it('accepts only the documented bounded shape', () => {
    expect(parseLiveDoctor(report).ok).toBe(true);
    const [first, ...rest] = report.checks;
    for (const invalid of [
      { ...report, detail: {} },
      { ...report, contract_version: 27 },
      { ...report, doctor_contract_version: 2 },
      { ...report, strict: true },
      { ...report, summary: { ...report.summary, fail: 0 } },
      { ...report, checks: [] },
      { ...report, checks: [{ ...first, detail: {} }, ...rest] },
      { ...report, checks: [{ ...first, severity: 'broken' }, ...rest] },
      { ...report, checks: [{ ...first, message: 'x'.repeat(2049) }, ...rest] },
      { ...report, checks: [{ ...first, remediation: 1 }, ...rest] },
    ]) {
      expect(parseLiveDoctor(invalid)).toEqual({ ok: false, label: 'payload_invalid' });
    }
  });
});
