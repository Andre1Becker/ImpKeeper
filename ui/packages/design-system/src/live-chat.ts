/**
 * Conversations of the live view (conversation contracts, product API version
 * 23): strict parsers, requests and the replayable reply stream. No write is
 * ever retried.
 */
import {
  isLiveApprovalToken,
  isLiveCursorToken,
  LIVE_APPROVAL_STATUSES,
  LIVE_PRODUCT_API_CONTRACT_VERSION,
  liveStreamRetryDelayMs,
  parseLiveApprovalSummary,
  parseLiveTaskSummary,
  parseLiveToolReport,
  validateLiveApiBase,
} from './live';
import type {
  LiveApprovalStatus,
  LiveApprovalSummary,
  LiveTaskSummary,
  LiveToolReport,
} from './live';

export const LIVE_CHAT_MESSAGE_MAX_CHARS = 32_000;
/** A turn frame holds a whole reply; anything larger is not this service. */
const LIVE_CHAT_BUFFER_MAX_CHARS = 4_194_304;

const ROLES = ['user', 'assistant'] as const;
const STATUSES = ['streaming', 'complete', 'cancelled', 'failed'] as const;

export interface LiveConversation {
  conversation_id: string;
  project_id: string;
  title: string;
  model: string | null;
  created_at: number;
}

export interface LiveChatTurn {
  turn_no: number;
  role: (typeof ROLES)[number];
  content: string;
  status: (typeof STATUSES)[number];
  reason: string | null;
  model: string | null;
  model_version: string | null;
  input_tokens: number | null;
  output_tokens: number | null;
  created_at: number;
  updated_at: number;
  /** A task this reply proposed; only the owner starts it. */
  proposal: { goal: string; task_id: string | null } | null;
}

export interface LiveChatList {
  conversations: LiveConversation[];
  models: string[];
  profile_model: string | null;
}

/** A task started from the conversation, read from the current records. */
export interface LiveChatTask {
  after_turn_no: number;
  created_at: number;
  goal: string | null;
  task: LiveTaskSummary;
  progress: string[];
  next_step: string | null;
  approvals: LiveApprovalSummary[];
  /** Newest approval record of the task: its stored state, not authority. */
  latest_approval: { approval_id: string; status: LiveApprovalStatus } | null;
  /** Confirmed result of a completed task's report read; not a model answer. */
  result: LiveToolReport | null;
}

export interface LiveChatDetail {
  conversation: LiveConversation;
  tasks: LiveChatTask[];
  turns: LiveChatTurn[];
  cursor: string;
}

export type LiveChatEvent = { seq: number; turn_no: number } & (
  { kind: 'turn'; turn: LiveChatTurn } | { kind: 'delta'; text: string }
);

/** `unknown` marks a write that may have taken effect. */
export type LiveChatResult<T> =
  { ok: true; value: T } | { ok: false; label: string; unknown: boolean };

type Check = (value: unknown) => boolean;
const isString: Check = (value) => typeof value === 'string';
const isInteger: Check = (value) => Number.isSafeInteger(value);
const optional =
  (check: Check): Check =>
  (value) =>
    value === null || check(value);
const oneOf =
  (values: readonly string[]): Check =>
  (value) =>
    typeof value === 'string' && values.includes(value);
const isConversationId: Check = (value) =>
  typeof value === 'string' && /^c-[0-9a-f]{32}$/.test(value);

/** The record when it has exactly these keys and every value passes. */
function exact(value: unknown, fields: Record<string, Check>): Record<string, unknown> | null {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return null;
  }
  const record = value as Record<string, unknown>;
  const keys = Object.keys(fields);
  return Object.keys(record).length === keys.length &&
    keys.every((key) => Object.hasOwn(record, key) && fields[key]!(record[key]))
    ? record
    : null;
}

const listOf =
  (check: Check): Check =>
  (value) =>
    Array.isArray(value) && value.every(check);

const CONVERSATION: Record<keyof LiveConversation, Check> = {
  conversation_id: isConversationId,
  project_id: isString,
  title: isString,
  model: optional(isString),
  created_at: isInteger,
};
const TURN: Record<keyof LiveChatTurn, Check> = {
  turn_no: isInteger,
  role: oneOf(ROLES),
  content: isString,
  status: oneOf(STATUSES),
  reason: optional(isString),
  model: optional(isString),
  model_version: optional(isString),
  input_tokens: optional(isInteger),
  output_tokens: optional(isInteger),
  created_at: isInteger,
  updated_at: isInteger,
  proposal: optional(
    (value) => exact(value, { goal: isString, task_id: optional(isString) }) !== null,
  ),
};
const isTurn: Check = (value) => exact(value, TURN) !== null;
const TASK_ENTRY: Record<keyof LiveChatTask, Check> = {
  after_turn_no: isInteger,
  created_at: isInteger,
  goal: optional(isString),
  task: (value) => parseLiveTaskSummary(value).ok,
  progress: listOf(isString),
  next_step: optional(isString),
  approvals: Array.isArray,
  latest_approval: optional(
    (value) =>
      exact(value, {
        approval_id: isLiveApprovalToken,
        status: oneOf(LIVE_APPROVAL_STATUSES),
      }) !== null,
  ),
  result: optional((value) => parseLiveToolReport(value) !== null),
};
/** A task entry whose approvals are all of this project and this task. */
const taskOf =
  (project: string): Check =>
  (value) => {
    const entry = exact(value, TASK_ENTRY) as unknown as LiveChatTask | null;
    return (
      entry !== null &&
      entry.approvals.every((raw) => {
        const parsed = parseLiveApprovalSummary(raw);
        return (
          parsed.ok &&
          parsed.value.status === 'pending' &&
          parsed.value.project_id === project &&
          parsed.value.task_id === entry.task.task_id
        );
      })
    );
  };
const conversationOf =
  (project: string): Check =>
  (value) =>
    exact(value, CONVERSATION)?.project_id === project;
const version: Check = (value) => value === LIVE_PRODUCT_API_CONTRACT_VERSION;

const invalid = { ok: false, label: 'payload_invalid', unknown: true } as const;

function parse<T>(value: unknown, fields: Record<string, Check>): LiveChatResult<T> {
  const found = exact(value, { contract_version: version, ...fields });
  if (found === null) {
    return invalid;
  }
  const rest = { ...found };
  delete rest.contract_version;
  return { ok: true, value: rest as T };
}

export function parseLiveChatList(value: unknown, project: string): LiveChatResult<LiveChatList> {
  return parse(value, {
    conversations: listOf(conversationOf(project)),
    models: listOf(isString),
    profile_model: optional(isString),
  });
}

export function parseLiveChatDetail(
  value: unknown,
  project: string,
  conversationId: string,
): LiveChatResult<LiveChatDetail> {
  const result = parse<LiveChatDetail>(value, {
    conversation: conversationOf(project),
    tasks: listOf(taskOf(project)),
    turns: listOf(isTurn),
    cursor: (cursor) => typeof cursor === 'string' && isLiveCursorToken(cursor),
  });
  return result.ok && result.value.conversation.conversation_id !== conversationId
    ? invalid
    : result;
}

/**
 * Merges a turn by number. An ended turn never returns to `streaming`, so a
 * late creation frame cannot reopen it.
 */
export function mergeLiveChatTurn(turns: LiveChatTurn[], turn: LiveChatTurn): LiveChatTurn[] {
  const current = turns.find((entry) => entry.turn_no === turn.turn_no);
  if (current === undefined) {
    return [...turns, turn].sort((a, b) => a.turn_no - b.turn_no);
  }
  if (current.status !== 'streaming' && turn.status === 'streaming') {
    return turns;
  }
  // Nor does a started proposal become open again through an older frame.
  if (current.proposal?.task_id && turn.proposal?.task_id === null) {
    return turns;
  }
  return turns.map((entry) => (entry === current ? turn : entry));
}

/** Replaces the entry of the same task, or adds it at its place in the history. */
export function mergeLiveChatTask(tasks: LiveChatTask[], entry: LiveChatTask): LiveChatTask[] {
  return tasks.some((other) => other.task.task_id === entry.task.task_id)
    ? tasks.map((other) => (other.task.task_id === entry.task.task_id ? entry : other))
    : [...tasks, entry].sort((a, b) => a.after_turn_no - b.after_turn_no);
}

/**
 * A turn frame replaces the turn; a delta appends to a streaming turn only (an
 * ended turn already holds its whole text).
 */
export function applyLiveChatEvent(turns: LiveChatTurn[], event: LiveChatEvent): LiveChatTurn[] {
  if (event.kind === 'turn') {
    return mergeLiveChatTurn(turns, event.turn);
  }
  return turns.map((turn) =>
    turn.turn_no === event.turn_no && turn.status === 'streaming'
      ? { ...turn, content: turn.content + event.text }
      : turn,
  );
}

export interface LiveChatRequest {
  apiBase: string;
  projectId: string;
  csrfToken: string;
  fetchImpl?: typeof fetch;
}

function chatPath(projectId: string, rest = ''): string {
  return `/api/v1/projects/${encodeURIComponent(projectId)}/conversations${rest}`;
}

function errorLabel(value: unknown): string {
  const error = (value as { error?: unknown } | null)?.error;
  return typeof error === 'string' ? error : 'payload_invalid';
}

/** One request, never repeated. A body makes it a write. */
async function call<T>(
  input: LiveChatRequest,
  rest: string,
  success: number,
  read: (value: unknown) => LiveChatResult<T>,
  body?: Record<string, string | number>,
): Promise<LiveChatResult<T>> {
  const base = validateLiveApiBase(input.apiBase);
  if (!base.ok) {
    return { ok: false, label: base.label, unknown: false };
  }
  let response: Response;
  let value: unknown;
  try {
    response = await (input.fetchImpl ?? fetch)(`${base.value}${chatPath(input.projectId, rest)}`, {
      method: body === undefined ? 'GET' : 'POST',
      credentials: 'same-origin',
      cache: 'no-store',
      headers: {
        Accept: 'application/json',
        ...(body === undefined
          ? {}
          : { 'Content-Type': 'application/json', 'X-CSRF-Token': input.csrfToken }),
      },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    });
    value = JSON.parse(await response.text());
  } catch {
    return { ok: false, label: 'network_error', unknown: true };
  }
  if (response.status === success) {
    return read(value);
  }
  return {
    ok: false,
    label: errorLabel(value),
    unknown: response.status < 400 || response.status >= 500,
  };
}

export const fetchLiveChatList = (input: LiveChatRequest) =>
  call(input, '', 200, (value) => parseLiveChatList(value, input.projectId));

export const fetchLiveChatDetail = (input: LiveChatRequest, conversationId: string) =>
  call(input, `/${conversationId}`, 200, (value) =>
    parseLiveChatDetail(value, input.projectId, conversationId),
  );

export const createLiveConversation = (input: LiveChatRequest) =>
  call(
    input,
    '',
    201,
    (value) =>
      parse<{ conversation: LiveConversation }>(value, {
        conversation: conversationOf(input.projectId),
      }),
    {},
  );

export const startLiveChatTask = (
  input: LiveChatRequest,
  conversationId: string,
  taskId: string,
  goal: string,
  proposalTurnNo: number | null = null,
) =>
  call(
    input,
    `/${conversationId}/tasks`,
    201,
    (value) => {
      const result = parse<{ task: LiveChatTask }>(value, { task: taskOf(input.projectId) });
      return result.ok && result.value.task.task.task_id !== taskId ? invalid : result;
    },
    {
      task_id: taskId,
      goal,
      ...(proposalTurnNo === null ? {} : { proposal_turn_no: proposalTurnNo }),
    },
  );

export const sendLiveChatMessage = (
  input: LiveChatRequest,
  conversationId: string,
  text: string,
  model: string,
) =>
  call(
    input,
    `/${conversationId}/messages`,
    202,
    (value) =>
      parse<{ user_turn: LiveChatTurn; turn: LiveChatTurn }>(value, {
        user_turn: isTurn,
        turn: isTurn,
      }),
    model === '' ? { text } : { text, model },
  );

export const cancelLiveChatReply = (input: LiveChatRequest, conversationId: string) =>
  call(
    input,
    `/${conversationId}/cancel`,
    200,
    (value) => parse<{ turn: LiveChatTurn }>(value, { turn: isTurn }),
    {},
  );

/** One SSE block; `null` for a comment such as the stream's ping. */
function parseFrame(
  block: string,
  project: string,
  conversationId: string,
): { cursor: string; event: LiveChatEvent } | { task: LiveChatTask } | null | 'invalid' {
  const fields: Record<string, string> = {};
  for (const line of block.split('\n')) {
    if (line.startsWith(':')) {
      continue;
    }
    const match = /^(id|event|data): (.*)$/.exec(line);
    if (match === null || match[1]! in fields) {
      return 'invalid';
    }
    fields[match[1]!] = match[2]!;
  }
  if (Object.keys(fields).length === 0) {
    return null;
  }
  let value: unknown;
  try {
    value = JSON.parse(fields.data ?? '');
  } catch {
    return 'invalid';
  }
  // Task state carries no sequence or cursor.
  if (fields.event === 'conversation_task') {
    const found = exact(value, {
      contract_version: version,
      conversation_id: (id) => id === conversationId,
      task: taskOf(project),
    });
    return found === null ? 'invalid' : { task: found.task as LiveChatTask };
  }
  const frame = exact(value, {
    contract_version: version,
    cursor: (cursor) => typeof cursor === 'string' && isLiveCursorToken(cursor),
    event: (event) => typeof event === 'object',
  });
  const event = exact(frame?.event, {
    seq: isInteger,
    conversation_id: (id) => id === conversationId,
    turn_no: isInteger,
    kind: oneOf(['turn', 'delta']),
    data: (data) => typeof data === 'object',
  });
  if (event === null || fields.event !== 'conversation_event' || fields.id !== String(event.seq)) {
    return 'invalid';
  }
  const seq = event.seq as number;
  const turnNo = event.turn_no as number;
  const cursor = frame!.cursor as string;
  if (event.kind === 'turn') {
    const turn = exact(event.data, TURN);
    return turn === null || turn.turn_no !== turnNo
      ? 'invalid'
      : {
          cursor,
          event: { seq, turn_no: turnNo, kind: 'turn', turn: turn as unknown as LiveChatTurn },
        };
  }
  const delta = exact(event.data, { text: isString });
  return delta === null
    ? 'invalid'
    : { cursor, event: { seq, turn_no: turnNo, kind: 'delta', text: delta.text as string } };
}

export type LiveChatStreamState =
  { phase: 'live' | 'reconnecting' } | { phase: 'failed'; label: string };

export interface LiveChatStreamOptions extends LiveChatRequest {
  conversationId: string;
  cursor: string;
  sleepImpl?: (ms: number, signal: AbortSignal) => Promise<void>;
  retryDelayMs?: (attempt: number) => number;
  signal: AbortSignal;
  onEvent: (event: LiveChatEvent) => void;
  /** Current state of one linked task; it has no sequence and moves no cursor. */
  onTask: (entry: LiveChatTask) => void;
  onState: (state: LiveChatStreamState) => void;
}

const defaultSleep = (ms: number, signal: AbortSignal) =>
  new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, ms);
    signal.addEventListener('abort', () => {
      clearTimeout(timer);
      resolve();
    });
  });

/**
 * Follows one conversation from `cursor` until aborted or refused. Each
 * reconnect sends the last received cursor, and a sequence already applied is
 * skipped, so no text appears twice.
 */
export async function runLiveChatStream(options: LiveChatStreamOptions): Promise<void> {
  const { signal, conversationId } = options;
  const base = validateLiveApiBase(options.apiBase);
  const fail = (label: string) => {
    if (!signal.aborted) {
      options.onState({ phase: 'failed', label });
    }
  };
  if (!base.ok) {
    return fail(base.label);
  }
  let cursor = options.cursor;
  let lastSeq = 0;
  let attempt = 0;
  let silent = 0;
  while (!signal.aborted) {
    let received = false;
    try {
      const response = await (options.fetchImpl ?? fetch)(
        `${base.value}${chatPath(options.projectId, `/${conversationId}/events`)}?cursor=${encodeURIComponent(cursor)}`,
        {
          method: 'GET',
          credentials: 'same-origin',
          cache: 'no-store',
          headers: { Accept: 'text/event-stream', 'X-CSRF-Token': options.csrfToken },
          signal,
        },
      );
      if (!response.ok) {
        return fail(errorLabel(JSON.parse(await response.text())));
      }
      const type = response.headers?.get('content-type') ?? '';
      if (!type.startsWith('text/event-stream') || response.body === null) {
        return fail('payload_invalid');
      }
      if (signal.aborted) {
        return;
      }
      options.onState({ phase: 'live' });
      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let buffer = '';
      for (;;) {
        const { done, value } = await reader.read();
        if (signal.aborted) {
          return;
        }
        if (done) {
          break;
        }
        received = true;
        buffer += decoder.decode(value, { stream: true });
        if (buffer.length > LIVE_CHAT_BUFFER_MAX_CHARS) {
          return fail('payload_invalid');
        }
        const blocks = buffer.split('\n\n');
        buffer = blocks.pop()!;
        for (const block of blocks) {
          const frame = parseFrame(block, options.projectId, conversationId);
          if (frame === 'invalid') {
            return fail('payload_invalid');
          }
          if (frame !== null && 'task' in frame) {
            options.onTask(frame.task);
          } else if (frame !== null && frame.event.seq > lastSeq) {
            lastSeq = frame.event.seq;
            cursor = frame.cursor;
            options.onEvent(frame.event);
          }
        }
      }
    } catch {
      // Broken off: reconnect below.
    }
    if (signal.aborted) {
      return;
    }
    attempt = received ? 1 : attempt + 1;
    silent = received ? 0 : silent + 1;
    options.onState({ phase: 'reconnecting' });
    if (silent >= 8) {
      return fail('network_error');
    }
    await (options.sleepImpl ?? defaultSleep)(
      (options.retryDelayMs ?? liveStreamRetryDelayMs)(attempt),
      signal,
    );
  }
}
