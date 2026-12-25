/**
 * Pure deterministic WP17 activity-office projection over recorded fixture
 * facts.
 *
 * Mirrors `synapbench-core::activity_achievements::project_office`
 * (docs/contracts/activity-achievements-contracts.md v1): four permanent desks,
 * two shared seats, stable seats through retries/steering/handovers, an
 * off-screen waiting count, fixed worker states and speech-bubble verbs,
 * laptop and deterministic drink cycle, completed-task whiteboard,
 * verified-receipt deliveries capped at 8 and constant ambient flags. The
 * model reads no wall clock, random source, file, network or authority, never
 * copies payload free text or hidden reasoning into its output, and validates
 * its recorded input fail-closed.
 */

import {
  EVENT_SCHEMA_VERSION,
  TASK_STATUSES,
  type EventEnvelope,
  type EventType,
  type ParseResult,
  type TaskStatus,
} from './events';

export const OFFICE_PAYLOAD_INVALID = 'interface_office_payload';
export const OFFICE_PROJECTION_CONTRACT_VERSION = 1;
export const OFFICE_PERMANENT_DESKS = 4;
export const OFFICE_SHARED_SEATS = 2;
export const OFFICE_MAX_DELIVERIES = 8;
export const OFFICE_MAX_RECEIPTS = 16;
export const OFFICE_TOKEN_MAX = 64;

/** Fixed labels shared by the Office view and the shared inspector. */
export const OFFICE_ROLE_LABELS: Record<OfficeWorkerRole, string> = {
  lead: 'Lead',
  subagent: 'Subagent',
};

export const OFFICE_WORKER_STATE_LABELS: Record<OfficeWorkerState, string> = {
  working: 'Working',
  waiting: 'Waiting',
  blocked: 'Blocked',
  reconciling: 'Reconciling',
};

export const OFFICE_WORKER_STATE_ICONS: Record<OfficeWorkerState, string> = {
  working: 'ph-play',
  waiting: 'ph-hourglass',
  blocked: 'ph-warning-circle',
  reconciling: 'ph-arrows-clockwise',
};

export const OFFICE_DRINK_LABELS: Record<OfficeDrink, string> = {
  coffee: 'Coffee',
  tea: 'Tea',
  water: 'Water',
  energy: 'Energy',
};

/**
 * Explicit absent state for the inspector tool row: the accepted WP17
 * projection contract v1 carries no tool name, so the view never invents one.
 */
export const OFFICE_TOOL_NOT_RECORDED = 'Not recorded';

export const OFFICE_MOTION_STATES = ['running', 'paused'] as const;
export type OfficeMotionState = (typeof OFFICE_MOTION_STATES)[number];

export const OFFICE_SLOT_STATES = [
  'started',
  'verified',
  'required_failed',
  'optional_failed',
] as const;
export type OfficeSlotState = (typeof OFFICE_SLOT_STATES)[number];

export const OFFICE_WORKER_STATES = ['working', 'waiting', 'blocked', 'reconciling'] as const;
export type OfficeWorkerState = (typeof OFFICE_WORKER_STATES)[number];

export const OFFICE_DRINKS = ['coffee', 'tea', 'water', 'energy'] as const;
export type OfficeDrink = (typeof OFFICE_DRINKS)[number];

export const OFFICE_WORKER_ROLES = ['lead', 'subagent'] as const;
export type OfficeWorkerRole = (typeof OFFICE_WORKER_ROLES)[number];

export const OFFICE_SEAT_POOLS = ['permanent', 'shared'] as const;
export type OfficeSeatPool = (typeof OFFICE_SEAT_POOLS)[number];

/** Closed speech-bubble vocabulary of the WP17 contract. */
export const OFFICE_BUBBLE_VERBS = [
  'starting',
  'working',
  'planning',
  'verifying',
  'retrying',
  'waiting',
  'saving',
  'calling',
  'recording',
  'checking',
  'confirming',
  'adjusting',
  'handing over',
  'packing',
  'preparing',
  'blocked',
  'paused',
  'stopped',
] as const;
export type OfficeBubbleVerb = (typeof OFFICE_BUBBLE_VERBS)[number];

export interface OfficeTaskFact {
  task_id: string;
  status: string;
}

export interface OfficeSlotFact {
  task_id: string;
  slot: string;
  state: OfficeSlotState;
  started_at: number;
  finished_at: number | null;
  receipts: number;
}

export interface OfficeProjectionInput {
  project_id: string;
  events: EventEnvelope[];
  tasks: OfficeTaskFact[];
  slots: OfficeSlotFact[];
}

export interface OfficeSeat {
  pool: OfficeSeatPool;
  index: number;
}

export interface OfficeWorker {
  worker_id: string;
  role: OfficeWorkerRole;
  task_id: string;
  slot: string | null;
  seat: OfficeSeat;
  state: OfficeWorkerState;
  speech_bubble: string;
  laptop: boolean;
  drink: OfficeDrink;
}

export interface OfficeDesk {
  index: number;
  occupant: OfficeWorker | null;
}

export interface OfficeSharedDesk {
  seats: OfficeDesk[];
}

export interface OfficeFloor {
  project_id: string;
}

export interface OfficeWhiteboard {
  completed_task_ids: string[];
}

export interface OfficeDelivery {
  task_id: string;
  slot: string;
  from_desk: string;
  to_desk: string;
  receipts: number;
}

export interface OfficeAmbient {
  plant_motion: boolean;
  window_motion: boolean;
}

export interface OfficeProjection {
  floor: OfficeFloor;
  desks: OfficeDesk[];
  shared_desk: OfficeSharedDesk;
  waiting_count: number;
  workers: OfficeWorker[];
  whiteboard: OfficeWhiteboard;
  deliveries: OfficeDelivery[];
  ambient: OfficeAmbient;
}

/** Bounded token: 1..=64 characters from `[A-Za-z0-9_.:-]`. */
export function isOfficeToken(value: unknown): value is string {
  if (typeof value !== 'string' || value.length === 0 || value.length > OFFICE_TOKEN_MAX) {
    return false;
  }
  for (const character of value) {
    const code = character.codePointAt(0) ?? 0;
    const alphanumeric =
      (code >= 0x30 && code <= 0x39) ||
      (code >= 0x41 && code <= 0x5a) ||
      (code >= 0x61 && code <= 0x7a);
    if (!alphanumeric && code !== 0x5f && code !== 0x2d && code !== 0x2e && code !== 0x3a) {
      return false;
    }
  }
  return true;
}

function isSafeInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value);
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** Exact own-key-set check mirroring the Rust `deny_unknown_fields` input structs. */
function hasExactKeys(value: unknown, keys: readonly string[]): value is Record<string, unknown> {
  if (!isPlainRecord(value)) {
    return false;
  }
  const own = Object.keys(value);
  return (
    own.length === keys.length &&
    keys.every((key) => Object.prototype.hasOwnProperty.call(value, key))
  );
}

const OFFICE_INPUT_KEYS = ['project_id', 'events', 'tasks', 'slots'] as const;
const OFFICE_TASK_FACT_KEYS = ['task_id', 'status'] as const;
const OFFICE_SLOT_FACT_KEYS = [
  'task_id',
  'slot',
  'state',
  'started_at',
  'finished_at',
  'receipts',
] as const;
const OFFICE_EVENT_KEYS = [
  'seq',
  'project_id',
  'task_id',
  'type',
  'payload',
  'state_version',
  'created_at',
  'schema_version',
] as const;

function isTerminalStatus(status: TaskStatus): boolean {
  return status === 'completed' || status === 'failed' || status === 'cancelled';
}

const WORKER_STATE_BY_STATUS: Record<TaskStatus, OfficeWorkerState | null> = {
  draft: 'waiting',
  queued: 'waiting',
  planning: 'working',
  running: 'working',
  waiting: 'waiting',
  waiting_for_approval: 'waiting',
  waiting_for_quota: 'waiting',
  retrying: 'working',
  verifying: 'working',
  paused: 'blocked',
  reconciling: 'reconciling',
  stopped: 'blocked',
  completed: null,
  failed: null,
  cancelled: null,
  blocked: 'blocked',
};

const BUBBLE_BY_STATUS: Record<TaskStatus, string | null> = {
  draft: 'waiting',
  queued: 'waiting',
  planning: 'working',
  running: 'working',
  waiting: 'waiting',
  waiting_for_approval: 'waiting',
  waiting_for_quota: 'waiting',
  retrying: 'retrying',
  verifying: 'verifying',
  paused: 'paused',
  reconciling: 'checking',
  stopped: 'stopped',
  completed: null,
  failed: null,
  cancelled: null,
  blocked: 'blocked',
};

/** Bubble verbs for non-status events; `null` means informational only. */
const BUBBLE_BY_EVENT: Partial<Record<EventType, string | null>> = {
  task_created: 'starting',
  task_steered: 'adjusting',
  task_handover_recorded: 'handing over',
  checkpoint_saved: 'saving',
  effect_prepared: 'preparing',
  effect_dispatched: 'calling',
  effect_confirmed: 'recording',
  effect_rejected: 'checking',
  effect_uncertain: 'checking',
  effect_reconciled: 'confirming',
  effect_compensated: 'adjusting',
  context_rotated: 'packing',
  eta_updated: null,
  failover_decision_recorded: null,
  route_selection_explained: null,
  cost_evidence_recorded: null,
  task_strategy_changed: null,
  task_goal_recorded: null,
  resource_lease_changed: null,
  impact_budget_changed: null,
};

const APP_SCOPED_EVENT_TYPES: readonly EventType[] = [
  'owner_interaction_recorded',
  'restart_recovery_recorded',
  'achievement_unlocked',
];

interface Assignment {
  start: number;
  end: number | null;
}

interface SeatResult {
  seats: (number | null)[];
  admissionOrdinals: number[];
  waitingActive: number;
}

/**
 * Deterministic seat admission mirroring the Rust projector: end events
 * (`kind 0`) sort before start events (`kind 1`) at equal timestamps, a
 * zero-length assignment never occupies a seat or advances the admission
 * ordinal, and a freed seat goes to the first waiting assignment.
 */
function assignSeats(assignments: readonly Assignment[], capacity: number): SeatResult {
  const events: { time: number; kind: 0 | 1; index: number }[] = [];
  assignments.forEach((assignment, index) => {
    events.push({ time: assignment.start, kind: 1, index });
    if (assignment.end !== null) {
      events.push({ time: assignment.end, kind: 0, index });
    }
  });
  events.sort((left, right) => {
    if (left.time !== right.time) {
      return left.time - right.time;
    }
    if (left.kind !== right.kind) {
      return left.kind - right.kind;
    }
    return left.index - right.index;
  });
  const seats: (number | null)[] = Array.from({ length: capacity }, () => null);
  const seatOf: (number | null)[] = Array.from({ length: assignments.length }, () => null);
  const ordinals: number[] = Array.from({ length: assignments.length }, () => 0);
  const seatAdmits: number[] = Array.from({ length: capacity }, () => 0);
  let waiting: number[] = [];
  const ended: boolean[] = Array.from({ length: assignments.length }, () => false);

  const admit = () => {
    for (;;) {
      const freeSeat = seats.findIndex((seat) => seat === null);
      if (freeSeat < 0 || waiting.length === 0) {
        break;
      }
      const waitingIndex = waiting.shift() as number;
      seats[freeSeat] = waitingIndex;
      seatOf[waitingIndex] = freeSeat;
      ordinals[waitingIndex] = seatAdmits[freeSeat] ?? 0;
      seatAdmits[freeSeat] = (seatAdmits[freeSeat] ?? 0) + 1;
    }
  };

  for (const event of events) {
    if (event.kind === 0) {
      ended[event.index] = true;
      const seat = seatOf[event.index] ?? null;
      if (seat !== null) {
        seats[seat] = null;
      }
      waiting = waiting.filter((item) => item !== event.index);
      admit();
    } else {
      if (ended[event.index]) {
        continue;
      }
      waiting.push(event.index);
      admit();
    }
  }
  let waitingActive = 0;
  for (let index = 0; index < assignments.length; index += 1) {
    if (!ended[index] && seatOf[index] === null) {
      waitingActive += 1;
    }
  }
  return { seats: seatOf, admissionOrdinals: ordinals, waitingActive };
}

function compareText(left: string, right: string): number {
  if (left === right) {
    return 0;
  }
  return left < right ? -1 : 1;
}

/** Parses a `task_status_changed` payload `to` field, fail-closed. */
function parseStatusEvent(event: EventEnvelope): TaskStatus | null {
  const to = event.payload?.to;
  if (typeof to !== 'string' || !(TASK_STATUSES as readonly string[]).includes(to)) {
    return null;
  }
  return to as TaskStatus;
}

/** Returns `undefined` for a malformed event, `null` for informational ones. */
function bubbleVerb(event: EventEnvelope): string | null | undefined {
  if ((APP_SCOPED_EVENT_TYPES as readonly string[]).includes(event.type)) {
    return undefined;
  }
  if (event.type === 'task_status_changed') {
    const status = parseStatusEvent(event);
    if (status === null) {
      return undefined;
    }
    return BUBBLE_BY_STATUS[status];
  }
  if (Object.prototype.hasOwnProperty.call(BUBBLE_BY_EVENT, event.type)) {
    return BUBBLE_BY_EVENT[event.type] ?? null;
  }
  return undefined;
}

/**
 * Pure deterministic office projection over one project's recorded facts.
 * Returns the fixed `interface_office_payload` label on any malformed fact.
 */
export function projectOffice(input: OfficeProjectionInput): ParseResult<OfficeProjection> {
  const fail = (): ParseResult<OfficeProjection> => ({
    ok: false,
    label: OFFICE_PAYLOAD_INVALID,
  });
  if (
    !hasExactKeys(input, OFFICE_INPUT_KEYS) ||
    !Array.isArray(input.events) ||
    !Array.isArray(input.tasks) ||
    !Array.isArray(input.slots) ||
    !isOfficeToken(input.project_id)
  ) {
    return fail();
  }
  const tasks = new Map<string, TaskStatus>();
  for (const task of input.tasks) {
    if (
      !hasExactKeys(task, OFFICE_TASK_FACT_KEYS) ||
      !isOfficeToken(task.task_id) ||
      typeof task.status !== 'string' ||
      !(TASK_STATUSES as readonly string[]).includes(task.status) ||
      tasks.has(task.task_id)
    ) {
      return fail();
    }
    tasks.set(task.task_id, task.status as TaskStatus);
  }

  let previousSeq = Number.NEGATIVE_INFINITY;
  const bubble = new Map<string, string>();
  const lastStatus = new Map<string, TaskStatus>();
  const taskStart = new Map<string, { time: number; seq: number }>();
  const taskEnd = new Map<string, { time: number; seq: number }>();
  const completedOrder: string[] = [];
  const completedSeen = new Set<string>();

  for (const event of input.events) {
    if (
      !hasExactKeys(event, OFFICE_EVENT_KEYS) ||
      !isPlainRecord(event.payload) ||
      event.project_id !== input.project_id ||
      event.schema_version !== EVENT_SCHEMA_VERSION ||
      !isSafeInteger(event.seq) ||
      event.seq < 1 ||
      event.seq <= previousSeq ||
      !isSafeInteger(event.state_version) ||
      event.state_version < 1 ||
      !isSafeInteger(event.created_at) ||
      event.created_at < 0 ||
      !isOfficeToken(event.task_id) ||
      !tasks.has(event.task_id)
    ) {
      return fail();
    }
    previousSeq = event.seq;
    const verb = bubbleVerb(event);
    if (verb === undefined) {
      return fail();
    }
    if (verb !== null) {
      bubble.set(event.task_id, verb);
    }
    if (event.type === 'task_created') {
      if (!taskStart.has(event.task_id)) {
        taskStart.set(event.task_id, { time: event.created_at, seq: event.seq });
      }
      lastStatus.set(event.task_id, 'queued');
    } else if (event.type === 'task_status_changed') {
      const status = parseStatusEvent(event) as TaskStatus;
      lastStatus.set(event.task_id, status);
      if (isTerminalStatus(status)) {
        if (!taskEnd.has(event.task_id)) {
          taskEnd.set(event.task_id, { time: event.created_at, seq: event.seq });
        }
      }
      if (status === 'completed' && !completedSeen.has(event.task_id)) {
        completedSeen.add(event.task_id);
        completedOrder.push(event.task_id);
      }
    }
  }

  for (const [taskId, status] of tasks) {
    const start = taskStart.get(taskId);
    const recorded = lastStatus.get(taskId);
    if (!start || recorded === undefined || recorded !== status) {
      return fail();
    }
    const end = taskEnd.get(taskId);
    if (end && end.time < start.time) {
      return fail();
    }
  }

  // Validate every slot fact before sorting so a malformed element always
  // returns the fixed label instead of reaching the sort comparator.
  const validatedSlots: OfficeSlotFact[] = [];
  const slotSeen = new Set<string>();
  for (const slot of input.slots) {
    if (
      !hasExactKeys(slot, OFFICE_SLOT_FACT_KEYS) ||
      !isOfficeToken(slot.task_id) ||
      !isOfficeToken(slot.slot) ||
      !tasks.has(slot.task_id) ||
      !(OFFICE_SLOT_STATES as readonly string[]).includes(slot.state) ||
      !isSafeInteger(slot.started_at) ||
      slot.started_at < 0 ||
      !isSafeInteger(slot.receipts) ||
      slot.receipts < 0 ||
      slot.receipts > OFFICE_MAX_RECEIPTS
    ) {
      return fail();
    }
    const key = `${slot.task_id}\u0000${slot.slot}`;
    if (slotSeen.has(key)) {
      return fail();
    }
    slotSeen.add(key);
    if (slot.state === 'started') {
      if (slot.finished_at !== null) {
        return fail();
      }
    } else if (!isSafeInteger(slot.finished_at) || slot.finished_at < slot.started_at) {
      return fail();
    }
    validatedSlots.push(slot);
  }
  const slotFacts = validatedSlots.sort((left, right) => {
    if (left.started_at !== right.started_at) {
      return left.started_at - right.started_at;
    }
    return compareText(left.task_id, right.task_id) || compareText(left.slot, right.slot);
  });

  interface LeadEntry {
    task_id: string;
    start: number;
    start_seq: number;
    end: number | null;
  }
  const leadEntries: LeadEntry[] = [];
  for (const task of input.tasks) {
    const start = taskStart.get(task.task_id);
    if (!start) {
      return fail();
    }
    const end = taskEnd.get(task.task_id)?.time ?? null;
    if (end !== null && end < start.time) {
      return fail();
    }
    leadEntries.push({ task_id: task.task_id, start: start.time, start_seq: start.seq, end });
  }
  leadEntries.sort(
    (left, right) =>
      left.start - right.start ||
      left.start_seq - right.start_seq ||
      compareText(left.task_id, right.task_id),
  );
  const leadSeats = assignSeats(
    leadEntries.map((entry) => ({ start: entry.start, end: entry.end })),
    OFFICE_PERMANENT_DESKS,
  );

  interface SubagentEntry {
    task_id: string;
    slot: string;
    start: number;
    effective_end: number | null;
  }
  const subagents: SubagentEntry[] = [];
  for (const slot of slotFacts) {
    const parentTerminal = taskEnd.get(slot.task_id)?.time ?? null;
    let effectiveEnd: number | null;
    if (slot.finished_at !== null) {
      effectiveEnd = slot.finished_at;
    } else if (parentTerminal !== null) {
      if (parentTerminal < slot.started_at) {
        return fail();
      }
      effectiveEnd = parentTerminal;
    } else {
      effectiveEnd = null;
    }
    if (effectiveEnd !== null && effectiveEnd < slot.started_at) {
      return fail();
    }
    subagents.push({
      task_id: slot.task_id,
      slot: slot.slot,
      start: slot.started_at,
      effective_end: effectiveEnd,
    });
  }
  subagents.sort(
    (left, right) =>
      left.start - right.start ||
      compareText(left.task_id, right.task_id) ||
      compareText(left.slot, right.slot),
  );
  const sharedSeats = assignSeats(
    subagents.map((subagent) => ({ start: subagent.start, end: subagent.effective_end })),
    OFFICE_SHARED_SEATS,
  );

  const desks: OfficeDesk[] = Array.from({ length: OFFICE_PERMANENT_DESKS }, (_, index) => ({
    index,
    occupant: null,
  }));
  const shared: OfficeDesk[] = Array.from({ length: OFFICE_SHARED_SEATS }, (_, index) => ({
    index,
    occupant: null,
  }));

  const workers: OfficeWorker[] = [];
  for (let index = 0; index < leadEntries.length; index += 1) {
    const entry = leadEntries[index] as LeadEntry;
    if (entry.end !== null) {
      continue;
    }
    const seat = leadSeats.seats[index] ?? null;
    if (seat === null) {
      continue;
    }
    const status = lastStatus.get(entry.task_id);
    const state = status === undefined ? null : WORKER_STATE_BY_STATUS[status];
    if (!state) {
      return fail();
    }
    const verb = bubble.get(entry.task_id) ?? 'starting';
    const ordinal = leadSeats.admissionOrdinals[index] ?? 0;
    const drink = OFFICE_DRINKS[(seat + ordinal) % OFFICE_DRINKS.length] as OfficeDrink;
    const worker: OfficeWorker = {
      worker_id: `lead:${entry.task_id}`,
      role: 'lead',
      task_id: entry.task_id,
      slot: null,
      seat: { pool: 'permanent', index: seat },
      state,
      speech_bubble: verb,
      laptop: true,
      drink,
    };
    workers.push(worker);
    desks[seat] = { index: seat, occupant: worker };
  }
  for (let index = 0; index < subagents.length; index += 1) {
    const subagent = subagents[index] as SubagentEntry;
    if (subagent.effective_end !== null) {
      continue;
    }
    const seat = sharedSeats.seats[index] ?? null;
    if (seat === null) {
      continue;
    }
    const status = lastStatus.get(subagent.task_id);
    const state = status === undefined ? null : WORKER_STATE_BY_STATUS[status];
    if (!state) {
      return fail();
    }
    const verb = bubble.get(subagent.task_id) ?? 'starting';
    const ordinal = sharedSeats.admissionOrdinals[index] ?? 0;
    const drink = OFFICE_DRINKS[(seat + ordinal) % OFFICE_DRINKS.length] as OfficeDrink;
    const worker: OfficeWorker = {
      worker_id: `subagent:${subagent.task_id}:${subagent.slot}`,
      role: 'subagent',
      task_id: subagent.task_id,
      slot: subagent.slot,
      seat: { pool: 'shared', index: seat },
      state,
      speech_bubble: verb,
      laptop: true,
      drink,
    };
    workers.push(worker);
    shared[seat] = { index: seat, occupant: worker };
  }
  workers.sort((left, right) => {
    const leftPool = left.seat.pool === 'permanent' ? 0 : 1;
    const rightPool = right.seat.pool === 'permanent' ? 0 : 1;
    return leftPool - rightPool || left.seat.index - right.seat.index;
  });

  const deliveryFacts = slotFacts
    .filter((slot) => slot.state === 'verified' && slot.receipts >= 1)
    .map((slot) => ({
      finished_at: slot.finished_at ?? 0,
      task_id: slot.task_id,
      slot: slot.slot,
      receipts: slot.receipts,
    }));
  deliveryFacts.sort(
    (left, right) =>
      left.finished_at - right.finished_at ||
      compareText(left.task_id, right.task_id) ||
      compareText(left.slot, right.slot),
  );
  const cappedDeliveries =
    deliveryFacts.length > OFFICE_MAX_DELIVERIES
      ? deliveryFacts.slice(deliveryFacts.length - OFFICE_MAX_DELIVERIES)
      : deliveryFacts;
  const deliveries: OfficeDelivery[] = cappedDeliveries.map((delivery) => ({
    task_id: delivery.task_id,
    slot: delivery.slot,
    from_desk: 'shared',
    to_desk: 'lead',
    receipts: delivery.receipts,
  }));

  return {
    ok: true,
    value: {
      floor: { project_id: input.project_id },
      desks,
      shared_desk: { seats: shared },
      waiting_count: leadSeats.waitingActive + sharedSeats.waitingActive,
      workers,
      whiteboard: { completed_task_ids: completedOrder },
      deliveries,
      ambient: { plant_motion: true, window_motion: true },
    },
  };
}

/** Earlier recorded point of the active project's recorded event stream. */
export interface OfficeReplayPoint {
  seq: number;
  task_id: string;
  type: EventType;
}

/**
 * Internal slice derivation shared by `officeReplayPoints` and
 * `officeReplayInput`. Assumes the full input was already validated. Returns
 * `null` when the derived input would be inconsistent or rejected by the
 * accepted projector, including a recorded window event whose recorded
 * timestamp is later than the cut event's recorded instant.
 */
function deriveReplayInput(
  input: OfficeProjectionInput,
  cutIndex: number,
): OfficeProjectionInput | null {
  const cutEvent = input.events[cutIndex] as EventEnvelope;
  const cutAt = cutEvent.created_at;
  const windowEvents = input.events.slice(0, cutIndex + 1);
  for (const event of windowEvents) {
    if (event.created_at > cutAt) {
      return null;
    }
  }
  const taskCreated = new Set<string>();
  const lastStatus = new Map<string, TaskStatus>();
  for (const event of windowEvents) {
    if (event.type === 'task_created') {
      if (!taskCreated.has(event.task_id)) {
        taskCreated.add(event.task_id);
      }
      lastStatus.set(event.task_id, 'queued');
    } else if (event.type === 'task_status_changed') {
      const status = parseStatusEvent(event);
      if (status === null) {
        return null;
      }
      lastStatus.set(event.task_id, status);
    }
  }
  const tasks: OfficeTaskFact[] = [];
  const taskIds = new Set<string>();
  for (const task of input.tasks) {
    if (!taskCreated.has(task.task_id)) {
      continue;
    }
    const status = lastStatus.get(task.task_id);
    if (status === undefined) {
      return null;
    }
    tasks.push({ task_id: task.task_id, status });
    taskIds.add(task.task_id);
  }
  const slots: OfficeSlotFact[] = [];
  for (const slot of input.slots) {
    if (slot.started_at > cutAt) {
      continue;
    }
    if (!taskIds.has(slot.task_id)) {
      return null;
    }
    if (slot.finished_at !== null && slot.finished_at <= cutAt) {
      slots.push({
        task_id: slot.task_id,
        slot: slot.slot,
        state: slot.state,
        started_at: slot.started_at,
        finished_at: slot.finished_at,
        receipts: slot.receipts,
      });
    } else {
      slots.push({
        task_id: slot.task_id,
        slot: slot.slot,
        state: 'started',
        started_at: slot.started_at,
        finished_at: null,
        receipts: 0,
      });
    }
  }
  const derived: OfficeProjectionInput = {
    project_id: input.project_id,
    events: windowEvents,
    tasks,
    slots,
  };
  if (!projectOffice(derived).ok) {
    return null;
  }
  return derived;
}

/**
 * Recorded replay points strictly earlier than the latest recorded project
 * event whose derived recorded input the accepted projector accepts:
 * sequence number, task id and event type only, never payload text. Fails
 * closed with `interface_office_payload` on malformed recorded facts.
 */
export function officeReplayPoints(input: OfficeProjectionInput): ParseResult<OfficeReplayPoint[]> {
  const fail = (): ParseResult<OfficeReplayPoint[]> => ({
    ok: false,
    label: OFFICE_PAYLOAD_INVALID,
  });
  if (!projectOffice(input).ok || input.events.length === 0) {
    return fail();
  }
  const points: OfficeReplayPoint[] = [];
  for (let index = 0; index < input.events.length - 1; index += 1) {
    if (deriveReplayInput(input, index) === null) {
      continue;
    }
    const event = input.events[index] as EventEnvelope;
    points.push({ seq: event.seq, task_id: event.task_id, type: event.type });
  }
  return { ok: true, value: points };
}

/**
 * Derives the recorded projection input as of an earlier recorded point
 * (`seq` must name a recorded event strictly before the latest recorded
 * event): events up to and including `seq`, tasks created in that window with
 * their recorded status at that point, and delegation slots that had started
 * by the recorded instant of the cut event (`started_at <= cut created_at`);
 * a slot already settled at or before that instant keeps its recorded
 * settled state, `finished_at` and receipts, otherwise it is a `started`
 * slot with `finished_at = null` and zero receipts. A non-integer, unknown or
 * non-earlier cut point, a window event recorded later than the cut instant,
 * a visible slot of a task not yet created, malformed facts or a derived
 * input the accepted projector rejects fail closed with the fixed
 * `interface_office_payload` label. Reads no clock, random source, network or
 * payload free text.
 */
export function officeReplayInput(
  input: OfficeProjectionInput,
  seq: number,
): ParseResult<OfficeProjectionInput> {
  const fail = (): ParseResult<OfficeProjectionInput> => ({
    ok: false,
    label: OFFICE_PAYLOAD_INVALID,
  });
  if (!projectOffice(input).ok || !isSafeInteger(seq)) {
    return fail();
  }
  const cutIndex = input.events.findIndex((event) => event.seq === seq);
  if (cutIndex < 0 || cutIndex >= input.events.length - 1) {
    return fail();
  }
  const derived = deriveReplayInput(input, cutIndex);
  if (derived === null) {
    return fail();
  }
  return { ok: true, value: derived };
}

/**
 * Projects the recorded office live (`seq === null`) or as of an earlier
 * recorded point. Both paths read only the recorded facts and the accepted
 * deterministic projector; equal facts and cut point yield equal output.
 */
export function officeReplayProjection(
  input: OfficeProjectionInput,
  seq: number | null,
): ParseResult<OfficeProjection> {
  if (seq === null) {
    return projectOffice(input);
  }
  const sliced = officeReplayInput(input, seq);
  if (!sliced.ok) {
    return { ok: false, label: OFFICE_PAYLOAD_INVALID };
  }
  return projectOffice(sliced.value);
}
