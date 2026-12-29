import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { LiveRegistry } from '@impkeeper/design-system';

const profile = {
  slug: 'helper',
  name: 'Helper',
  instructions: '',
  preferred_model: null,
  autonomy_level: 'autonomous',
  created_at: 1_767_225_600,
};
const project = (slug: string) => ({
  slug,
  name: slug.toUpperCase(),
  root: `/srv/${slug}`,
  policy_preset: 'standard',
  data_class: 'confidential',
  agent_profile: 'helper',
  indexing: slug === 'beta' ? { include: ['src/**'], exclude: [] } : null,
  created_at: 1_767_225_600,
});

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
    if (url.endsWith('/auth/session')) {
      return reply(200, {
        session_id: 'session-1',
        csrf_token: 'csrf-1-abcdef0123456789',
        projects: ['alpha', 'beta'],
      });
    }
    if (init.method === 'POST') {
      return url.endsWith('/projects')
        ? reply(201, { contract_version: 28, project: project('delta') })
        : reply(201, { contract_version: 28, agent_profile: profile });
    }
    return url.endsWith('/projects')
      ? reply(200, {
          contract_version: 28,
          projects: [project('alpha'), project('beta'), project('gamma')],
          truncated: false,
        })
      : reply(200, { contract_version: 28, agent_profiles: [profile], truncated: false });
  }) as unknown as typeof fetch;
  render(
    <LiveRegistry
      apiBase=""
      project="alpha"
      csrfToken="csrf-1-abcdef0123456789"
      fetchImpl={fetchImpl}
    />,
  );
  const posts = () => calls.filter((call) => call.init.method === 'POST');
  return { calls, posts };
}

async function click(testId: string) {
  await act(async () => {
    fireEvent.click(screen.getByTestId(testId));
  });
}

const fill = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

afterEach(cleanup);

describe('live projects and agent profiles', () => {
  it('loads on demand and offers to open only served projects', async () => {
    const { calls } = open();
    expect(calls).toHaveLength(0);
    await click('live-registry-load');
    expect(screen.getByTestId('live-registry-project-alpha').textContent).toContain('Open now');
    expect(screen.getByRole('link', { name: 'Open BETA' }).getAttribute('href')).toBe(
      '?live=1&project=beta',
    );
    expect(screen.getByTestId('live-registry-project-gamma').textContent).toContain(
      'Not served by this service',
    );
  });

  it('creates a profile and a project with only the given fields', async () => {
    const { posts } = open();
    await click('live-registry-load');
    fill('Profile name', 'Helper');
    await click('live-registry-create-profile');
    fill('Project name', 'Delta');
    fill('Root directory on the service host', '/srv/delta');
    fill('Policy preset', 'local_only');
    fill('Agent profile', 'helper');
    await click('live-registry-create-project');
    expect(posts().map((call) => [call.url, JSON.parse(String(call.init.body))])).toEqual([
      ['/api/v1/agent-profiles', { name: 'Helper', autonomy_level: 'autonomous' }],
      [
        '/api/v1/projects',
        { name: 'Delta', root: '/srv/delta', policy_preset: 'local_only', agent_profile: 'helper' },
      ],
    ]);
    const post = posts()[0].init.headers as Record<string, string>;
    expect(post['X-CSRF-Token']).toBe('csrf-1-abcdef0123456789');
  });

  it('shows the refusal and rejects an unexpected shape', async () => {
    open((call) =>
      call.init.method === 'POST' ? reply(409, { error: 'already_exists' }) : undefined,
    );
    await click('live-registry-load');
    fill('Profile name', 'Helper');
    await click('live-registry-create-profile');
    expect(screen.getByRole('alert').textContent).toContain('already exists');
    cleanup();
    open((call) =>
      call.url.endsWith('/projects')
        ? reply(200, { contract_version: 18, projects: [], truncated: false })
        : undefined,
    );
    await click('live-registry-load');
    expect(screen.getByRole('alert').textContent).toContain('payload_invalid');
  });

  it('rejects a project with a missing or malformed indexing key', async () => {
    const { indexing: _, ...missing } = project('alpha');
    for (const bad of [missing, { ...missing, indexing: { include: [1], exclude: [] } }]) {
      open((call) =>
        call.url.endsWith('/projects')
          ? reply(200, { contract_version: 28, projects: [bad], truncated: false })
          : undefined,
      );
      await click('live-registry-load');
      expect(screen.getByRole('alert').textContent).toContain('payload_invalid');
      cleanup();
    }
  });
});
