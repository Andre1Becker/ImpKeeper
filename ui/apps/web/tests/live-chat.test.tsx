import { afterEach, describe, expect, it } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  applyLiveChatEvent,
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
  ...over,
});
const list = {
  contract_version: 21,
  conversations: [conversation],
  models: ['model-a', 'model-b'],
  profile_model: null,
};
const detail = {
  contract_version: 21,
  conversation,
  tasks: [],
  turns: [turn(1, { content: 'hello' })],
  cursor: 'cursor-0',
};

const taskFrame = `event: conversation_task\ndata: ${JSON.stringify({
  contract_version: 21,
  conversation_id: ID,
  task: {
    after_turn_no: 0,
    created_at: 1,
    goal: 'Cite the failing test.',
    task: { task_id: 'task-1' },
    progress: [],
    next_step: null,
    approvals: [],
  },
})}\n\n`;

const frame = (seq: number, turn_no: number, kind: 'turn' | 'delta', data: unknown) =>
  `id: ${seq}\nevent: conversation_event\ndata: ${JSON.stringify({
    contract_version: 21,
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
        ? stream([': ping\n\n', taskFrame, first, second])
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
          contract_version: 21,
          user_turn: turn(2, { role: 'user', content: 'go' }),
          turn: { ...running, role: 'assistant' },
        });
      }
      return init.method === 'POST'
        ? reply(200, { contract_version: 21, turn: turn(3, { status: 'cancelled' }) })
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
          contract_version: 21,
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
          contract_version: 21,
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
