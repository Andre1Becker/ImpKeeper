import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  applyLiveChatEvent,
  mergeLiveChatTurn,
  LiveChat,
  LiveChatCentre,
  LiveWorkspace,
  parseLiveChatDetail,
  parseLiveChatList,
  type LiveChatTurn,
} from '@impkeeper/design-system';

const ID = `c-${'1'.repeat(32)}`;
const CSRF = 'csrf-1-abcdef0123456789';

const conversation = {
  conversation_id: ID,
  project_id: 'alpha',
  title: 'First',
  model: null,
  created_at: 1_767_225_600,
};
const turn = (turn_no: number, over: Partial<LiveChatTurn> = {}): LiveChatTurn => ({
  turn_no,
  role: turn_no % 2 ? 'user' : 'assistant',
  content: '',
  status: 'complete',
  reason: null,
  model: null,
  model_version: null,
  input_tokens: null,
  output_tokens: null,
  created_at: 1_767_225_600,
  updated_at: 1_767_225_600,
  proposal: null,
  ...over,
});
const list = {
  contract_version: 27,
  conversations: [conversation],
  models: ['model-a', 'model-b'],
  profile_model: null,
};
const detail = {
  contract_version: 27,
  conversation,
  tasks: [],
  turns: [turn(1, { content: 'hello' })],
  cursor: 'cursor-0',
};

const APPROVAL = 'apr-1';
const HASH = 'a'.repeat(64);
const approval = {
  approval_id: APPROVAL,
  project_id: 'alpha',
  task_id: 'task-1',
  tool: 'read_test_report',
  operation: 'read',
  target: 'report.xml',
  parameters: {},
  credential_scope: [],
  risk: 'R1_low',
  scope_hash: HASH,
  status: 'pending',
  created_at: 1_767_225_600,
  expires_at: null,
  one_time: true,
  decided_at: null,
  decided_by: null,
};
const entry = (taskId: string, status: string, approvals: unknown[] = []) => ({
  after_turn_no: 1,
  created_at: 1_767_225_600,
  goal: 'Cite the failing test.',
  task: {
    task_id: taskId,
    status,
    step: 0,
    version: 1,
    attempt: 1,
    wait_reason: null,
    resume_policy: 'manual',
    next_eligible_at: null,
    updated_at: 1_767_225_600,
  },
  progress: status === 'completed' ? ['report read'] : [],
  next_step: null,
  approvals,
  latest_approval: null as unknown,
  result: null as unknown,
});
const taskFrame = (task: unknown) =>
  `event: conversation_task\ndata: ${JSON.stringify({
    contract_version: 27,
    conversation_id: ID,
    task,
  })}\n\n`;

const frame = (seq: number, turn_no: number, kind: 'turn' | 'delta', data: unknown) =>
  `id: ${seq}\nevent: conversation_event\ndata: ${JSON.stringify({
    contract_version: 27,
    cursor: `cursor-${seq}`,
    event: { seq, conversation_id: ID, turn_no, kind, data },
  })}\n\n`;

const reply = (status: number, body: unknown) => ({
  ok: status < 300,
  status,
  text: async () => JSON.stringify(body),
});

/** A 200 event stream that delivers `chunks`, then closes or stays open. */
function stream(chunks: string[], hang = false) {
  let index = 0;
  return {
    ok: true,
    status: 200,
    headers: { get: () => 'text/event-stream' },
    text: async () => '',
    body: {
      getReader: () => ({
        read: () => {
          if (index < chunks.length) {
            return Promise.resolve({
              done: false,
              value: new TextEncoder().encode(chunks[index++]),
            });
          }
          return hang ? new Promise(() => {}) : Promise.resolve({ done: true });
        },
      }),
    },
  };
}

type Call = { url: string; init: RequestInit };

function harness(answer: (call: Call) => unknown = () => undefined) {
  const calls: Call[] = [];
  const fetchImpl = (async (url: string, init: RequestInit = {}) => {
    const call = { url, init };
    calls.push(call);
    const override = answer(call);
    if (override !== undefined) {
      return override;
    }
    if (url.includes('/events')) {
      return stream([], true);
    }
    if (url.endsWith('/conversations')) {
      return reply(200, list);
    }
    return url.endsWith(ID) ? reply(200, detail) : reply(404, { error: 'not_found' });
  }) as unknown as typeof fetch;
  return { calls, fetchImpl };
}

async function settle() {
  for (let i = 0; i < 30; i += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  }
}

async function open(answer?: (call: Call) => unknown) {
  const api = harness(answer);
  render(
    <LiveChat
      apiBase=""
      project="alpha"
      csrfToken={CSRF}
      fetchImpl={api.fetchImpl}
      sleepImpl={async () => {}}
    />,
  );
  await settle();
  return api;
}

const composer = () => screen.getByTestId('chat-input') as HTMLTextAreaElement;
const type = (text: string) => fireEvent.change(composer(), { target: { value: text } });
const enter = async (shiftKey = false) => {
  fireEvent.keyDown(composer(), { key: 'Enter', shiftKey });
  await settle();
};

afterEach(() => {
  cleanup();
  localStorage.clear();
});

describe('live chat client', () => {
  it('parses the contract shapes strictly', () => {
    expect(parseLiveChatList(list, 'alpha').ok).toBe(true);
    expect(parseLiveChatList({ ...list, extra: 1 }, 'alpha').ok).toBe(false);
    expect(parseLiveChatList(list, 'beta').ok).toBe(false);
    expect(parseLiveChatDetail(detail, 'alpha', ID).ok).toBe(true);
    const bad = { ...detail, turns: [turn(1, { status: 'thinking' as 'complete' })] };
    expect(parseLiveChatDetail(bad, 'alpha', ID).ok).toBe(false);
  });

  it('appends deltas and replaces turns', () => {
    let turns = applyLiveChatEvent([], {
      seq: 1,
      turn_no: 2,
      kind: 'turn',
      turn: turn(2, { status: 'streaming' }),
    });
    turns = applyLiveChatEvent(turns, { seq: 2, turn_no: 2, kind: 'delta', text: 'ab' });
    turns = applyLiveChatEvent(turns, { seq: 3, turn_no: 2, kind: 'delta', text: 'cd' });
    expect(turns[0]!.content).toBe('abcd');
    turns = applyLiveChatEvent(turns, {
      seq: 4,
      turn_no: 2,
      kind: 'turn',
      turn: turn(2, { content: 'abcd' }),
    });
    expect(turns).toEqual([turn(2, { content: 'abcd' })]);
  });

  it('reconnects with the last cursor, ignores pings and never repeats text', async () => {
    const first = frame(1, 2, 'turn', turn(2, { status: 'streaming' }));
    const second = frame(2, 2, 'delta', { text: 'Hi ' });
    let streams = 0;
    const api = await open(({ url }) => {
      if (!url.includes('/events')) {
        return undefined;
      }
      streams += 1;
      // The second connection repeats one frame; it must not apply twice.
      return streams === 1
        ? stream([': ping\n\n', taskFrame(entry('task-1', 'queued')), first, second])
        : stream([': pi', 'ng\n\n', second + frame(3, 2, 'delta', { text: 'there' })], true);
    });
    const urls = api.calls.filter((call) => call.url.includes('/events')).map((call) => call.url);
    expect(urls[0]).toContain('?cursor=cursor-0');
    expect(urls[1]).toContain('?cursor=cursor-2');
    expect(screen.getByTestId('chat-turn-2').querySelector('.sb-chat-text')!.textContent).toBe(
      'Hi there',
    );
  });

  it('keeps the typed message on a refusal and never resends', async () => {
    const api = await open(({ init }) =>
      init.method === 'POST' ? reply(409, { error: 'no_eligible_route' }) : undefined,
    );
    type('please help');
    await enter(true);
    expect(api.calls.some((call) => call.init.method === 'POST')).toBe(false);
    await enter();
    expect(screen.getByTestId('chat-refusal').textContent).toContain('No eligible model route');
    expect(composer().value).toBe('please help');
    const posts = api.calls.filter((call) => call.init.method === 'POST');
    expect(posts).toHaveLength(1);
    expect(JSON.parse(String(posts[0]!.init.body))).toEqual({ text: 'please help' });
    expect((posts[0]!.init.headers as Record<string, string>)['X-CSRF-Token']).toBe(CSRF);
  });

  it('sends the chosen model, clears the message and offers cancel while replying', async () => {
    const running = turn(3, { status: 'streaming' });
    const api = await open(({ url, init }) => {
      if (url.endsWith('/messages')) {
        return reply(202, {
          contract_version: 27,
          user_turn: turn(2, { role: 'user', content: 'go' }),
          turn: { ...running, role: 'assistant' },
        });
      }
      return init.method === 'POST'
        ? reply(200, { contract_version: 27, turn: turn(3, { status: 'cancelled' }) })
        : undefined;
    });
    fireEvent.change(screen.getByTestId('chat-model'), { target: { value: 'model-b' } });
    type('go');
    await enter();
    expect(composer().value).toBe('');
    expect(
      JSON.parse(String(api.calls.find((call) => call.url.endsWith('/messages'))!.init.body)),
    ).toEqual({ text: 'go', model: 'model-b' });
    await act(async () => {
      fireEvent.click(screen.getByTestId('chat-cancel'));
    });
    expect(api.calls.some((call) => call.url.endsWith('/cancel'))).toBe(true);
  });

  it('follows the stream again when a send finds it stopped', async () => {
    let down = true;
    const api = await open(({ url }) => {
      if (url.endsWith('/messages')) {
        down = false;
        return reply(202, {
          contract_version: 27,
          user_turn: turn(2, { role: 'user', content: 'go' }),
          turn: turn(3, { role: 'assistant', status: 'streaming' }),
        });
      }
      return url.includes('/events') && down
        ? reply(503, { error: 'source_unavailable' })
        : undefined;
    });
    expect(screen.getByTestId('chat-stream-failed')).toBeTruthy();
    const before = api.calls.filter((call) => call.url.includes('/events')).length;
    type('go');
    await enter();
    expect(api.calls.filter((call) => call.url.includes('/events')).length).toBeGreaterThan(before);
    expect(screen.queryByTestId('chat-stream-failed')).toBeNull();
  });

  it('says why chat is unavailable', async () => {
    await open(() => reply(404, { error: 'unknown_project' }));
    expect(screen.getByTestId('chat-unavailable').textContent).toContain('registry');
  });

  it('shows the task view when a task is picked while chatting', async () => {
    const { fetchImpl } = harness();
    const centre = (taskPick: number) => (
      <LiveChatCentre
        apiBase=""
        project="alpha"
        csrfToken={CSRF}
        fetchImpl={fetchImpl}
        taskPick={taskPick}
      >
        <p>tasks</p>
      </LiveChatCentre>
    );
    const view = render(centre(0));
    await settle();
    const pressed = () => screen.getByTestId('chat-view-tasks').getAttribute('aria-pressed');
    expect(pressed()).toBe('false');
    view.rerender(centre(1));
    expect(pressed()).toBe('true');
  });

  it('drops chat data with the session and ignores a late answer', async () => {
    let release = () => {};
    const api = harness(({ url, init }) => {
      if (url.endsWith('/auth/session')) {
        return reply(200, { session_id: 'session-1', csrf_token: CSRF, projects: ['alpha'] });
      }
      if (url.endsWith('/tasks')) {
        return reply(200, {
          contract_version: 27,
          project_id: 'alpha',
          tasks: [],
          truncated: false,
        });
      }
      if (init.method === 'POST') {
        return new Promise((resolve) => {
          release = () => resolve(reply(409, { error: 'reply_limit' }));
        });
      }
      return undefined;
    });
    render(<LiveWorkspace fetchImpl={api.fetchImpl} sleepImpl={async () => {}} />);
    await settle();
    // Served conversations make chat the first centre view.
    expect(screen.getByTestId('chat-view-chat').getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByTestId('chat-turn-1').textContent).toContain('hello');
    type('secret plan');
    fireEvent.keyDown(composer(), { key: 'Enter' });
    fireEvent.click(screen.getByTestId('live-disconnect'));
    release();
    await settle();
    expect(screen.queryByTestId('chat-input')).toBeNull();
    expect(document.body.textContent).not.toContain('secret plan');
    expect(document.body.textContent).not.toContain('hello');
  });
});

const click = async (testId: string) => {
  fireEvent.click(screen.getByTestId(testId));
  await settle();
};
const goalInput = () => screen.getByTestId('chat-task-goal') as HTMLInputElement;
const startTask = async (goal: string) => {
  if (screen.queryByTestId('chat-task-goal') === null) {
    await click('chat-task-open');
  }
  fireEvent.change(goalInput(), { target: { value: goal } });
  await click('chat-task-review');
  await click('chat-task-confirm');
};
const posts = (calls: Call[]) => calls.filter((call) => call.init.method === 'POST');

describe('tasks in chat', () => {
  it('starts only on confirmation, keeps a refused goal and never resends', async () => {
    let answer: () => unknown = () => reply(403, { error: 'provider_policy_denied' });
    const api = await open(({ init }) => (init.method === 'POST' ? answer() : undefined));
    await click('chat-task-open');
    fireEvent.change(goalInput(), { target: { value: 'Cite it.' } });
    await click('chat-task-review');
    expect(posts(api.calls)).toHaveLength(0);
    await click('chat-task-confirm');
    expect(screen.getByTestId('chat-refusal').textContent).toContain('does not allow');
    expect(goalInput().value).toBe('Cite it.');

    answer = () => reply(503, { error: 'source_unavailable' });
    await startTask('Cite it.');
    expect(screen.getByTestId('chat-refusal').textContent).toContain('outcome is unknown');
    expect(goalInput().value).toBe('Cite it.');
    expect(posts(api.calls)).toHaveLength(2);

    await startTask('Cite it.');
    const ids = posts(api.calls).map((call) => JSON.parse(String(call.init.body)).task_id);
    expect(ids).toHaveLength(3);
    expect(new Set(ids).size).toBe(1);
  });

  it('finds a task whose start answer was lost, without a second write', async () => {
    let started = '';
    const api = await open(({ url, init }) => {
      if (init.method === 'POST') {
        started = JSON.parse(String(init.body)).task_id;
        return reply(503, { error: 'source_unavailable' });
      }
      return url.endsWith(ID) && started !== ''
        ? reply(200, { ...detail, tasks: [entry(started, 'queued')] })
        : undefined;
    });
    await startTask('Cite it.');
    expect(screen.getByTestId(`chat-task-${started}`).getAttribute('data-status')).toBe('queued');
    expect(screen.getByTestId('chat-notice').textContent).toBe('Task started.');
    expect(posts(api.calls)).toHaveLength(1);
  });

  it('follows the stream and decides an approval after confirmation', async () => {
    const api = await open(({ url, init }) => {
      if (init.method === 'POST') {
        return reply(200, {
          contract_version: 27,
          approval: { ...approval, status: 'approved', decided_at: 1, decided_by: 'owner' },
        });
      }
      if (url.endsWith(ID)) {
        return reply(200, { ...detail, tasks: [entry('task-1', 'queued')] });
      }
      return url.includes('/events')
        ? stream([taskFrame(entry('task-1', 'waiting_for_approval', [approval]))], true)
        : undefined;
    });
    expect(screen.getByTestId('chat-task-task-1').getAttribute('data-status')).toBe(
      'waiting_for_approval',
    );
    await click(`chat-approval-approve-${APPROVAL}`);
    expect(screen.getByTestId('chat-approval-confirm-text').textContent).toContain(HASH);
    expect(posts(api.calls)).toHaveLength(0);
    await click('chat-approval-confirm');
    expect(posts(api.calls)).toHaveLength(1);
    expect(posts(api.calls)[0]!.url).toContain(`/approvals/${APPROVAL}/decision`);
    expect(JSON.parse(String(posts(api.calls)[0]!.init.body))).toEqual({
      decision: 'approve',
      expected_scope_hash: HASH,
    });
    expect(screen.queryByTestId(`chat-approval-approve-${APPROVAL}`)).toBeNull();
    expect(screen.getByTestId('chat-notice').textContent).toContain('approved');
    // The task still waits with nothing pending: the note and the explanation both show.
    expect(screen.getByTestId(`chat-decision-${APPROVAL}`).textContent).toContain('approved');
    expect(screen.getByTestId('chat-no-approval-task-1').textContent).toContain(
      'does not report why',
    );
  });

  it('calls a garbled decision answer an unknown outcome', async () => {
    const api = await open(({ url, init }) => {
      if (init.method === 'POST') {
        return { ok: true, status: 200, text: async () => '<html>' };
      }
      return url.endsWith(ID)
        ? reply(200, {
            ...detail,
            tasks: [entry('task-1', 'waiting_for_approval', [approval])],
          })
        : undefined;
    });
    await click(`chat-approval-approve-${APPROVAL}`);
    await click('chat-approval-confirm');
    expect(screen.getByTestId('chat-refusal').textContent).toContain(
      'Whether the decision was recorded is unknown',
    );
    expect(posts(api.calls)).toHaveLength(1);
  });

  it('shows the confirmed report result from the stream as plain text', async () => {
    const result = { test: 'suite::<b>', file: 'src/a.rs', line: 7 };
    const done = { ...entry('task-1', 'completed'), result: { ...result, test: 'suite::case' } };
    await open(({ url }) =>
      url.includes('/events') ? stream([taskFrame(done)], true) : undefined,
    );
    const shown = screen.getByTestId('chat-result-task-1').textContent;
    expect(shown).toContain('not a model answer');
    expect(shown).toContain('suite::case in src/a.rs, line 7');
    const parsed = (value: unknown) =>
      parseLiveChatDetail({ ...detail, tasks: [{ ...done, result: value }] }, 'alpha', ID).ok;
    expect(parsed(null)).toBe(true);
    expect(parsed(result)).toBe(false);
    expect(parsed({ ...done.result, extra: 1 })).toBe(false);
    expect(parseLiveChatDetail({ ...detail, tasks: [entry('t', 'queued')] }, 'alpha', ID).ok).toBe(
      true,
    );
  });

  it('keeps a denial at its task and claims none it was not told', async () => {
    const api = await open(({ url, init }) => {
      if (init.method === 'POST') {
        return reply(200, {
          contract_version: 27,
          approval: { ...approval, status: 'denied', decided_at: 1 },
        });
      }
      const parked = entry('task-2', 'waiting_for_approval');
      const decided = {
        ...entry('task-1', 'waiting_for_approval', [approval]),
        latest_approval: { approval_id: APPROVAL, status: 'denied' },
      };
      return url.endsWith(ID) ? reply(200, { ...detail, tasks: [decided, parked] }) : undefined;
    });
    expect(screen.getByTestId('chat-latest-approval-task-1')).toBeTruthy();
    expect(screen.getByTestId(`chat-approval-deny-${APPROVAL}`)).toBeTruthy();
    expect(screen.queryByTestId('chat-no-approval-task-1')).toBeNull();
    const unlisted = screen.getByTestId('chat-no-approval-task-2').textContent;
    expect(unlisted).toContain('does not report why');
    expect(unlisted).not.toContain('denied');

    await click(`chat-approval-deny-${APPROVAL}`);
    await click('chat-approval-close');
    expect(posts(api.calls)).toHaveLength(0);
    await click(`chat-approval-deny-${APPROVAL}`);
    await click('chat-approval-confirm');
    expect(screen.getByTestId(`chat-decision-${APPROVAL}`).textContent).toContain('denied');
    expect(screen.getByTestId('chat-task-task-1').textContent).toContain('denied');
    expect(screen.queryByTestId('chat-latest-approval-task-1')).toBeNull();
    expect(screen.queryByTestId(`chat-approval-deny-${APPROVAL}`)).toBeNull();
    expect(screen.queryByTestId('chat-no-approval-task-1')).toBeNull();
    expect(posts(api.calls)).toHaveLength(1);
    expect(JSON.parse(String(posts(api.calls)[0]!.init.body)).decision).toBe('deny');
  });

  it('shows a decided approval after a fresh load and claims a denial only for denied', async () => {
    const decided = (task: string, status: string) => ({
      ...entry(task, 'waiting_for_approval'),
      latest_approval: { approval_id: `apr-${status}`, status },
    });
    const open1 = {
      ...entry('task-1', 'waiting_for_approval', [approval]),
      latest_approval: { approval_id: APPROVAL, status: 'pending' },
    };
    const others = ['approved', 'consumed', 'expired', 'invalidated'];
    const tasks = [
      open1,
      decided('task-denied', 'denied'),
      ...others.map((status) => decided(`task-${status}`, status)),
    ];
    const api = await open(({ url }) =>
      url.endsWith(ID) ? reply(200, { ...detail, tasks }) : undefined,
    );
    const card = (task: string) => screen.getByTestId(`chat-task-${task}`).textContent;
    expect(card('task-denied')).toContain('apr-denied of this task was denied');
    expect(screen.queryByTestId('chat-no-approval-task-denied')).toBeNull();
    expect(screen.getByTestId(`chat-approval-deny-${APPROVAL}`)).toBeTruthy();
    expect(screen.queryByTestId('chat-latest-approval-task-1')).toBeNull();
    expect(card('task-1')).not.toContain('denied');
    expect(others.map((status) => card(`task-${status}`)!.includes('denied'))).toEqual(
      others.map(() => false),
    );
    expect(card('task-consumed')).toContain('was used');
    expect(card('task-expired')).toContain('expired');
    expect(screen.getByTestId('chat-no-approval-task-expired').textContent).toContain(
      'does not report why',
    );
    expect(posts(api.calls)).toHaveLength(0);
  });

  it('requires a well-formed latest_approval key', () => {
    const ok = (value: unknown) =>
      parseLiveChatDetail({ ...detail, tasks: [value] }, 'alpha', ID).ok;
    const base = entry('task-1', 'queued');
    const latest = { approval_id: APPROVAL, status: 'denied' };
    expect(ok({ ...base, latest_approval: latest })).toBe(true);
    const missing: Partial<typeof base> = { ...base };
    delete missing.latest_approval;
    expect(ok(missing)).toBe(false);
    for (const bad of [
      'denied',
      { ...latest, status: 'withdrawn' },
      { ...latest, approval_id: '<b>' },
      { ...latest, reason: 'x' },
    ]) {
      expect(ok({ ...base, latest_approval: bad })).toBe(false);
    }
  });

  it('shows a failed history read as unavailable and retries by reading only', async () => {
    let down = true;
    const api = await open(({ url }) =>
      down && url.endsWith(ID) ? reply(503, { error: 'source_unavailable' }) : undefined,
    );
    const banner = () => screen.getByTestId('chat-history-unavailable');
    expect(banner().textContent).toContain('History unavailable');
    expect(banner().textContent).not.toContain('out of date');
    expect(screen.getByTestId('chat-log').textContent).toBe('History unavailable.');
    type('go');
    await enter();
    expect(posts(api.calls)).toHaveLength(0);
    down = false;
    fireEvent.click(screen.getByText('Reload conversation'));
    await settle();
    expect(screen.queryByTestId('chat-history-unavailable')).toBeNull();
    expect(screen.getByTestId('chat-turn-1').textContent).toContain('hello');
    expect(posts(api.calls)).toHaveLength(0);
  });

  it('reads back after a cancel of unknown outcome and marks an unread history old', async () => {
    let cancelled = false;
    const api = await open(({ url, init }) => {
      if (init.method === 'POST') {
        cancelled = true;
        return reply(503, { error: 'source_unavailable' });
      }
      if (!url.endsWith(ID)) {
        return undefined;
      }
      return cancelled
        ? reply(503, { error: 'source_unavailable' })
        : reply(200, {
            ...detail,
            turns: [turn(1, { content: 'hello' }), turn(2, { status: 'streaming' })],
          });
    });
    await click('chat-cancel');
    expect(screen.getByTestId('chat-refusal').textContent).toContain('unknown');
    expect(screen.getByTestId('chat-history-unavailable').textContent).toContain('out of date');
    expect(screen.getByTestId('chat-turn-1').textContent).toContain('hello');
    fireEvent.click(screen.getByText('Reload conversation'));
    await settle();
    expect(posts(api.calls)).toHaveLength(1);
  });

  it('bounds recorded task text and never renders it as markup', async () => {
    const long = `<img src=x>${'a'.repeat(600)}`;
    const odd = { ...entry('task-1', 'queued'), goal: long, progress: [long], next_step: long };
    await open(({ url }) =>
      url.endsWith(ID) ? reply(200, { ...detail, tasks: [odd] }) : undefined,
    );
    const card = screen.getByTestId('chat-task-task-1');
    const cut = `${long.slice(0, 512)}… (truncated)`;
    expect([...card.querySelectorAll('bdi')].map((node) => node.textContent)).toEqual([
      cut,
      cut,
      cut,
    ]);
    expect(card.getAttribute('aria-label')).toBe(`Task: ${cut}`);
    expect(card.querySelector('img')).toBeNull();
  });

  it('refuses a task entry that carries another task\u2019s approval', () => {
    const foreign = entry('task-2', 'waiting_for_approval', [approval]);
    expect(parseLiveChatDetail({ ...detail, tasks: [foreign] }, 'alpha', ID).ok).toBe(false);
  });
});

describe('task proposals', () => {
  const goal = 'Cite <b>the</b> failing test.';
  const proposing = (task_id: string | null = null) =>
    turn(2, { role: 'assistant', proposal: { goal, task_id } });
  const stateOf = () => screen.getByTestId('chat-proposal-2').getAttribute('data-state');
  const body = (call: Call) => JSON.parse(String(call.init.body));

  it('shows a streamed proposal-only reply as plain text and starts it once', async () => {
    const api = await open(({ url, init }) => {
      if (init.method === 'POST') {
        const sent = JSON.parse(String(init.body));
        return reply(201, { contract_version: 27, task: entry(sent.task_id, 'queued') });
      }
      return url.includes('/events') ? stream([frame(1, 2, 'turn', proposing())], true) : undefined;
    });
    const card = screen.getByTestId('chat-proposal-2');
    expect(stateOf()).toBe('proposed');
    expect(card.textContent).toContain('suggested by the model');
    expect(card.textContent).toContain('Nothing has run');
    expect(card.querySelector('bdi')!.textContent).toBe(goal);
    expect(card.querySelector('b')).toBeNull();
    await click('chat-proposal-start-2');
    expect(posts(api.calls)).toHaveLength(0);
    expect(document.activeElement).toBe(screen.getByTestId('chat-task-confirm'));
    await click('chat-task-confirm');
    expect(posts(api.calls)).toHaveLength(1);
    expect(body(posts(api.calls)[0]!)).toMatchObject({ goal, proposal_turn_no: 2 });
    expect(stateOf()).toBe('started');
    expect(screen.queryByTestId('chat-proposal-start-2')).toBeNull();
  });

  it('keeps the proposal after a refusal and never resends an unknown outcome', async () => {
    let answer = () => reply(403, { error: 'provider_policy_denied' });
    const api = await open(({ url, init }) => {
      if (init.method === 'POST') {
        return answer();
      }
      return url.endsWith(ID) ? reply(200, { ...detail, turns: [proposing()] }) : undefined;
    });
    await click('chat-proposal-start-2');
    await click('chat-task-confirm');
    expect(screen.getByTestId('chat-refusal').textContent).toContain('does not allow');
    expect(goalInput().value).toBe(goal);
    answer = () => reply(503, { error: 'source_unavailable' });
    await click('chat-task-review');
    await click('chat-task-confirm');
    expect(screen.getByTestId('chat-refusal').textContent).toContain('outcome is unknown');
    expect(stateOf()).toBe('proposed');
    expect(posts(api.calls).map((call) => body(call).proposal_turn_no)).toEqual([2, 2]);
  });

  it('reads a proposal started elsewhere and does not name it for a typed task', async () => {
    let started = false;
    const api = await open(({ url, init }) => {
      if (init.method === 'POST') {
        started = true;
        return reply(409, { error: 'proposal_started' });
      }
      return url.endsWith(ID)
        ? reply(200, { ...detail, turns: [proposing(started ? 'task-9' : null)] })
        : undefined;
    });
    await click('chat-proposal-start-2');
    await click('chat-task-confirm');
    expect(screen.getByTestId('chat-refusal').textContent).toContain('already started');
    expect(screen.getByTestId('chat-proposal-2').textContent).toContain('task-9');
    expect(goalInput().value).toBe(goal);
    expect(screen.queryByTestId('chat-task-suggested')).toBeNull();
    expect(screen.queryByTestId('chat-task-confirm')).toBeNull();
    await startTask('Typed.');
    expect(body(posts(api.calls)[1]!)).not.toHaveProperty('proposal_turn_no');
  });

  const served = ({ url }: Call) =>
    url.endsWith(ID) ? reply(200, { ...detail, turns: [proposing()] }) : undefined;
  const edit = (value: string) => fireEvent.change(goalInput(), { target: { value } });
  const suggested = () => screen.queryByTestId('chat-task-suggested');

  it('drops the link when the goal field is emptied', async () => {
    const api = await open((call) =>
      call.init.method === 'POST' ? reply(403, { error: 'provider_policy_denied' }) : served(call),
    );
    await click('chat-proposal-start-2');
    edit('');
    expect(suggested()).toBeNull();
    await startTask('Typed.');
    expect(body(posts(api.calls)[0]!)).not.toHaveProperty('proposal_turn_no');
  });

  it('names the proposal for an edited goal and keeps the edit on another review', async () => {
    const api = await open((call) =>
      call.init.method === 'POST' ? reply(403, { error: 'provider_policy_denied' }) : served(call),
    );
    await click('chat-proposal-start-2');
    edit('Edited.');
    await click('chat-proposal-start-2');
    expect(goalInput().value).toBe('Edited.');
    await click('chat-task-confirm');
    expect(body(posts(api.calls)[0]!)).toMatchObject({ goal: 'Edited.', proposal_turn_no: 2 });
  });

  it('does not overwrite a typed goal with a suggestion', async () => {
    await open(served);
    await click('chat-task-open');
    edit('Mine.');
    await click('chat-proposal-start-2');
    expect(goalInput().value).toBe('Mine.');
    expect(suggested()).toBeNull();
    expect(screen.queryByTestId('chat-task-confirm')).toBeNull();
    expect(screen.getByTestId('chat-refusal').textContent).toContain('your own text');
  });

  it('keeps the form while a start is in flight', async () => {
    await open((call) => (call.init.method === 'POST' ? new Promise(() => {}) : served(call)));
    await click('chat-proposal-start-2');
    await click('chat-task-confirm');
    for (const id of ['chat-task-open', 'chat-proposal-start-2']) {
      expect(screen.getByTestId(id).getAttribute('aria-disabled')).toBe('true');
      await click(id);
    }
    expect(goalInput().value).toBe(goal);
    expect(screen.getByTestId('chat-task-confirm')).toBeTruthy();
  });

  it('drops the link on a conversation switch', async () => {
    const other = `c-${'2'.repeat(32)}`;
    const second = { ...conversation, conversation_id: other, title: 'Second' };
    await open((call) => {
      if (call.url.endsWith('/conversations')) {
        return reply(200, { ...list, conversations: [conversation, second] });
      }
      return call.url.endsWith(other)
        ? reply(200, { ...detail, conversation: second, turns: [] })
        : served(call);
    });
    await click('chat-proposal-start-2');
    fireEvent.change(screen.getByTestId('chat-conversation'), { target: { value: other } });
    await settle();
    expect(goalInput().value).toBe('');
    expect(suggested()).toBeNull();
    expect(screen.queryByTestId('chat-task-confirm')).toBeNull();
  });

  it('keeps the goal when a turn frame says the proposal was started', async () => {
    let push = () => {};
    const later = new Promise<void>((resolve) => {
      push = resolve;
    });
    await open((call) => {
      if (!call.url.includes('/events')) {
        return served(call);
      }
      const frames = stream([frame(1, 2, 'turn', proposing('task-9'))], true);
      const reader = frames.body.getReader();
      return {
        ...frames,
        body: { getReader: () => ({ read: () => later.then(() => reader.read()) }) },
      };
    });
    await click('chat-proposal-start-2');
    edit('Edited.');
    await click('chat-task-review');
    push();
    await settle();
    expect(stateOf()).toBe('started');
    expect(goalInput().value).toBe('Edited.');
    expect(suggested()).toBeNull();
    expect(screen.queryByTestId('chat-task-confirm')).toBeNull();
    expect(screen.getByTestId('chat-refusal').textContent).toContain(
      'already started as task task-9',
    );
  });

  it('does not reopen a started proposal through an older frame', () => {
    const started = [proposing('task-9')];
    expect(mergeLiveChatTurn(started, proposing())).toBe(started);
  });

  it('reports a lost answer for a proposal as unknown and does not resend', async () => {
    const api = await open((call) => {
      if (call.init.method === 'POST') {
        throw new TypeError('offline');
      }
      return served(call);
    });
    await click('chat-proposal-start-2');
    await click('chat-task-confirm');
    expect(screen.getByTestId('chat-refusal').textContent).toContain('not reachable');
    expect(screen.getByTestId('chat-refusal').textContent).toContain('outcome is unknown');
    expect(stateOf()).toBe('proposed');
    expect(goalInput().value).toBe(goal);
    expect(suggested()).not.toBeNull();
    expect(posts(api.calls)).toHaveLength(1);
  });
});
