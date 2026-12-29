import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import {
  applyLiveChatEvent,
  cancelLiveChatReply,
  createLiveConversation,
  fetchLiveChatDetail,
  fetchLiveChatList,
  LIVE_CHAT_MESSAGE_MAX_CHARS,
  mergeLiveChatTask,
  mergeLiveChatTurn,
  runLiveChatStream,
  sendLiveChatMessage,
  startLiveChatTask,
} from '../live-chat';
import type {
  LiveChatList,
  LiveChatStreamState,
  LiveChatTask,
  LiveChatTurn,
  LiveConversation,
} from '../live-chat';
import {
  decideLiveApproval,
  isLiveGoal,
  LIVE_CONTRACT_VERSION,
  LIVE_GOAL_MAX_CHARS,
  LIVE_PAYLOAD_INVALID,
} from '../live';
import type { LiveApprovalDecision, LiveApprovalSummary } from '../live';
import { approvalErrorText, LiveApprovalCard, LiveApprovalConfirm } from './LiveApproval';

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
  task_already_exists: 'A task with this id already exists. Nothing new was started.',
  task_limit: 'This conversation holds its limit of 32 tasks. Use a new conversation.',
  proposal_started: 'This suggestion was already started. Nothing new was started.',
  'csrf or origin check failed': 'The service refused the request origin. Connect again.',
  interrupted: 'The reply was interrupted.',
  empty_reply: 'The model returned no text.',
  cancelled: 'Cancelled.',
  network_error: 'The product API is not reachable.',
  payload_invalid: 'Unexpected product API response.',
};
const reasonText = (label: string) => REASONS[label] ?? label;
const UNKNOWN_OUTCOME =
  ' The outcome is unknown: check the history before sending again. Nothing is resent.';
const GOAL_RULE = `Enter a goal of 1-${LIVE_GOAL_MAX_CHARS} characters without control characters.`;
const GOAL_REFUSED = `The goal was refused: it must be 1-${LIVE_GOAL_MAX_CHARS} characters without control characters or configured secrets.`;
const OWN_GOAL_KEPT =
  'The goal field holds your own text, which is kept. Empty it to review this suggestion.';
const SAME_GOAL_RULE =
  ' Nothing is resent; starting the identical goal again in this conversation cannot create a second task, until a reload or project change.';
/** Decision failures after which the decision may have taken effect. */
const UNKNOWN_DECISION = [
  'network_error',
  'source_unavailable',
  LIVE_PAYLOAD_INVALID,
  LIVE_CONTRACT_VERSION,
];

/** A pending record has its own card; the other states are told at the task. */
const DECIDED = {
  approved: 'was approved',
  denied: 'was denied',
  consumed: 'was used',
  expired: 'expired',
  invalidated: 'was invalidated',
} as const;

const TASK_TEXT_MAX_CHARS = 512;
/** Recorded task text, cut to a length the history can hold. */
function bounded(text: string): string {
  const chars = Array.from(text);
  return chars.length > TASK_TEXT_MAX_CHARS
    ? `${chars.slice(0, TASK_TEXT_MAX_CHARS).join('')}… (truncated)`
    : text;
}

const newTaskId = () =>
  `chat-${Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('')}`;

interface TaskDraft {
  goal: string;
  proposal: number | null;
}
const NO_TASK_DRAFT: TaskDraft = { goal: '', proposal: null };

/** `unread`: the history read failed, so what is shown may be missing or old. */
type ChatStreamView = LiveChatStreamState | { phase: 'unread'; label: string };

/** A decision the service confirmed to this view. */
interface TakenDecision {
  approvalId: string;
  taskId: string;
  status: string;
}

interface PendingDecision {
  approvalId: string;
  decision: LiveApprovalDecision;
  scopeHash: string;
}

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
  const [stream, setStream] = useState<ChatStreamView | null>(null);
  const [run, setRun] = useState(0);
  const [draft, setDraft] = useState('');
  const [model, setModel] = useState('');
  const [refusal, setRefusal] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [tasks, setTasks] = useState<LiveChatTask[]>([]);
  const [taskOpen, setTaskOpen] = useState(false);
  // The goal field and, when it was filled from a suggestion, that reply.
  const [{ goal, proposal }, setTaskDraft] = useState<TaskDraft>(NO_TASK_DRAFT);
  const [pendingGoal, setPendingGoal] = useState<string | null>(null);
  const [pending, setPending] = useState<PendingDecision | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [decisions, setDecisions] = useState<TakenDecision[]>([]);
  // One id per conversation and goal until it is known to be started, so that
  // starting again after an unknown outcome cannot create a second task.
  const taskIds = useRef(new Map<string, string>());
  const goalRef = useRef<HTMLInputElement>(null);
  const goalConfirmRef = useRef<HTMLButtonElement>(null);
  const decisionConfirmRef = useRef<HTMLButtonElement>(null);
  const decisionReturn = useRef<{ trigger: HTMLElement; card: HTMLElement | null } | null>(null);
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
    setTasks([]);
    setPendingGoal(null);
    setPending(null);
    setNotice(null);
    setDecisions([]);
    // A suggested goal belongs to its conversation; typed text stays.
    setTaskDraft((current) => (current.proposal === null ? current : NO_TASK_DRAFT));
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
        setStream({ phase: 'unread', label: result.label });
        return;
      }
      setStream(null);
      setTurns(result.value.turns);
      setTasks(result.value.tasks);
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
        onTask: (entry) => {
          if (!signal.aborted) {
            setTasks((current) => mergeLiveChatTask(current, entry));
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

  // A confirmation ends with the approval it names.
  if (
    pending !== null &&
    !busy &&
    !tasks.some((entry) =>
      entry.approvals.some((approval) => approval.approval_id === pending.approvalId),
    )
  ) {
    setPending(null);
  }
  // A suggestion started meanwhile cannot be named again.
  if (
    proposal !== null &&
    !busy &&
    turns.some((turn) => turn.turn_no === proposal && turn.proposal?.task_id)
  ) {
    // The goal stays with the owner; only the link and the confirmation go.
    setTaskDraft({ goal, proposal: null });
    setPendingGoal(null);
    const startedAs = turns.find((turn) => turn.turn_no === proposal)!.proposal!.task_id;
    setRefusal(
      `This suggestion was already started as task ${startedAs}. Your goal is kept and no longer linked to it.`,
    );
  }
  useEffect(() => {
    if (pending !== null) {
      decisionConfirmRef.current?.focus();
      return;
    }
    const back = decisionReturn.current;
    decisionReturn.current = null;
    // A decided approval takes its buttons with it: stay at its task.
    (back?.trigger.isConnected ? back.trigger : back?.card)?.focus();
  }, [pending]);
  useEffect(() => {
    if (taskOpen) {
      goalRef.current?.focus();
    }
  }, [taskOpen]);
  useEffect(() => {
    if (pendingGoal !== null) {
      goalConfirmRef.current?.focus();
    }
  }, [pendingGoal]);

  const stopped = stream?.phase === 'failed' || stream?.phase === 'unread';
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
    setNotice(null);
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
        if (stopped) {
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

  const reviewTask = () => {
    setNotice(null);
    if (!isLiveGoal(goal)) {
      setRefusal(GOAL_RULE);
      return;
    }
    setRefusal(null);
    setPendingGoal(goal);
  };

  // Fills the start form with the suggestion; only its confirmation sends.
  const reviewProposal = (turnNo: number, suggested: string) => {
    if (busyRef.current) {
      return;
    }
    setTaskOpen(true);
    // Reviewing the linked suggestion again keeps the owner's edits.
    if (turnNo === proposal) {
      reviewTask();
      goalConfirmRef.current?.focus();
      return;
    }
    setNotice(null);
    const linked = turns.find((turn) => turn.turn_no === proposal)?.proposal?.goal;
    if (goal.trim() !== '' && goal !== suggested && goal !== linked) {
      setRefusal(OWN_GOAL_KEPT);
      goalRef.current?.focus();
      return;
    }
    setRefusal(null);
    setTaskDraft({ goal: suggested, proposal: turnNo });
    setPendingGoal(suggested);
    // Already open with this goal: the effect would not move the focus.
    goalConfirmRef.current?.focus();
  };

  const startTask = () =>
    write(async () => {
      const id = selected;
      const text = pendingGoal;
      if (id === null || text === null || unloaded) {
        return;
      }
      const key = `${id}\n${text}`;
      const taskId = taskIds.current.get(key) ?? newTaskId();
      taskIds.current.set(key, taskId);
      const from = proposal;
      const result = await startLiveChatTask(request, id, taskId, text, from);
      if (!alive.current) {
        return;
      }
      let entry = result.ok ? result.value.task : undefined;
      let unread = false;
      // Read, never resend: the conversation says whether the task is there.
      let read: LiveChatTurn[] = [];
      if (
        !result.ok &&
        (result.unknown ||
          result.label === 'task_already_exists' ||
          result.label === 'proposal_started')
      ) {
        const fresh = await fetchLiveChatDetail(request, id);
        if (!alive.current) {
          return;
        }
        unread = !fresh.ok;
        read = fresh.ok ? fresh.value.turns : [];
        entry = fresh.ok
          ? fresh.value.tasks.find((other) => other.task.task_id === taskId)
          : undefined;
      }
      if (entry !== undefined) {
        taskIds.current.delete(key);
      }
      if (selectedRef.current !== id) {
        return;
      }
      setPendingGoal(null);
      // The start and the mark are one transaction; a read-back says it itself.
      if (from !== null) {
        setTurns((current) =>
          current.reduce((merged, turn) => {
            if (turn.turn_no !== from) {
              return merged;
            }
            const stored = result.ok
              ? turn.proposal && { ...turn, proposal: { ...turn.proposal, task_id: taskId } }
              : read.find((other) => other.turn_no === from);
            return stored ? mergeLiveChatTurn(merged, stored) : merged;
          }, current),
        );
      }
      if (entry === undefined) {
        if (!result.ok) {
          const missing = unread ? 'the conversation could not be read' : 'the task is not listed';
          setRefusal(
            (result.label === 'invalid_body' ? GOAL_REFUSED : reasonText(result.label)) +
              (result.unknown
                ? ` The outcome is unknown and ${missing}.${SAME_GOAL_RULE}`
                : unread
                  ? ' The conversation could not be read.'
                  : ''),
          );
          if (result.unknown) {
            setRun((value) => value + 1);
          }
        }
        return;
      }
      const started = entry;
      // The stream may have delivered a newer state already.
      setTasks((current) =>
        current.some((other) => other.task.task_id === taskId)
          ? current
          : mergeLiveChatTask(current, started),
      );
      setTaskDraft(NO_TASK_DRAFT);
      setTaskOpen(false);
      setNotice('Task started.');
      atBottom.current = true;
      if (stopped) {
        setStream(null);
        setRun((value) => value + 1);
      }
    });

  const review = (
    approval: LiveApprovalSummary,
    decision: LiveApprovalDecision,
    trigger: HTMLButtonElement,
  ) => {
    if (busyRef.current) {
      return;
    }
    setRefusal(null);
    setNotice(null);
    decisionReturn.current = { trigger, card: trigger.closest<HTMLElement>('.sb-chat-task') };
    setPending({
      approvalId: approval.approval_id,
      decision,
      scopeHash: approval.scope_hash,
    });
  };

  const decide = () =>
    write(async () => {
      const id = selected;
      if (id === null || pending === null) {
        return;
      }
      const { approvalId, decision, scopeHash } = pending;
      const result = await decideLiveApproval({
        apiBase,
        projectId: project,
        approvalId,
        decision,
        expectedScopeHash: scopeHash,
        csrfToken,
        fetchImpl,
      });
      if (!alive.current || selectedRef.current !== id) {
        return;
      }
      setPending(null);
      if (!result.ok) {
        const unknown = UNKNOWN_DECISION.includes(result.label);
        setRefusal(
          approvalErrorText(result.label) +
            (unknown ? ' Whether the decision was recorded is unknown. Nothing is resent.' : ''),
        );
        setRun((value) => value + 1);
        return;
      }
      setTasks((current) =>
        current.map((entry) => ({
          ...entry,
          approvals: entry.approvals.filter((other) => other.approval_id !== approvalId),
        })),
      );
      const { approval_id, task_id, status } = result.value;
      setDecisions((current) => [...current, { approvalId: approval_id, taskId: task_id, status }]);
      setNotice(`Approval ${approval_id} ${status}.`);
    });

  const waiting = tasks.reduce((count, entry) => count + entry.approvals.length, 0);

  const taskCard = (entry: LiveChatTask) => {
    const { task } = entry;
    const goalText = entry.goal === null ? null : bounded(entry.goal);
    const taken = decisions.filter((other) => other.taskId === task.task_id);
    const waitsForApproval =
      task.status === 'waiting_for_approval' ||
      (task.status === 'waiting' && task.wait_reason === 'approval');
    const latest = entry.latest_approval;
    return (
      <article
        key={task.task_id}
        className="sb-chat-task"
        data-testid={`chat-task-${task.task_id}`}
        data-status={task.status}
        aria-label={`Task: ${goalText ?? task.task_id}`}
        tabIndex={-1}
      >
        <span className="sb-chat-who">
          Task <code>{task.task_id}</code>
        </span>
        <div className="sb-chat-text">
          <bdi>{goalText ?? 'No goal recorded.'}</bdi>
        </div>
        <span className="sb-live-task-meta">
          Status {task.status}
          {task.wait_reason === null ? '' : ` (${task.wait_reason})`} · Step {task.step} · Attempt{' '}
          {task.attempt}
        </span>
        <span className="sb-live-task-meta">
          Progress:{' '}
          <bdi>{entry.progress.length === 0 ? 'none yet' : bounded(entry.progress.join('; '))}</bdi>
          {entry.next_step === null ? null : (
            <>
              {' '}
              · Next: <bdi>{bounded(entry.next_step)}</bdi>
            </>
          )}
        </span>
        {taken.map((other) => (
          <span
            key={other.approvalId}
            className="sb-live-task-meta"
            data-testid={`chat-decision-${other.approvalId}`}
          >
            You decided approval <code>{other.approvalId}</code>: <strong>{other.status}</strong>.
          </span>
        ))}
        {latest === null ||
        latest.status === 'pending' ||
        taken.some((other) => other.approvalId === latest.approval_id) ? null : (
          <span className="sb-live-task-meta" data-testid={`chat-latest-approval-${task.task_id}`}>
            Latest approval <code>{latest.approval_id}</code> of this task{' '}
            <strong>{DECIDED[latest.status]}</strong>.
          </span>
        )}
        {waitsForApproval && entry.approvals.length === 0 && latest?.status !== 'denied' ? (
          <span className="sb-live-hint" data-testid={`chat-no-approval-${task.task_id}`}>
            No pending approval is listed for this task. The service does not report why.
          </span>
        ) : null}
        {entry.result === null ? null : (
          <div className="sb-chat-text" data-testid={`chat-result-${task.task_id}`}>
            Confirmed result of the bound report read (not a model answer): test{' '}
            <bdi>{entry.result.test}</bdi> in <bdi>{entry.result.file}</bdi>, line{' '}
            {entry.result.line}
          </div>
        )}
        {entry.approvals.map((approval) => (
          <div key={approval.approval_id} className="sb-live-approval">
            <LiveApprovalCard
              approval={approval}
              testIdPrefix="chat-approval"
              disabled={busy}
              onReview={(trigger, decision) => review(approval, decision, trigger)}
            />
            {pending?.approvalId === approval.approval_id ? (
              <LiveApprovalConfirm
                testIdPrefix="chat-approval"
                pending={pending}
                project={project}
                busy={busy}
                confirmRef={decisionConfirmRef}
                onConfirm={() => {
                  void decide();
                }}
                onClose={() => {
                  if (!busyRef.current) {
                    setPending(null);
                  }
                }}
              />
            ) : null}
          </div>
        ))}
      </article>
    );
  };

  // Each task stands after the turns that existed when it was started.
  const history: ReactNode[] = [];
  let placed = 0;
  const placeTasks = (before: number) => {
    while (placed < tasks.length && tasks[placed]!.after_turn_no < before) {
      history.push(taskCard(tasks[placed++]!));
    }
  };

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

  for (const turn of turns) {
    placeTasks(turn.turn_no);
    history.push(
      <article
        key={turn.turn_no}
        className={`sb-chat-turn sb-chat-turn--${turn.role}`}
        data-testid={`chat-turn-${turn.turn_no}`}
        data-status={turn.status}
      >
        <span className="sb-chat-who">
          {turn.role === 'user' ? 'You' : `Assistant${turn.model ? ` · ${turn.model}` : ''}`}
        </span>
        {turn.content === '' && turn.proposal ? null : (
          <div className="sb-chat-text">{turn.content}</div>
        )}
        {turn.proposal ? (
          <div
            className="sb-chat-proposal"
            data-testid={`chat-proposal-${turn.turn_no}`}
            data-state={turn.proposal.task_id === null ? 'proposed' : 'started'}
          >
            <span className="sb-chat-who">Task suggested by the model</span>
            {/* Model-written: plain text, direction isolated. */}
            <bdi className="sb-chat-text" id={`chat-proposal-goal-${turn.turn_no}`}>
              {turn.proposal.goal}
            </bdi>
            {turn.proposal.task_id === null ? (
              <>
                <span className="sb-live-hint">
                  Not started. Nothing has run; only you can start it.
                </span>
                <div className="sb-live-actions">
                  <button
                    type="button"
                    className="sb-live-button"
                    data-testid={`chat-proposal-start-${turn.turn_no}`}
                    aria-describedby={`chat-proposal-goal-${turn.turn_no}`}
                    aria-disabled={busy || unloaded}
                    onClick={() => reviewProposal(turn.turn_no, turn.proposal!.goal)}
                  >
                    Review and start…
                  </button>
                </div>
              </>
            ) : (
              <span className="sb-live-hint">
                Started as task <code>{turn.proposal.task_id}</code>.
              </span>
            )}
          </div>
        ) : null}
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
      </article>,
    );
  }
  placeTasks(Infinity);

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
        {turns.length === 0 && tasks.length === 0 ? (
          <p className="sb-live-empty">
            {stream?.phase === 'unread'
              ? 'History unavailable.'
              : unloaded
                ? 'Loading history…'
                : 'No messages yet. Write one below.'}
          </p>
        ) : null}
        {history}
      </div>
      <div className="sb-sr-only" role="status">
        {[
          running ? 'Reply running' : turns.length > 0 ? 'No reply running' : '',
          ...tasks.map((entry) => `Task ${entry.task.task_id} ${entry.task.status}`),
        ]
          .filter(Boolean)
          .join('. ')}
      </div>
      {waiting > 0 ? (
        <div className="sb-chat-bar" data-testid="chat-approval-waiting">
          <span className="sb-live-hint" role="status">
            {waiting === 1 ? '1 approval is' : `${waiting} approvals are`} waiting for your
            decision.
          </span>
          <button
            type="button"
            className="sb-live-button"
            onClick={() => {
              logRef.current
                ?.querySelector('.sb-live-approval')
                ?.closest<HTMLElement>('.sb-chat-task')
                ?.focus();
            }}
          >
            Show approval
          </button>
        </div>
      ) : null}
      {stream?.phase === 'reconnecting' ? (
        <p className="sb-live-hint" role="status">
          Reconnecting to the reply stream…
        </p>
      ) : null}
      {stream?.phase === 'failed' || stream?.phase === 'unread' ? (
        <div
          className="sb-live-banner"
          role="alert"
          data-testid={
            stream.phase === 'unread' ? 'chat-history-unavailable' : 'chat-stream-failed'
          }
        >
          <span>
            {stream.phase === 'unread' ? 'History unavailable' : 'Live updates stopped'}:{' '}
            {reasonText(stream.label)}
            {stream.phase === 'unread' && !unloaded ? ' What is shown may be out of date.' : ''}
          </span>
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
      {notice !== null ? (
        <p className="sb-live-status" role="status" data-testid="chat-notice">
          {notice}
        </p>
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
          <button
            type="button"
            className="sb-live-button"
            data-testid="chat-task-open"
            aria-expanded={taskOpen}
            disabled={selected === null}
            aria-disabled={busy}
            onClick={() => {
              if (busyRef.current) {
                return;
              }
              setPendingGoal(null);
              setTaskDraft((current) => (current.proposal === null ? current : NO_TASK_DRAFT));
              setTaskOpen((open) => !open);
            }}
          >
            Start a task…
          </button>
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
      {taskOpen && selected !== null ? (
        <form
          className="sb-chat-composer"
          aria-label="Start a task"
          onSubmit={(event) => {
            event.preventDefault();
            reviewTask();
          }}
        >
          <p className="sb-live-hint" id="chat-task-note" data-testid="chat-task-note">
            A task runs separately from the chat. Today it can do one thing: read the test report
            the service was started with and answer the goal with a citation of it, or fail. It
            cannot choose another file or tool, edit files, run commands or browse. Its answer is
            not shown here.
          </p>
          <input
            type="text"
            aria-label="Task goal"
            aria-describedby="chat-task-note"
            data-testid="chat-task-goal"
            placeholder="Goal of the task"
            maxLength={LIVE_GOAL_MAX_CHARS}
            ref={goalRef}
            value={goal}
            readOnly={busy}
            onChange={(event) => {
              const text = event.target.value;
              // An emptied field is no longer the suggestion.
              setTaskDraft((current) => ({
                goal: text,
                proposal: text.trim() === '' ? null : current.proposal,
              }));
              setPendingGoal(null);
            }}
          />
          {proposal === null ? null : (
            <p className="sb-live-hint" data-testid="chat-task-suggested">
              Goal suggested by the model in this conversation. It has not run; you may change it.
            </p>
          )}
          {pendingGoal === null ? (
            <div className="sb-live-actions">
              <button
                type="submit"
                className="sb-live-button"
                data-testid="chat-task-review"
                aria-disabled={busy || unloaded}
              >
                Review task
              </button>
              <button type="button" className="sb-live-button" onClick={() => setTaskOpen(false)}>
                Close
              </button>
            </div>
          ) : (
            <div className="sb-live-confirm" role="group" aria-label="Confirm task start">
              <p data-testid="chat-task-confirm-text">
                Start a task in project <code>{project}</code> from this conversation with the goal
                “<bdi>{pendingGoal}</bdi>”?
                {proposal === null ? '' : ' This marks the model’s suggestion as started.'} This
                sends one request to the product API.
              </p>
              <div className="sb-live-actions">
                <button
                  type="button"
                  className="sb-live-primary"
                  data-testid="chat-task-confirm"
                  ref={goalConfirmRef}
                  aria-disabled={busy || unloaded}
                  onClick={() => {
                    void startTask();
                  }}
                >
                  Confirm start task
                </button>
                <button
                  type="button"
                  className="sb-live-button"
                  aria-disabled={busy}
                  onClick={() => {
                    if (!busyRef.current) {
                      setPendingGoal(null);
                      goalRef.current?.focus();
                    }
                  }}
                >
                  Close confirmation
                </button>
              </div>
            </div>
          )}
        </form>
      ) : null}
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
