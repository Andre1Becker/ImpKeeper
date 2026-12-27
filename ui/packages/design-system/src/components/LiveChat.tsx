import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import {
  applyLiveChatEvent,
  cancelLiveChatReply,
  createLiveConversation,
  fetchLiveChatDetail,
  fetchLiveChatList,
  LIVE_CHAT_MESSAGE_MAX_CHARS,
  mergeLiveChatTurn,
  runLiveChatStream,
  sendLiveChatMessage,
} from '../live-chat';
import type {
  LiveChatList,
  LiveChatStreamState,
  LiveChatTurn,
  LiveConversation,
} from '../live-chat';

const REASONS: Record<string, string> = {
  unknown_project:
    'The registry holds no project with exactly this id, or the service serves another project.',
  source_unavailable:
    'The service cannot serve conversations: it may be read-only, or its store is unavailable.',
  route_not_allowed: 'This service serves no conversations to this session (read-only).',
  'not found': 'This service serves no conversation route.',
  not_found: 'This conversation was not found.',
  owner_required: 'Conversations need an owner session.',
  invalid_body: 'The message was refused: it is empty, too long or holds control characters.',
  invalid_cursor: 'The stream position was rejected.',
  model_not_available: 'The chosen or preferred model is not served. Pick another model.',
  secret_in_message: 'The message contains a configured secret. Remove it and send again.',
  provider_policy_denied: 'The project policy does not allow this model route.',
  reply_in_progress: 'A reply is already running in this conversation.',
  no_reply_running: 'No reply is running any more.',
  reply_limit: 'Too many replies are running. Wait for one to end.',
  conversation_limit: 'This project reached its limit of 200 conversations.',
  conversation_full: 'This conversation is full. Start a new one.',
  no_eligible_route: 'No eligible model route: it is unavailable, faulted or out of quota.',
  new_work_moved: 'The quota threshold moved new work away from this route.',
  emergency_stop_active: 'The emergency stop is active.',
  consent_required: 'The provider route has no consent yet.',
  interrupted: 'The reply was interrupted.',
  empty_reply: 'The model returned no text.',
  cancelled: 'Cancelled.',
  network_error: 'The product API is not reachable.',
  payload_invalid: 'Unexpected product API response.',
};
const reasonText = (label: string) => REASONS[label] ?? label;
const UNKNOWN_OUTCOME =
  ' The outcome is unknown: check the history before sending again. Nothing is resent.';

export interface LiveChatProps {
  apiBase: string;
  project: string;
  csrfToken: string;
  fetchImpl?: typeof fetch;
  sleepImpl?: (ms: number, signal: AbortSignal) => Promise<void>;
  retryDelayMs?: (attempt: number) => number;
  onServed?: () => void;
}

/**
 * The chat of one session and project. All of its data lives here, so
 * unmounting (session end, project switch) drops it; late answers are ignored.
 */
export function LiveChat({
  apiBase,
  project,
  csrfToken,
  fetchImpl,
  sleepImpl,
  retryDelayMs,
  onServed,
}: LiveChatProps) {
  const request = useMemo(
    () => ({ apiBase, projectId: project, csrfToken, fetchImpl }),
    [apiBase, project, csrfToken, fetchImpl],
  );
  const [list, setList] = useState<LiveChatList | null>(null);
  const [unavailable, setUnavailable] = useState<string | null>(null);
  const [listRun, setListRun] = useState(0);
  const [selected, setSelected] = useState<string | null>(null);
  const [turns, setTurns] = useState<LiveChatTurn[]>([]);
  const [loaded, setLoaded] = useState<string | null>(null);
  const [stream, setStream] = useState<LiveChatStreamState | null>(null);
  const [run, setRun] = useState(0);
  const [draft, setDraft] = useState('');
  const [model, setModel] = useState('');
  const [refusal, setRefusal] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const alive = useRef(true);
  const selectedRef = useRef<string | null>(null);
  const logRef = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  const servedRef = useRef(onServed);

  useEffect(() => {
    servedRef.current = onServed;
  });
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const select = useCallback((id: string | null) => {
    selectedRef.current = id;
    atBottom.current = true;
    setSelected(id);
    setTurns([]);
    setLoaded(null);
    setStream(null);
    setRefusal(null);
  }, []);

  useEffect(() => {
    let active = true;
    void fetchLiveChatList(request).then((result) => {
      if (!active) {
        return;
      }
      if (!result.ok) {
        setUnavailable(result.label);
        return;
      }
      setUnavailable(null);
      setList(result.value);
      select(result.value.conversations[0]?.conversation_id ?? null);
      servedRef.current?.();
    });
    return () => {
      active = false;
    };
  }, [request, listRun, select]);

  // Reads the stored history, then follows the stream from its cursor.
  useEffect(() => {
    if (selected === null) {
      return;
    }
    const controller = new AbortController();
    const { signal } = controller;
    void (async () => {
      const result = await fetchLiveChatDetail(request, selected);
      if (signal.aborted) {
        return;
      }
      if (!result.ok) {
        setStream({ phase: 'failed', label: result.label });
        return;
      }
      setTurns(result.value.turns);
      setLoaded(selected);
      await runLiveChatStream({
        ...request,
        conversationId: selected,
        cursor: result.value.cursor,
        sleepImpl,
        retryDelayMs,
        signal,
        onEvent: (event) => {
          if (!signal.aborted) {
            setTurns((current) => applyLiveChatEvent(current, event));
          }
        },
        onState: (next) => {
          if (!signal.aborted) {
            setStream(next);
          }
        },
      });
    })();
    return () => controller.abort();
  }, [request, selected, run, sleepImpl, retryDelayMs]);

  // Follows the bottom only while the reader is there. Every render: status
  // lines change the height of the history as much as new text does.
  useLayoutEffect(() => {
    const log = logRef.current;
    if (log !== null && atBottom.current) {
      log.scrollTop = log.scrollHeight;
    }
  });

  const running = turns.some((turn) => turn.status === 'streaming');
  const conversation = list?.conversations.find((entry) => entry.conversation_id === selected);
  const unloaded = selected !== null && loaded !== selected;
  const defaultModel = conversation?.model ?? list?.profile_model ?? list?.models[0] ?? '';

  /** One write at a time. */
  const write = async (work: () => Promise<void>) => {
    if (busyRef.current) {
      return;
    }
    busyRef.current = true;
    setBusy(true);
    setRefusal(null);
    await work();
    busyRef.current = false;
    if (alive.current) {
      setBusy(false);
    }
  };

  const refuse = (label: string, unknown: boolean) =>
    setRefusal(reasonText(label) + (unknown ? UNKNOWN_OUTCOME : ''));

  const create = async (): Promise<string | null> => {
    const result = await createLiveConversation(request);
    if (!alive.current) {
      return null;
    }
    if (!result.ok) {
      refuse(result.label, result.unknown);
      if (result.unknown) {
        const fresh = await fetchLiveChatList(request);
        if (alive.current && fresh.ok) {
          setList(fresh.value);
        }
      }
      return null;
    }
    const created: LiveConversation = result.value.conversation;
    setList(
      (current) => current && { ...current, conversations: [created, ...current.conversations] },
    );
    select(created.conversation_id);
    return created.conversation_id;
  };

  const send = () =>
    write(async () => {
      const text = draft;
      if (text.trim() === '' || running || unloaded) {
        return;
      }
      if (Array.from(text).length > LIVE_CHAT_MESSAGE_MAX_CHARS) {
        refuse('invalid_body', false);
        return;
      }
      const chosen = model;
      const id = selected ?? (await create());
      // Never send for a session that ended or a conversation left meanwhile.
      if (id === null || !alive.current || selectedRef.current !== id) {
        return;
      }
      const result = await sendLiveChatMessage(request, id, text, chosen);
      if (!alive.current) {
        return;
      }
      const here = selectedRef.current === id;
      if (!result.ok) {
        if (here) {
          refuse(result.label, result.unknown);
          // Read again what the service holds; this repeats no write.
          if (result.unknown || result.label === 'reply_in_progress') {
            setRun((value) => value + 1);
          }
        }
        return;
      }
      setDraft('');
      if (chosen !== '') {
        setList(
          (current) =>
            current && {
              ...current,
              conversations: current.conversations.map((entry) =>
                entry.conversation_id === id ? { ...entry, model: chosen } : entry,
              ),
            },
        );
      }
      if (here) {
        setModel('');
        if (stream?.phase === 'failed') {
          setStream(null);
          setRun((value) => value + 1);
        }
        // The stream may have delivered these already, with more text.
        setTurns((current) =>
          [result.value.user_turn, result.value.turn].reduce(
            (merged, turn) =>
              merged.some((entry) => entry.turn_no === turn.turn_no)
                ? merged
                : mergeLiveChatTurn(merged, turn),
            current,
          ),
        );
      }
    });

  const cancel = () =>
    write(async () => {
      const id = selected;
      if (id === null) {
        return;
      }
      const result = await cancelLiveChatReply(request, id);
      if (!alive.current || selectedRef.current !== id) {
        return;
      }
      if (!result.ok) {
        setRefusal(
          reasonText(result.label) +
            (result.unknown
              ? ' Whether the reply was cancelled is unknown; reading it again.'
              : ''),
        );
        setRun((value) => value + 1);
        return;
      }
      setTurns((current) => mergeLiveChatTurn(current, result.value.turn));
    });

  if (unavailable !== null) {
    return (
      <section className="sb-live-card" aria-label="Chat">
        <h2>Chat unavailable</h2>
        <p className="sb-live-hint" data-testid="chat-unavailable">
          {reasonText(unavailable)}
        </p>
        <div className="sb-live-actions">
          <button
            type="button"
            className="sb-live-button"
            onClick={() => setListRun((value) => value + 1)}
          >
            Check again
          </button>
        </div>
      </section>
    );
  }
  if (list === null) {
    return (
      <p className="sb-live-empty" role="status">
        Loading conversations…
      </p>
    );
  }

  return (
    <section className="sb-chat" aria-label="Chat">
      <div className="sb-chat-bar">
        <select
          aria-label="Conversation"
          data-testid="chat-conversation"
          value={selected ?? ''}
          disabled={busy}
          onChange={(event) => {
            setModel('');
            select(event.target.value);
          }}
        >
          {list.conversations.length === 0 ? <option value="">No conversations</option> : null}
          {list.conversations.map((entry) => (
            <option key={entry.conversation_id} value={entry.conversation_id}>
              {entry.title} · {new Date(entry.created_at * 1000).toLocaleString()}
            </option>
          ))}
        </select>
        <button
          type="button"
          className="sb-live-button"
          data-testid="chat-new"
          disabled={busy}
          onClick={() => {
            void write(async () => {
              await create();
            });
          }}
        >
          New conversation
        </button>
      </div>
      <div
        className="sb-chat-log"
        data-testid="chat-log"
        role="log"
        aria-live="off"
        aria-label="Conversation history"
        tabIndex={0}
        ref={logRef}
        onScroll={(event) => {
          const log = event.currentTarget;
          atBottom.current = log.scrollHeight - log.scrollTop - log.clientHeight < 24;
        }}
      >
        {turns.length === 0 ? (
          <p className="sb-live-empty">
            {!unloaded
              ? 'No messages yet. Write one below.'
              : stream?.phase === 'failed'
                ? 'History not loaded.'
                : 'Loading history…'}
          </p>
        ) : null}
        {turns.map((turn) => (
          <article
            key={turn.turn_no}
            className={`sb-chat-turn sb-chat-turn--${turn.role}`}
            data-testid={`chat-turn-${turn.turn_no}`}
            data-status={turn.status}
          >
            <span className="sb-chat-who">
              {turn.role === 'user' ? 'You' : `Assistant${turn.model ? ` · ${turn.model}` : ''}`}
            </span>
            <div className="sb-chat-text">{turn.content}</div>
            {turn.status === 'complete' ? null : (
              <span className="sb-chat-who">
                {turn.status === 'streaming'
                  ? 'Replying…'
                  : turn.status === 'cancelled'
                    ? turn.reason === null || turn.reason === 'cancelled'
                      ? 'Cancelled'
                      : `Cancelled: ${reasonText(turn.reason)}`
                    : `Failed: ${reasonText(turn.reason ?? 'interrupted')}`}
              </span>
            )}
          </article>
        ))}
      </div>
      <div className="sb-sr-only" role="status">
        {running ? 'Reply running' : turns.length > 0 ? 'No reply running' : ''}
      </div>
      {stream?.phase === 'reconnecting' ? (
        <p className="sb-live-hint" role="status">
          Reconnecting to the reply stream…
        </p>
      ) : null}
      {stream?.phase === 'failed' ? (
        <div className="sb-live-banner" role="alert" data-testid="chat-stream-failed">
          <span>Live updates stopped: {reasonText(stream.label)}</span>
          <button
            type="button"
            className="sb-live-button"
            onClick={() => {
              setStream(null);
              setRun((value) => value + 1);
            }}
          >
            Reload conversation
          </button>
        </div>
      ) : null}
      {refusal !== null ? (
        <div className="sb-live-banner" role="alert" data-testid="chat-refusal">
          <span className="ph ph-warning-circle" aria-hidden="true" />
          <span>{refusal}</span>
        </div>
      ) : null}
      <form
        className="sb-chat-composer"
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <textarea
          aria-label="Message"
          data-testid="chat-input"
          placeholder="Message (Enter sends, Shift+Enter for a new line)"
          rows={3}
          maxLength={LIVE_CHAT_MESSAGE_MAX_CHARS}
          value={draft}
          readOnly={busy}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              void send();
            }
          }}
        />
        <div className="sb-chat-bar">
          <select
            aria-label="Model"
            data-testid="chat-model"
            value={model}
            onChange={(event) => setModel(event.target.value)}
          >
            <option value="">{defaultModel ? `Default (${defaultModel})` : 'Default'}</option>
            {list.models.map((id) => (
              <option key={id} value={id}>
                {id}
              </option>
            ))}
          </select>
          {running ? (
            <button
              key="cancel"
              type="button"
              className="sb-live-button"
              data-testid="chat-cancel"
              aria-disabled={busy}
              onClick={() => {
                void cancel();
              }}
            >
              Cancel reply
            </button>
          ) : (
            <button
              key="send"
              type="submit"
              className="sb-live-primary"
              data-testid="chat-send"
              aria-disabled={busy || unloaded || draft.trim() === ''}
            >
              Send
            </button>
          )}
        </div>
      </form>
    </section>
  );
}

/**
 * The centre pane: chat first once the service serves conversations, the task
 * view first otherwise. Both stay mounted.
 */
export function LiveChatCentre({
  children,
  taskPick,
  ...chat
}: Omit<LiveChatProps, 'onServed'> & { children: ReactNode; taskPick: number }) {
  const [served, setServed] = useState(false);
  const [choice, setChoice] = useState<'chat' | 'tasks' | null>(null);
  // Picking a task elsewhere must show it, not leave it behind the chat.
  const [seenPick, setSeenPick] = useState(taskPick);
  if (seenPick !== taskPick) {
    setSeenPick(taskPick);
    setChoice('tasks');
  }
  const view = choice ?? (served ? 'chat' : 'tasks');
  const tab = (id: 'chat' | 'tasks', label: string) => (
    <button
      key={id}
      type="button"
      className="sb-live-button"
      data-testid={`chat-view-${id}`}
      aria-pressed={view === id}
      onClick={() => setChoice(id)}
    >
      {label}
    </button>
  );
  const chatTab = tab('chat', 'Chat');
  const tasksTab = tab('tasks', 'Tasks');
  return (
    <>
      <div className="sb-chat-tabs" role="group" aria-label="Centre view">
        {served ? chatTab : tasksTab}
        {served ? tasksTab : chatTab}
      </div>
      <div className="sb-chat-view" hidden={view !== 'chat'}>
        <LiveChat {...chat} onServed={() => setServed(true)} />
      </div>
      <div className="sb-chat-tasks" hidden={view !== 'tasks'} onFocus={() => setChoice('tasks')}>
        {children}
      </div>
    </>
  );
}
